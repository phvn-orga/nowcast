//! The running process as Windows identifies it.

use nowcast_types::AnchorProcess;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// This process, as the anchor of the harness's subscriptions: a live process
/// a brick can measure, its start being its creation time in 100 ns units
/// since 1601, as `GetProcessTimes` gives it.
pub(crate) fn this_process() -> AnchorProcess {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the current process's pseudo handle, always valid, and four
    // FILETIMEs valid for writes.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(
        ok,
        0,
        "GetProcessTimes: {}",
        std::io::Error::last_os_error()
    );
    AnchorProcess {
        pid: std::process::id(),
        start: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    }
}
