use crate::confinement::RendererStart;
#[cfg(target_os = "macos")]
use crate::platform::macos::monitor::MacosPhysicalMemoryMonitor;
use crate::platform::unix::scratch::sampled_scratch_bytes;
use crate::*;
use std::fs::File;

pub(crate) fn run_bounded_command_with_unix_renderer_limits(
    command: &mut Command,
    options: BoundedProcessOptions,
    stdin: Option<BoundedStdin>,
    scratch: &std::path::Path,
    max_scratch_bytes: u64,
    physical_memory_limit: u64,
    start: RendererStart<'_>,
) -> Result<BoundedProcessOutput, BoundedProcessError> {
    use std::os::unix::fs::OpenOptionsExt;

    let scratch_path = scratch.to_owned();
    let scratch = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(scratch)
        .map_err(BoundedProcessError::ScratchInspection)?;
    if !scratch
        .metadata()
        .map_err(BoundedProcessError::ScratchInspection)?
        .is_dir()
    {
        return Err(BoundedProcessError::ScratchInspection(
            std::io::Error::other("renderer scratch is not a directory"),
        ));
    }
    let mut monitor = UnixRendererMonitor::new(
        scratch,
        scratch_path,
        max_scratch_bytes,
        physical_memory_limit,
        Some(start),
    );
    let options = BoundedProcessOptions {
        timeout: start.remaining()?,
        ..options
    };
    run_bounded_command_inner_impl(command, options, stdin, &mut monitor)
}

pub(crate) struct UnixRendererMonitor<'a> {
    start: Option<RendererStart<'a>>,
    scratch: File,
    pub(crate) scratch_path: std::path::PathBuf,
    max_scratch_bytes: u64,
    pub(crate) next_scratch_observation: Instant,
    #[cfg(target_os = "macos")]
    physical_memory: Option<MacosPhysicalMemoryMonitor>,
}

impl<'a> UnixRendererMonitor<'a> {
    pub(crate) fn new(
        scratch: File,
        scratch_path: std::path::PathBuf,
        max_scratch_bytes: u64,
        _physical_memory_limit: u64,
        start: Option<RendererStart<'a>>,
    ) -> Self {
        Self {
            start,
            scratch,
            scratch_path,
            max_scratch_bytes,
            next_scratch_observation: Instant::now() + Duration::from_millis(50),
            #[cfg(target_os = "macos")]
            physical_memory: (_physical_memory_limit != 0)
                .then(|| MacosPhysicalMemoryMonitor::new(_physical_memory_limit)),
        }
    }
}

impl BoundedProcessMonitor for UnixRendererMonitor<'_> {
    fn before_spawn(&mut self) -> Result<(), BoundedProcessError> {
        self.start.map_or(Ok(()), |start| start.verify())
    }

    fn operation_deadline(&self, deadline: Instant) -> Instant {
        self.start.map_or(deadline, |start| start.deadline)
    }

    fn observe(&mut self, _child: &Child) -> Result<(), BoundedProcessError> {
        #[cfg(target_os = "macos")]
        self.physical_memory.observe(_child)?;
        let now = Instant::now();
        if now < self.next_scratch_observation {
            return Ok(());
        }
        self.next_scratch_observation = now + Duration::from_millis(50);
        let observed = sampled_scratch_bytes(&self.scratch, &self.scratch_path)
            .map_err(BoundedProcessError::ScratchInspection)?;
        if observed > self.max_scratch_bytes {
            return Err(BoundedProcessError::ScratchLimit {
                limit: self.max_scratch_bytes,
                observed,
            });
        }
        Ok(())
    }
}
