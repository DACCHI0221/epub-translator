use std::io;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle};

#[cfg(windows)]
static CHILD_JOB: OnceLock<Option<usize>> = OnceLock::new();

static PANIC_CLEANUPS: OnceLock<Mutex<Vec<Box<dyn Fn() + Send + 'static>>>> = OnceLock::new();

#[cfg(windows)]
fn get_or_init_kill_on_close_job() -> Option<usize> {
    *CHILD_JOB.get_or_init(|| {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let res = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if res.is_err() {
                let _ = CloseHandle(job);
                return None;
            }
            // Keep the handle open for the lifetime of the process so the kernel
            // automatically terminates all assigned child processes on any exit.
            Some(job.0 as usize)
        }
    })
}

pub async fn wait_for_cancel(cancel: &Arc<AtomicBool>) {
    while !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub struct ScopedChildJob {
    #[cfg(windows)]
    handle: Option<usize>,
}

impl ScopedChildJob {
    pub fn new_for_child(child: &Child) -> Option<Self> {
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use std::mem::size_of;
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            };

            unsafe {
                let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const c_void,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .is_err()
                {
                    let _ = CloseHandle(job);
                    return None;
                }
                if AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).is_err() {
                    let _ = CloseHandle(job);
                    return None;
                }
                Some(Self {
                    handle: Some(job.0 as usize),
                })
            }
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            Some(Self {})
        }
    }

    pub fn terminate(&mut self) {
        #[cfg(windows)]
        {
            if let Some(raw) = self.handle.take() {
                use std::ffi::c_void;
                use windows::Win32::Foundation::{CloseHandle, HANDLE};
                use windows::Win32::System::JobObjects::TerminateJobObject;
                unsafe {
                    let h = HANDLE(raw as *mut c_void);
                    let _ = TerminateJobObject(h, 1);
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

impl Drop for ScopedChildJob {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if let Some(raw) = self.handle.take() {
                use std::ffi::c_void;
                use windows::Win32::Foundation::{CloseHandle, HANDLE};
                unsafe {
                    let _ = CloseHandle(HANDLE(raw as *mut c_void));
                }
            }
        }
    }
}

pub fn kill_child_process_tree(child: &mut Child, job: &mut Option<ScopedChildJob>) {
    let had_job = job.is_some();
    if let Some(mut j) = job.take() {
        j.terminate();
    }
    let _ = child.kill();
    #[cfg(windows)]
    if !had_job {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(not(windows))]
    let _ = had_job;
}

pub fn assign_child_to_kill_on_close_job(child: &Child) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        let Some(job_raw) = get_or_init_kill_on_close_job() else {
            return;
        };
        unsafe {
            let _ = AssignProcessToJobObject(
                HANDLE(job_raw as *mut c_void),
                HANDLE(child.as_raw_handle()),
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = child;
    }
}

pub fn create_sync_pipe(parent_reads: bool) -> io::Result<(std::fs::File, Stdio)> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{
            CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT,
        };
        use windows::Win32::System::Pipes::CreatePipe;

        let mut read_h = HANDLE::default();
        let mut write_h = HANDLE::default();
        unsafe {
            CreatePipe(&mut read_h, &mut write_h, None, 0)
                .map_err(|e| io::Error::other(format!("CreatePipe 실패: {e}")))?;
        }

        let (parent_h, child_h) = if parent_reads {
            (read_h, write_h)
        } else {
            (write_h, read_h)
        };

        // Mark only the child end inheritable so the parent end stays private and EOF works.
        if let Err(e) = unsafe {
            SetHandleInformation(child_h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
        } {
            unsafe {
                let _ = CloseHandle(parent_h);
                let _ = CloseHandle(child_h);
            }
            return Err(io::Error::other(format!(
                "SetHandleInformation 실패: {e}"
            )));
        }

        let parent_file = unsafe { std::fs::File::from_raw_handle(parent_h.0) };
        let child_stdio = unsafe { Stdio::from_raw_handle(child_h.0) };
        Ok((parent_file, child_stdio))
    }
    #[cfg(not(windows))]
    {
        let _ = parent_reads;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "create_sync_pipe is only implemented on Windows",
        ))
    }
}

pub fn register_panic_cleanup(f: impl Fn() + Send + 'static) {
    let registry = PANIC_CLEANUPS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    guard.push(Box::new(f));
}

pub fn run_panic_cleanups() {
    let Some(registry) = PANIC_CLEANUPS.get() else {
        return;
    };
    let guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    for cleanup in guard.iter() {
        cleanup();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[test]
    fn test_create_sync_pipe_round_trip() {
        let (mut reader, child_stdout) = create_sync_pipe(true).expect("sync pipe");
        let mut child = Command::new("cmd.exe")
            .args(["/C", "echo hello_sync_pipe"])
            .stdout(child_stdout)
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn cmd");
        assign_child_to_kill_on_close_job(&child);

        let mut out = String::new();
        reader.read_to_string(&mut out).expect("read stdout");
        let status = child.wait().expect("wait cmd");
        assert!(status.success());
        assert!(out.contains("hello_sync_pipe"), "got: {out:?}");
    }

    #[test]
    fn test_job_object_assign_succeeds() {
        assert!(get_or_init_kill_on_close_job().is_some());
        let mut child = Command::new("cmd.exe")
            .args(["/C", "exit 0"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn cmd");
        assign_child_to_kill_on_close_job(&child);
        let status = child.wait().expect("wait cmd");
        assert!(status.success());
    }

    #[test]
    fn test_scoped_child_job_terminates_process() {
        let mut child = Command::new("cmd.exe")
            .args(["/C", "ping -n 10 127.0.0.1 >nul"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn long cmd");
        let mut job = ScopedChildJob::new_for_child(&child);
        assert!(job.is_some());
        let start = std::time::Instant::now();
        kill_child_process_tree(&mut child, &mut job);
        let _ = child.wait();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
