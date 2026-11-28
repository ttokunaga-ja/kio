use kio_core::control::ControlHandle;
use kio_process::{
    BoundedProcessOptions, BoundedProcessOutput,
    confinement::{ConfinementError, RenderSandbox},
};
use std::{ffi::OsString, time::Instant};

#[derive(Debug, Clone)]
pub(crate) struct OfficeIsolationPolicy;

impl OfficeIsolationPolicy {
    pub(crate) fn new(_: &ControlHandle) -> Self {
        Self
    }

    #[cfg(debug_assertions)]
    pub(crate) fn injected_rejection(&self) -> Option<ConfinementError> {
        None
    }

    pub(crate) fn warning(&self) -> Option<&'static str> {
        None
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
        sandbox.run_checked_until(arguments, environment, options, deadline, verify)
    }
}
