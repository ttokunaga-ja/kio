//! Native Unix renderer resource limits.
use crate::confinement::{ConfinementError, RenderResourceLimits, RenderSandbox, RendererStart};
use crate::{BoundedProcessError, BoundedProcessOptions, BoundedProcessOutput};
use std::process::Command;
use std::{ffi::OsString, time::Instant};

pub(crate) fn apply_unix_limits(
    command: &mut Command,
    limits: RenderResourceLimits,
    address_space_optional: bool,
) -> Result<(), ConfinementError> {
    use std::os::unix::process::CommandExt;
    let cpu = libc::rlim_t::try_from(limits.cpu_seconds).map_err(|_| {
        ConfinementError::Resource(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "CPU limit out of range",
        ))
    })?;
    let address_space = libc::rlim_t::try_from(limits.max_address_space_bytes).map_err(|_| {
        ConfinementError::Resource(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "address-space limit out of range",
        ))
    })?;
    let file_size = libc::rlim_t::try_from(limits.max_file_bytes).map_err(|_| {
        ConfinementError::Resource(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "file-size limit out of range",
        ))
    })?;
    unsafe {
        command.pre_exec(move || {
            // Change only the forked renderer child, never the multithreaded host.
            libc::umask(0o077);
            for (resource, value, optional) in [
                (libc::RLIMIT_CPU, cpu, false),
                // Darwin exposes RLIMIT_AS but does not consistently support
                // applying it to every process class. CPU and output-file
                // limits remain mandatory; unsupported address-space limits
                // are handled by the platform-specific Windows Job path.
                (libc::RLIMIT_AS, address_space, address_space_optional),
                (libc::RLIMIT_FSIZE, file_size, false),
            ] {
                if optional && value == 0 {
                    continue;
                }
                let limit = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    if optional
                        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL)
                    {
                        continue;
                    }
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    Ok(())
}

/// Direct launch with the same Unix limits and explicit environment.
fn run_without_access_isolation(
    command: &mut Command,
    scratch: &std::path::Path,
    limits: RenderResourceLimits,
    environment: &[(std::ffi::OsString, std::ffi::OsString)],
    options: crate::BoundedProcessOptions,
    start: crate::confinement::RendererStart<'_>,
) -> Result<crate::BoundedProcessOutput, ConfinementError> {
    command
        .current_dir(scratch)
        .env_clear()
        .envs(environment.iter().cloned());
    apply_unix_limits(command, limits, cfg!(target_os = "macos"))?;
    Ok(
        crate::platform::run_bounded_command_with_unix_renderer_limits(
            command,
            options,
            None,
            scratch,
            limits.max_file_bytes,
            limits.max_physical_memory_bytes,
            start,
        )?,
    )
}

impl RenderSandbox {
    fn launcher_setup_failed(
        &self,
        output: &BoundedProcessOutput,
        options: BoundedProcessOptions,
        start: RendererStart<'_>,
    ) -> bool {
        // Renderer stderr can imitate a launcher. Require the same diagnostic
        // from the trusted command under the same isolation policy.
        output
            .stderr
            .starts_with(crate::platform::NativeRenderSandbox::LAUNCHER_DIAGNOSTIC)
            && self
                .native
                .probe_launcher(options, start)
                .is_some_and(|probe| !probe.status.success() && probe.stderr == output.stderr)
    }

    /// Office's device opt-in may bypass native access isolation while retaining
    /// the verified launch gate and bounded Unix renderer execution.
    pub fn run_with_office_fallback<I, S>(
        &self,
        args: I,
        environment: &[(OsString, OsString)],
        options: BoundedProcessOptions,
        deadline: Instant,
        verify: impl Fn(bool) -> std::io::Result<()>,
        injected_failure: Option<ConfinementError>,
    ) -> Result<BoundedProcessOutput, ConfinementError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let args: Vec<_> = args.into_iter().collect();
        let options = BoundedProcessOptions {
            timeout: options.timeout.min(self.limits().wall_timeout),
            ..options
        };
        let cap = Instant::now()
            .checked_add(options.timeout)
            .ok_or(BoundedProcessError::InvalidLifetime)?;
        let verify_isolated = || verify(false);
        let start = RendererStart {
            deadline: deadline.min(cap),
            budget: options.timeout,
            verify: &verify_isolated,
        };
        let result = match injected_failure {
            Some(error) => Err(error),
            None => {
                self.run_checked_until(&args, environment, options, start.deadline, verify_isolated)
            }
        };
        let _access_only = match &result {
            Err(ConfinementError::AccessSetup(_)) => true,
            Ok(output)
                if !output.status.success()
                    && self.launcher_setup_failed(output, options, start) =>
            {
                true
            }
            Err(ConfinementError::BackendUnavailable(_) | ConfinementError::Setup(_)) => false,
            _ => return result,
        };
        let verify_direct = || verify(true);
        let start = RendererStart {
            verify: &verify_direct,
            ..start
        };
        #[cfg(target_os = "linux")]
        if _access_only {
            match crate::platform::run_in_render_cgroup(
                &self.native,
                &args,
                environment,
                options,
                start,
                false,
            ) {
                Err(ConfinementError::Setup(_)) => {}
                other => return other,
            }
        }
        run_without_access_isolation(
            Command::new(&self.native.program).args(args),
            &self.native.scratch,
            self.limits(),
            environment,
            options,
            start,
        )
    }
}

#[cfg(test)]
#[test]
fn office_direct_launch_keeps_verification_environment_and_limits() {
    use std::{cell::Cell, ffi::OsStr, path::Path, time::Duration};

    let scratch = tempfile::tempdir().unwrap();
    let sandbox = RenderSandbox::new(
        Path::new("/bin/sh"),
        scratch.path(),
        [],
        RenderResourceLimits {
            max_file_bytes: 8192,
            ..Default::default()
        },
    )
    .unwrap();
    let warned = Cell::new(false);
    let run = |verify: fn() -> std::io::Result<()>| {
        sandbox.run_with_office_fallback(
            [
                "-c",
                r#"test -z "$HOME" && test "$MARKER" = retained &&
                test "$(umask)" = 0077 && test "$(ulimit -f)" != unlimited &&
                printf '%s' "$PWD""#,
            ],
            &[(OsString::from("MARKER"), OsString::from("retained"))],
            BoundedProcessOptions::default(),
            Instant::now() + Duration::from_secs(5),
            |direct| {
                verify()?;
                warned.set(direct);
                Ok(())
            },
            Some(ConfinementError::BackendUnavailable(
                "test isolation backend",
            )),
        )
    };
    let error = run(|| Err(std::io::Error::other("renderer changed"))).unwrap_err();
    assert!(error.to_string().contains("renderer changed"));
    assert!(!warned.get());

    let output = run(|| Ok(())).unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(warned.get());
    assert_eq!(
        OsStr::new(&output.stdout),
        scratch.path().canonicalize().unwrap().as_os_str(),
    );
}
