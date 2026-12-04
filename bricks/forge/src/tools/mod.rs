pub mod detect;
pub mod http;
pub mod pace;
pub mod remote;
pub mod throttle;

// How a forge's CLI is run, chosen here once (see `nowcast_platform`).
#[cfg_attr(target_os = "linux", path = "program/linux.rs")]
#[cfg_attr(windows, path = "program/windows.rs")]
pub mod program;
