use std::ffi::OsStr;
use std::process::Stdio;
use tokio::process::{Child, Command};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "windows")]
pub struct JobManager {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(target_os = "windows")]
unsafe impl Send for JobManager {}
#[cfg(target_os = "windows")]
unsafe impl Sync for JobManager {}

#[cfg(target_os = "windows")]
impl JobManager {
    pub fn new() -> Result<Self, String> {
        use std::ffi::c_void;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let handle = CreateJobObjectW(None, None)
                .map_err(|e| format!("Failed to create Windows Job Object: {e}"))?;

            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|e| format!("Failed to configure Job Object limits: {e}"))?;

            Ok(Self { handle })
        }
    }

    pub fn attach_child(&self, child: &Child) {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        if let Some(raw) = child.raw_handle() {
            unsafe {
                let proc_handle = HANDLE(raw as *mut c_void);
                let _ = AssignProcessToJobObject(self.handle, proc_handle);
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for JobManager {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub struct JobManager;

#[cfg(not(target_os = "windows"))]
impl JobManager {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }
    pub fn attach_child(&self, _child: &Child) {}
}

pub fn build_hidden_tokio_command<S: AsRef<OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

pub fn spawn_and_attach<I, S>(
    job_manager: &JobManager,
    program: &str,
    args: I,
) -> Result<Child, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = build_hidden_tokio_command(program);
    cmd.args(args);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn '{program}': {e}"))?;
    job_manager.attach_child(&child);
    Ok(child)
}

pub async fn run_hidden_capture<I, S>(
    job_manager: &JobManager,
    program: &str,
    args: I,
) -> Result<(i32, String, String), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let child = spawn_and_attach(job_manager, program, args)?;
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("Process '{program}' failed: {e}"))?;

    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    Ok((code, stdout, stderr))
}
