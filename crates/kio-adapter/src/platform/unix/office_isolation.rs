use kio_core::control::ControlHandle;
use kio_process::{
    BoundedProcessOptions, BoundedProcessOutput,
    confinement::{ConfinementError, RenderSandbox},
};
use std::{
    ffi::OsString,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

const WARNING: &str = "Office renderer is running without filesystem and network isolation";

#[derive(Debug, Clone)]
pub(crate) struct OfficeIsolationPolicy {
    allowed: bool,
    warned: Arc<AtomicBool>,
    #[cfg(debug_assertions)]
    control: ControlHandle,
}

impl OfficeIsolationPolicy {
    pub(crate) fn new(control: &ControlHandle) -> Self {
        Self {
            allowed: kio_core::xdg::device_config_path(control)
                .is_some_and(|path| read_unisolated_office_setting(&path)),
            warned: Arc::default(),
            #[cfg(debug_assertions)]
            control: control.clone(),
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn injected_rejection(&self) -> Option<ConfinementError> {
        if self.allowed {
            return None;
        }
        injected_office_isolation_failure(&self.control)
    }

    pub(crate) fn warning(&self) -> Option<&'static str> {
        self.warned.load(Ordering::Relaxed).then_some(WARNING)
    }

    pub(crate) fn run(
        &self,
        sandbox: &RenderSandbox,
        arguments: impl IntoIterator<Item = OsString>,
        environment: &[(OsString, OsString)],
        options: BoundedProcessOptions,
        deadline: Instant,
        verify: impl Fn() -> std::io::Result<()>,
    ) -> Result<BoundedProcessOutput, ConfinementError> {
        if !self.allowed {
            return sandbox.run_checked_until(arguments, environment, options, deadline, verify);
        }
        #[cfg(debug_assertions)]
        let injected = injected_office_isolation_failure(&self.control);
        #[cfg(not(debug_assertions))]
        let injected = None;
        sandbox.run_with_office_fallback(
            arguments,
            environment,
            options,
            deadline,
            |direct| {
                verify()?;
                if direct && !self.warned.swap(true, Ordering::Relaxed) {
                    eprintln!("warning: {WARNING}");
                }
                Ok(())
            },
            injected,
        )
    }
}

fn read_unisolated_office_setting(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .and_then(|config| {
            config
                .get("office")?
                .get("allow_unisolated_conversion")?
                .as_bool()
        })
        == Some(true)
}

#[cfg(debug_assertions)]
fn injected_office_isolation_failure(control: &ControlHandle) -> Option<ConfinementError> {
    control
        .debug()
        .adapters
        .office_isolation_failure
        .known()
        .and_then(|selector| crate::platform::office_isolation_fault(selector))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unisolated_office_requires_a_device_boolean_opt_in() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config.toml");
        assert!(!read_unisolated_office_setting(&config));
        for (value, expected) in [("false", false), ("'true'", false), ("true", true)] {
            std::fs::write(
                &config,
                format!("[office]\nallow_unisolated_conversion = {value}\n"),
            )
            .unwrap();
            assert_eq!(read_unisolated_office_setting(&config), expected);
        }
    }
}
