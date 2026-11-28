#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::clear_errno;
#[cfg(target_os = "linux")]
pub(crate) use linux::confinement::NativeRenderSandbox;
#[cfg(target_os = "linux")]
pub(crate) use linux::confinement_cgroup::run as run_in_render_cgroup;
#[cfg(target_os = "macos")]
pub(crate) use macos::clear_errno;
#[cfg(target_os = "macos")]
pub(crate) use macos::confinement::NativeRenderSandbox;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use unix::confinement::apply_unix_limits;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use unix::io::{StdinPump, cancel_pipe_io, read_stream};
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(crate) use unix::process::configure_test_environment;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use unix::process::{
    ProcessTree, child_has_exited, configure_process_isolation, terminate_process_tree,
};
#[cfg(target_os = "windows")]
pub(crate) use windows::confinement::NativeRenderSandbox;
#[cfg(target_os = "windows")]
pub(crate) use windows::io::{StdinPump, cancel_pipe_io, read_stream};
#[cfg(all(test, target_os = "windows"))]
pub(crate) use windows::process::configure_test_environment;
#[cfg(target_os = "windows")]
pub(crate) use windows::process::{
    ProcessTree, child_has_exited, configure_process_isolation, terminate_process_tree,
};

#[cfg(target_os = "windows")]
pub use windows::confinement::protect_owner_private_scratch;
#[cfg(target_os = "windows")]
pub use windows::process::{
    ProcessControl, run_bounded_command_with_control_for_test, wait_supervised_child,
    wait_supervised_child_with_control_for_test,
};

#[cfg(target_os = "linux")]
pub(crate) use unix::monitor::UnixRendererMonitor;
#[cfg(unix)]
pub(crate) use unix::monitor::run_bounded_command_with_unix_renderer_limits;

#[cfg(all(debug_assertions, target_os = "linux"))]
pub use linux::confinement_cgroup::injected_linux_isolation_failure_for_test;

#[cfg(target_os = "linux")]
pub(crate) use linux::confinement::{RENDER_ADDRESS_SPACE_BYTES, RENDER_PHYSICAL_MEMORY_BYTES};
#[cfg(target_os = "macos")]
pub(crate) use macos::confinement::{RENDER_ADDRESS_SPACE_BYTES, RENDER_PHYSICAL_MEMORY_BYTES};
#[cfg(windows)]
pub(crate) use windows::confinement::{RENDER_ADDRESS_SPACE_BYTES, RENDER_PHYSICAL_MEMORY_BYTES};
