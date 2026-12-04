//! The user's scheduled tasks, through the Task Scheduler's COM interface:
//! registering, reading, running, ending and deleting one, by its path from
//! the root folder (`\folder\name`), without administrator rights.

use std::io;
use std::marker::PhantomData;

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    RPC_E_CHANGED_MODE, VARIANT_BOOL,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE,
    TASK_INSTANCES_IGNORE_NEW, TASK_INSTANCES_POLICY, TASK_LOGON_INTERACTIVE_TOKEN,
    TASK_STATE_QUEUED, TASK_STATE_RUNNING, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface};

/// The Task Scheduler of the user running this process, its root folder
/// open. Not `Send`: the COM objects stay on the thread that made them.
pub struct Scheduler {
    // Dropped in this order: the objects, then COM itself.
    folder: ITaskFolder,
    _service: ITaskService,
    _com: Com,
}

impl Scheduler {
    /// Connects to the Task Scheduler.
    pub fn connect() -> io::Result<Self> {
        let com = Com::init()?;
        // SAFETY: COM is initialized on this thread for as long as `com`
        // lives, which outlives the objects made here.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(error)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none).map_err(error)?;
            let folder = service.GetFolder(&BSTR::from("\\")).map_err(error)?;
            Ok(Self {
                folder,
                _service: service,
                _com: com,
            })
        }
    }

    /// The task at `path`, `None` when there is none, or no folder of it.
    pub fn task(&self, path: &str) -> io::Result<Option<Task<'_>>> {
        // SAFETY: the folder is a live object of this thread.
        match unsafe { self.folder.GetTask(&BSTR::from(path)) } {
            Ok(task) => Ok(Some(Task(task, PhantomData))),
            Err(e) if not_found(&e) => Ok(None),
            Err(e) => Err(error(e)),
        }
    }

    /// Registers `xml` as the task at `path`, replacing any task there and
    /// creating its folder if missing, to run as the user, only while the
    /// user is logged on.
    pub fn register(&self, path: &str, xml: &str) -> io::Result<()> {
        let none = VARIANT::default();
        // SAFETY: the folder is a live object of this thread.
        unsafe {
            self.folder.RegisterTask(
                &BSTR::from(path),
                &BSTR::from(xml),
                TASK_CREATE_OR_UPDATE.0,
                &none,
                &none,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &none,
            )
        }
        .map(drop)
        .map_err(error)
    }

    /// Deletes the task at `path`, then its folder when no other task is
    /// left in it; `false` when there was no task.
    pub fn delete(&self, path: &str) -> io::Result<bool> {
        // SAFETY: the folder is a live object of this thread.
        let deleted = match unsafe { self.folder.DeleteTask(&BSTR::from(path), 0) } {
            Ok(()) => true,
            Err(e) if not_found(&e) => false,
            Err(e) => return Err(error(e)),
        };
        if let Some((folder, _)) = path.rsplit_once('\\')
            && !folder.is_empty()
        {
            // SAFETY: the folder is a live object of this thread.
            match unsafe { self.folder.DeleteFolder(&BSTR::from(folder), 0) } {
                // The folder is shared by every user: it still holds another
                // user's task, or another user created it, and only its
                // creator may delete it.
                Err(e)
                    if e.code() != ERROR_DIR_NOT_EMPTY.to_hresult()
                        && e.code() != ERROR_ACCESS_DENIED.to_hresult()
                        && !not_found(&e) =>
                {
                    return Err(error(e));
                }
                _ => {}
            }
        }
        Ok(deleted)
    }
}

/// Whether `error` says that a task or folder does not exist.
fn not_found(error: &windows::core::Error) -> bool {
    error.code() == ERROR_FILE_NOT_FOUND.to_hresult()
        || error.code() == ERROR_PATH_NOT_FOUND.to_hresult()
}

/// A registered task, alive as long as the [`Scheduler`] it came from.
pub struct Task<'a>(IRegisteredTask, PhantomData<&'a Scheduler>);

impl Task<'_> {
    /// Whether an instance runs, or is about to.
    pub fn running(&self) -> io::Result<bool> {
        // SAFETY: the task is a live object of this thread.
        let state = unsafe { self.0.State() }.map_err(error)?;
        Ok(state == TASK_STATE_RUNNING || state == TASK_STATE_QUEUED)
    }

    /// Runs the task now. An instance already running stays the only one,
    /// as the task's `IgnoreNew` says.
    pub fn run(&self) -> io::Result<()> {
        // SAFETY: the task is a live object of this thread.
        unsafe { self.0.Run(&VARIANT::default()) }
            .map(drop)
            .map_err(error)
    }

    /// Ends every running instance of the task, killing its process.
    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the task is a live object of this thread.
        unsafe { self.0.Stop(0) }.map_err(error)
    }

    /// Whether the task runs `command` with no argument, as the only
    /// action, enabled, with no trigger, no time limit, on battery too,
    /// and one instance at a time: what `units::TASK` registers.
    pub fn runs_only(&self, command: &str) -> io::Result<bool> {
        // SAFETY: the task and the objects read from it are live objects of
        // this thread, and every out-pointer is valid for writes.
        unsafe {
            if !self.0.Enabled().map_err(error)?.as_bool() {
                return Ok(false);
            }
            let definition = self.0.Definition().map_err(error)?;
            let mut count = 0;
            definition
                .Triggers()
                .map_err(error)?
                .Count(&mut count)
                .map_err(error)?;
            if count != 0 {
                return Ok(false);
            }
            let actions = definition.Actions().map_err(error)?;
            actions.Count(&mut count).map_err(error)?;
            if count != 1 {
                return Ok(false);
            }
            // Items count from 1.
            let Ok(exec) = actions.get_Item(1).map_err(error)?.cast::<IExecAction>() else {
                return Ok(false);
            };
            let (mut path, mut arguments) = (BSTR::new(), BSTR::new());
            exec.Path(&mut path).map_err(error)?;
            exec.Arguments(&mut arguments).map_err(error)?;

            let settings = definition.Settings().map_err(error)?;
            let mut limit = BSTR::new();
            settings.ExecutionTimeLimit(&mut limit).map_err(error)?;
            let (mut refused_on_battery, mut stopped_on_battery) =
                (VARIANT_BOOL::default(), VARIANT_BOOL::default());
            settings
                .DisallowStartIfOnBatteries(&mut refused_on_battery)
                .map_err(error)?;
            settings
                .StopIfGoingOnBatteries(&mut stopped_on_battery)
                .map_err(error)?;
            let mut instances = TASK_INSTANCES_POLICY::default();
            settings.MultipleInstances(&mut instances).map_err(error)?;

            Ok(path == command
                && arguments.is_empty()
                && limit == "PT0S"
                && !refused_on_battery.as_bool()
                && !stopped_on_battery.as_bool()
                && instances == TASK_INSTANCES_IGNORE_NEW)
        }
    }
}

