//! Nothing to run: the service is `nowcast daemon`.

use std::process::ExitCode;

pub fn main() -> ExitCode {
    eprintln!("nowcastd runs the service on Windows only: on Linux, run nowcast daemon");
    ExitCode::from(2)
}
