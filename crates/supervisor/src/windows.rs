//! The Windows side of launching a brick: a job object per brick, without a
//! window.
//!
//! A native brick runs from `nowcast.exe`, the console executable beside the
//! running one (the service's `nowcastd.exe`, or `nowcast.exe` itself): a
//! brick started from the console-less service's own executable would have
//! no console to hand down, and each program it starts would open a visible
//! one. Every brick starts with `CREATE_NO_WINDOW`, a console of its own that
//! has no window, which the programs it starts inherit.
//!
//! Windows has no process group and no signal: each brick has a job object.
//! The brick starts suspended, joins its job, and only then runs, before the
//! service sends it `hello`: every process it starts joins the job, even one
//! started at once (`node.exe` under `npx.cmd`). Terminating and killing
//! both end the job, every process in it at once. The job is killed when
//! its last handle closes, so a brick never outlives the service, even one
//! killed outright.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;

use nowcast_platform::{Lookup, Programs, SystemPrograms};
use nowcast_traits::BrickDeclaration;
use nowcast_types::BrickName;
use tokio::process::{Child, Command};
use tracing::warn;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

use crate::launcher::{SELF, search_path};
use crate::system::BrickGroup;

/// The executable native bricks run from, beside the running one.
const NATIVE: &str = "nowcast.exe";

/// The exit code of the processes a stop ends.
const STOPPED: u32 = 1;

/// The brick's job object: the brick and everything it starts.
/// Dropping it closes the job's last handle, which kills what is left in it.
pub(crate) struct Group(OwnedHandle);

impl BrickGroup for Group {
    fn command(program: &str, brick: &BrickDeclaration) -> io::Result<Command> {
        let file = if program == SELF {
            native()?
        } else {
            // `Command` alone runs only an `.exe`, and resolves a relative
            // path from the service's directory: the file is found here, as
            // `nowcast bricks` checks it.
            match SystemPrograms.find(program, &search_path(brick), &brick.dir)? {
                Lookup::Found(file) => file,
                Lookup::NotExecutable(file) => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("{} has no executable extension", file.display()),
                    ));
                }
                Lookup::NotFound => return Err(io::ErrorKind::NotFound.into()),
            }
        };
        // A `.cmd` or `.bat` runs through `cmd.exe`, its arguments escaped
        // for it by the standard library. Suspended, it runs only once in
        // its job, which `of` lets it do.
        let mut command = Command::new(file);
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        Ok(command)
    }

    fn of(child: &Child) -> io::Result<Self> {
        let exited = || io::Error::other("the brick exited before joining its job");
        let process = child.raw_handle().ok_or_else(exited)?;
        let pid = child.id().ok_or_else(exited)?;
        let job = job()?;
        // SAFETY: both handles are valid: the job is owned here, and the
        // process handle is held by `child`, not yet waited on.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        resume(pid)?;
        Ok(Self(job))
    }

    fn terminate(&self, brick: &BrickName) {
        self.end(brick);
    }

    fn kill(&self, brick: &BrickName) {
        self.end(brick);
    }
}

impl Group {
    /// Ends every process of the job; an empty job is no error.
    fn end(&self, brick: &BrickName) {
        // SAFETY: the job handle is owned by `self`.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), STOPPED) } == 0 {
            let e = io::Error::last_os_error();
            warn!(brick = %brick, "cannot end the brick's job: {e}");
        }
    }
}

/// `nowcast.exe` beside the running executable.
fn native() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(NATIVE))
}

/// Resumes the process `pid`, started suspended. `std` keeps the handle of
/// its main thread to itself: the thread is found among the system's. A
/// process started suspended has no other, and resuming a thread that is not
/// suspended changes nothing. The pid stays the brick's while its handle is
/// held.
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a plain call; the result is checked.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle, owned by no one else.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = false;
    // SAFETY: the snapshot is valid, and `entry` is valid for writes of the
    // size it states.
    let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) } != 0;
    while found {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: a plain open; a null handle is checked.
            let raw = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a valid handle, owned here.
            let thread = unsafe { OwnedHandle::from_raw_handle(raw) };
            // SAFETY: the handle is valid and has the right to resume.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            resumed = true;
        }
        // SAFETY: as for `Thread32First`.
        found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    if !resumed {
        return Err(io::Error::other("the brick has no thread to resume"));
    }
    Ok(())
}

