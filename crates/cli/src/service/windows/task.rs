//! The user's scheduled tasks, through the Task Scheduler's COM interface:
//! registering, reading, running, ending and deleting one, in the root
//! folder, without administrator rights.

use std::io;
use std::marker::PhantomData;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, RPC_E_CHANGED_MODE, VARIANT_BOOL};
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

    /// The task `name`, `None` when there is none.
    pub fn task(&self, name: &str) -> io::Result<Option<Task<'_>>> {
        // SAFETY: the folder is a live object of this thread.
        match unsafe { self.folder.GetTask(&BSTR::from(name)) } {
            Ok(task) => Ok(Some(Task(task, PhantomData))),
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
            Err(e) => Err(error(e)),
        }
    }

    /// Registers `xml` as the task `name`, replacing any task of that
    /// name, to run as the user, only while the user is logged on.
    pub fn register(&self, name: &str, xml: &str) -> io::Result<()> {
        let none = VARIANT::default();
        // SAFETY: the folder is a live object of this thread.
        unsafe {
            self.folder.RegisterTask(
                &BSTR::from(name),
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

    /// Deletes the task `name`; `false` when there was none.
    pub fn delete(&self, name: &str) -> io::Result<bool> {
        // SAFETY: the folder is a live object of this thread.
        match unsafe { self.folder.DeleteTask(&BSTR::from(name), 0) } {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(error(e)),
        }
    }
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

    /// A task name of this test run, deleted when dropped.
    struct TestTask(String);

    impl TestTask {
        fn new(what: &str) -> Self {
            Self(format!("nowcast-test-{what}-{}", std::process::id()))
        }
    }

    impl Drop for TestTask {
        fn drop(&mut self) {
            if let Ok(scheduler) = Scheduler::connect() {
                let _ = scheduler.delete(&self.0);
            }
        }
    }

    #[test]
    fn a_task_is_registered_read_run_and_deleted() {
        let scheduler = Scheduler::connect().unwrap();
        let name = TestTask::new("lifecycle");
        assert!(scheduler.task(&name.0).unwrap().is_none());

        scheduler.register(&name.0, &xml(HARMLESS)).unwrap();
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
        assert!(!scheduler.delete(&name.0).unwrap());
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