/// COM, initialized on this thread until dropped.
struct Com {
    /// Whether this initialization is to undo: not when the thread had
    /// already initialized COM in another mode, which serves as well.
    owned: bool,
}

impl Com {
    fn init() -> io::Result<Self> {
        // SAFETY: undone on drop, on the same thread, the type not being
        // `Send`.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self { owned: false });
        }
        result.ok().map_err(error)?;
        Ok(Self { owned: true })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: matches the successful initialization of `init`.
            unsafe { CoUninitialize() };
        }
    }
}

fn error(error: windows::core::Error) -> io::Error {
    io::Error::other(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program of the window subsystem that exits at once, so that
    /// running the task opens no window.
    const HARMLESS: &str = r"C:\Windows\System32\rundll32.exe";

    /// The task's XML, running `command`.
    fn xml(command: &str) -> String {
        nowcast_daemon::TASK.replace("@NOWCASTD@", command)
    }

    /// A task path of this test run, in a folder of its own beside nowcast's,
    /// as `\nowcast\<SID>` is: the task and its folder are deleted when
    /// dropped.
    struct TestTask(String);

    impl TestTask {
        fn new(what: &str) -> Self {
            Self::in_folder_of(what, "nowcast-test-task")
        }

        /// The task `name`, in the folder of the test `what`.
        fn in_folder_of(what: &str, name: &str) -> Self {
            Self(format!(r"{}\{name}", folder(what)))
        }
    }

    impl Drop for TestTask {
        fn drop(&mut self) {
            if let Ok(scheduler) = Scheduler::connect() {
                let _ = scheduler.delete(&self.0);
            }
        }
    }

    /// The folder of the test `what`.
    fn folder(what: &str) -> String {
        format!(r"\nowcast-test-{what}-{}", std::process::id())
    }

    /// Whether the folder at `path` exists.
    fn folder_exists(scheduler: &Scheduler, path: &str) -> bool {
        // SAFETY: the service is a live object of this thread.
        unsafe { scheduler._service.GetFolder(&BSTR::from(path)) }.is_ok()
    }

    #[test]
    fn a_task_is_registered_read_run_and_deleted_with_its_folder() {
        let scheduler = Scheduler::connect().unwrap();
        let name = TestTask::new("lifecycle");
        // Its folder is missing too.
        assert!(scheduler.task(&name.0).unwrap().is_none());

        scheduler.register(&name.0, &xml(HARMLESS)).unwrap();
        assert!(folder_exists(&scheduler, &folder("lifecycle")));
        let task = scheduler
            .task(&name.0)
            .unwrap()
            .expect("the task is registered");
        assert!(task.runs_only(HARMLESS).unwrap());
        assert!(!task.runs_only(r"C:\Windows\System32\other.exe").unwrap());
        task.run().unwrap();
        task.end().unwrap();
        drop(task);

        assert!(scheduler.delete(&name.0).unwrap());
        assert!(scheduler.task(&name.0).unwrap().is_none());
        assert!(!folder_exists(&scheduler, &folder("lifecycle")));
        assert!(!scheduler.delete(&name.0).unwrap());
    }

    #[test]
    fn a_folder_holding_another_task_is_kept() {
        let scheduler = Scheduler::connect().unwrap();
        let mine = TestTask::in_folder_of("shared", "nowcast-test-mine");
        let other = TestTask::in_folder_of("shared", "nowcast-test-other");
        scheduler.register(&mine.0, &xml(HARMLESS)).unwrap();
        scheduler.register(&other.0, &xml(HARMLESS)).unwrap();

        assert!(scheduler.delete(&mine.0).unwrap());
        assert!(folder_exists(&scheduler, &folder("shared")));
        assert!(scheduler.task(&other.0).unwrap().is_some());

        assert!(scheduler.delete(&other.0).unwrap());
        assert!(!folder_exists(&scheduler, &folder("shared")));
    }

    #[test]
    fn a_task_changed_since_is_told_apart() {
        let scheduler = Scheduler::connect().unwrap();
        let name = TestTask::new("changed");
        let limited =
            xml(HARMLESS).replace("<ExecutionTimeLimit>PT0S<", "<ExecutionTimeLimit>PT72H<");
        scheduler.register(&name.0, &limited).unwrap();
        let task = scheduler.task(&name.0).unwrap().unwrap();
        assert!(!task.runs_only(HARMLESS).unwrap());

        // Registering again replaces it.
        scheduler.register(&name.0, &xml(HARMLESS)).unwrap();
        let task = scheduler.task(&name.0).unwrap().unwrap();
        assert!(task.runs_only(HARMLESS).unwrap());
    }
}