/// A new job object that kills its processes once its last handle closes.
fn job() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name: an anonymous job, its handle not
    // inherited.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle, owned by no one else.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the information matches its class and its size.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    //! Real processes. A brick that has to start others is this test
    //! executable, run again as [`helper`] through a `.cmd` that silences
    //! the test harness's own output, which would otherwise reach the
    //! launcher as frames.

    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::process::Stdio;
    use std::time::Duration;

    use nowcast_conformance::probe;
    use nowcast_traits::{BrickConnection, BrickLauncher};
    use nowcast_types::{BrickMessage, ServiceMessage};
    use tokio::time::{sleep, timeout};
    use windows_sys::Win32::Foundation::{FALSE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Console::{GetConsoleProcessList, GetConsoleWindow};
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    use super::*;
    use crate::ProcessLauncher;

    /// Long enough for a process to start, answer or exit.
    const WAIT: Duration = Duration::from_secs(20);
    /// How long to watch for something that must not happen.
    const QUIET: Duration = Duration::from_millis(300);
    /// Far longer than this executable takes to start and run a helper.
    const STARTUP: Duration = Duration::from_secs(2);

    /// What [`helper`] does, `<what>=<file>`; unset, it does nothing.
    const HELPER: &str = "NOWCAST_TEST_HELPER";
    /// The test that runs [`helper`].
    const HELPER_TEST: &str = "sys::tests::helper";

    /// The helper, when this executable runs as a brick or a brick's child:
    /// `args` writes its arguments to the file, `console` whether it has a
    /// console and whether its window shows, `spawn` starts a `sleep`
    /// helper, writes its pid and waits for it, `spawn-exit` starts it,
    /// writes its pid and exits, `sleep` sleeps.
    #[test]
    fn helper() {
        let Ok(what) = std::env::var(HELPER) else {
            return;
        };
        let (what, file) = what.split_once('=').unwrap_or((&what, ""));
        match what {
            "args" => {
                let args: Vec<String> = std::env::args().collect();
                std::fs::write(file, serde_json::to_string(&args).unwrap()).unwrap();
            }
            "console" => {
                let mut processes = [0u32; 8];
                // SAFETY: plain queries of the calling process's console, the
                // list sized as told.
                let attached = unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 8) } > 0;
                let window = unsafe { GetConsoleWindow() };
                let visible = !window.is_null() && unsafe { IsWindowVisible(window) } != 0;
                std::fs::write(file, format!("{attached} {visible}")).unwrap();
            }
            "spawn" | "spawn-exit" => {
                let mut sleeper = std::process::Command::new(std::env::current_exe().unwrap());
                sleeper
                    .args([HELPER_TEST, "--exact"])
                    .env(HELPER, "sleep")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if what == "spawn" {
                    let mut child = sleeper.spawn().unwrap();
                    std::fs::write(file, child.id().to_string()).unwrap();
                    let _ = child.wait();
                } else {
                    // Left behind.
                    let pid = sleeper.spawn().unwrap().id();
                    std::fs::write(file, pid.to_string()).unwrap();
                }
            }
            "sleep" => std::thread::sleep(Duration::from_secs(1000)),
            _ => panic!("unknown helper {what:?}"),
        }
    }

    /// A probe declaration running `command` in `dir`.
    fn brick(command: &[&str], dir: &Path) -> BrickDeclaration {
        let command = command.iter().map(|word| (*word).to_owned()).collect();
        probe::declaration(command, dir.to_owned())
    }

    /// A brick running [`helper`] as `what`, through `helper.cmd` in `dir`,
    /// found in the `PATH` its declaration sets, with `args` after the test
    /// harness's own.
    fn helper_brick(what: &str, args: &[&str], dir: &Path) -> BrickDeclaration {
        let script = format!(
            "@\"{}\" {HELPER_TEST} --exact %* >nul 2>&1\r\n",
            std::env::current_exe().unwrap().display()
        );
        std::fs::write(dir.join("helper.cmd"), script).unwrap();
        let mut command = vec!["helper"];
        command.extend(args);
        let mut declaration = brick(&command, dir);
        let path = dir.to_str().unwrap().to_owned();
        declaration.env.insert("PATH".into(), path);
        declaration.env.insert(HELPER.into(), what.into());
        declaration
    }

    /// Waits for the brick's output to end: its process has exited.
    async fn ended(connection: &mut BrickConnection) {
        let end = timeout(WAIT, async {
            while connection.from_brick.recv().await.is_some() {}
        })
        .await;
        assert!(end.is_ok(), "the brick still runs");
    }

    /// Waits for `file` to hold something; gives it.
    async fn written(file: &Path) -> String {
        timeout(WAIT, async {
            loop {
                match std::fs::read_to_string(file) {
                    Ok(text) if !text.is_empty() => return text,
                    _ => sleep(Duration::from_millis(10)).await,
                }
            }
        })
        .await
        .expect("the file is written")
    }

    /// Waits for the process whose pid is in `file` to end, killing it if
    /// it does not.
    async fn process_ends(file: &Path) {
        let pid: u32 = written(file).await.trim().parse().unwrap();
        // SAFETY: a plain open; a null handle is checked.
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
        if raw.is_null() {
            // Already gone, its pid freed.
            return;
        }
        // SAFETY: a valid handle, owned here.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let wait = u32::try_from(WAIT.as_millis()).unwrap();
        // SAFETY: the handle is valid for the call.
        let ended = unsafe { WaitForSingleObject(process.as_raw_handle(), wait) } == WAIT_OBJECT_0;
        if !ended {
            // SAFETY: the handle is valid and has the right to terminate.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
        assert!(ended, "the process still runs");
    }

    #[test]
    fn a_native_brick_runs_the_nowcast_exe_beside_the_running_one() {
        let dir = tempfile::tempdir().unwrap();
        let command = Group::command(SELF, &brick(&[SELF], dir.path())).unwrap();
        let expected = std::env::current_exe()
            .unwrap()
            .with_file_name("nowcast.exe");
        assert_eq!(command.as_std().get_program(), expected.as_os_str());
    }

    #[tokio::test]
    async fn the_launcher_speaks_the_protocol_over_standard_input_and_output() {
        let dir = tempfile::tempdir().unwrap();
        let binary = nowcast_test_brick::binary().to_str().unwrap().to_owned();
        let mut connection = ProcessLauncher
            .launch(&brick(&[&binary], dir.path()))
            .unwrap();
        connection
            .to_brick
            .send(ServiceMessage::Hello {
                name: probe::name(),
                protocol: nowcast_types::PROTOCOL_VERSION,
            })
            .unwrap();
        let ready = timeout(WAIT, connection.from_brick.recv()).await.unwrap();
        assert_eq!(ready, Some(BrickMessage::Ready));
        connection.to_brick.send(ServiceMessage::Shutdown).unwrap();
        assert_eq!(
            timeout(WAIT, connection.from_brick.recv()).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_cmd_found_through_pathext_gets_its_arguments_intact() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.json");
        let args = [
            "a b", "c\"d", "e&f", "g|h", "i^j", "k%PATH%l", "m<n>o", "(p)", "q!r", "s\\", "t\\\"u",
            "",
        ];
        let what = format!("args={}", out.display());
        let mut connection = ProcessLauncher
            .launch(&helper_brick(&what, &args, dir.path()))
            .unwrap();
        ended(&mut connection).await;
        let received: Vec<String> = serde_json::from_str(&written(&out).await).unwrap();
        // The executable, then the test harness's arguments.
        assert_eq!(received[1..3], [HELPER_TEST, "--exact"]);
        assert_eq!(received[3..], args);
    }

    #[tokio::test]
    async fn a_brick_has_a_console_without_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("console");
        let what = format!("console={}", out.display());
        let mut connection = ProcessLauncher
            .launch(&helper_brick(&what, &[], dir.path()))
            .unwrap();
        ended(&mut connection).await;
        // A console for the programs it starts to inherit, hidden. Run
        // without a console of its own, as from an agent's shell, this test
        // cannot tell: a brick started without the flag got a hidden console
        // there too.
        assert_eq!(written(&out).await, "true false");
    }

    #[tokio::test]
    async fn a_kill_reaches_the_processes_the_brick_started() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        let what = format!("spawn={}", pid_file.display());
        let mut connection = ProcessLauncher
            .launch(&helper_brick(&what, &[], dir.path()))
            .unwrap();
        written(&pid_file).await;
        connection.process.kill();
        ended(&mut connection).await;
        process_ends(&pid_file).await;
    }

    #[tokio::test]
    async fn what_a_brick_leaves_behind_is_killed_once_it_exits() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        let what = format!("spawn-exit={}", pid_file.display());
        let mut connection = ProcessLauncher
            .launch(&helper_brick(&what, &[], dir.path()))
            .unwrap();
        ended(&mut connection).await;
        process_ends(&pid_file).await;
    }

    #[tokio::test]
    async fn terminating_ends_a_brick_that_ignores_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let mut connection = ProcessLauncher
            .launch(&helper_brick("sleep", &[], dir.path()))
            .unwrap();
        connection.to_brick.send(ServiceMessage::Shutdown).unwrap();
        assert!(timeout(QUIET, connection.from_brick.recv()).await.is_err());
        connection.process.terminate();
        ended(&mut connection).await;
    }

    #[tokio::test]
    async fn a_brick_runs_only_once_in_its_job() {
        // Run before joining its job, a brick could start a process that
        // escapes it, as `npx.cmd` starts `node.exe`.
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.json");
        let exe = std::env::current_exe().unwrap();
        let exe = exe.to_str().unwrap();
        let mut child = Group::command(exe, &brick(&[exe], dir.path()))
            .unwrap()
            .args([HELPER_TEST, "--exact"])
            .env(HELPER, format!("args={}", out.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        sleep(STARTUP).await;
        assert!(!out.exists(), "the brick ran before joining its job");
        let group = Group::of(&child).unwrap();
        let mut joined = FALSE;
        // SAFETY: both handles are valid: the job is held by `group`, the
        // process by `child`, not yet waited on.
        let ok = unsafe {
            IsProcessInJob(
                child.raw_handle().unwrap(),
                group.0.as_raw_handle(),
                &mut joined,
            )
        };
        assert_ne!(ok, FALSE);
        assert_ne!(joined, FALSE, "the brick is not in its job");
        written(&out).await;
        let ended = timeout(WAIT, child.wait()).await;
        assert!(ended.is_ok(), "the brick still runs");
    }

    #[tokio::test]
    async fn closing_the_job_kills_the_brick() {
        // As when the service dies: its handles close, the job's with them.
        let dir = tempfile::tempdir().unwrap();
        let declaration = helper_brick("sleep", &[], dir.path());
        let mut child = Group::command("helper", &declaration)
            .unwrap()
            .current_dir(dir.path())
            .envs(&declaration.env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let group = Group::of(&child).unwrap();
        assert!(timeout(QUIET, child.wait()).await.is_err());
        drop(group);
        // The helper sleeps far longer than the wait.
        let ended = timeout(WAIT, child.wait()).await;
        assert!(ended.is_ok(), "the brick still runs");
    }

    async fn launch_error(declaration: &BrickDeclaration) -> String {
        ProcessLauncher
            .launch(declaration)
            .err()
            .expect("the brick was launched")
            .to_string()
    }

    #[tokio::test]
    async fn a_missing_program_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let missing = missing.to_str().unwrap();
        assert_eq!(
            launch_error(&brick(&[missing], dir.path())).await,
            format!("program {missing:?} not found")
        );
    }

    #[tokio::test]
    async fn a_program_missing_from_the_path_names_the_path_searched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap().to_owned();
        let mut declaration = brick(&["nowcast-no-such-program"], dir.path());
        declaration.env.insert("PATH".into(), path.clone());
        assert_eq!(
            launch_error(&declaration).await,
            format!("program \"nowcast-no-such-program\" not found in PATH {path}")
        );
    }

    #[tokio::test]
    async fn a_program_without_an_executable_extension_is_not_executable() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("brick"), "").unwrap();
        let mut declaration = brick(&["brick"], dir.path());
        let path = dir.path().to_str().unwrap().to_owned();
        declaration.env.insert("PATH".into(), path);
        assert_eq!(
            launch_error(&declaration).await,
            "program \"brick\" is not executable"
        );
    }
}
