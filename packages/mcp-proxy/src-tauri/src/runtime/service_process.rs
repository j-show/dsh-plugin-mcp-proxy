//! Background service launch without inheriting maintenance-command pipe handles.
use crate::{service::Options, RuntimeError};
use std::path::Path;
#[cfg(not(windows))]
pub(crate) type Child = std::process::Child;
#[cfg(not(windows))]
pub(crate) fn spawn(
    executable: &Path,
    options: &Options,
    cwd: &Path,
) -> Result<Child, RuntimeError> {
    use std::process::{Command, Stdio};
    Command::new(executable)
        .arg("--service")
        .arg(serde_json::to_string(options).map_err(|_| RuntimeError::InvalidSettings)?)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| RuntimeError::Unavailable)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        io,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::ExitStatusExt,
        },
        process::ExitStatus,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            CreateProcessW, GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW,
            PROCESS_INFORMATION, STARTUPINFOW,
        },
    };
    pub(crate) struct Child {
        pid: u32,
        handle: OwnedHandle,
    }
    impl Child {
        pub(crate) fn id(&self) -> u32 {
            self.pid
        }
        pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    if unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    fn quote(value: &str) -> String {
        let mut result = String::from("\"");
        let mut slashes = 0;
        for ch in value.chars() {
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            result.push_str(&"\\".repeat(if ch == '"' { slashes * 2 + 1 } else { slashes }));
            result.push(ch);
            slashes = 0;
        }
        result.push_str(&"\\".repeat(slashes * 2));
        result.push('"');
        result
    }
    fn wide(value: &std::ffi::OsStr) -> Result<Vec<u16>, RuntimeError> {
        let mut value = value.encode_wide().collect::<Vec<_>>();
        if value.contains(&0) {
            return Err(RuntimeError::InvalidSettings);
        }
        value.push(0);
        Ok(value)
    }
    pub(crate) fn spawn(
        executable: &Path,
        options: &Options,
        cwd: &Path,
    ) -> Result<Child, RuntimeError> {
        let exe = wide(executable.as_os_str())?;
        let directory = wide(cwd.as_os_str())?;
        let options = serde_json::to_string(options).map_err(|_| RuntimeError::InvalidSettings)?;
        let command = format!(
            "{} --service {}",
            quote(executable.to_str().ok_or(RuntimeError::InvalidSettings)?),
            quote(&options)
        );
        let mut command = wide(std::ffi::OsStr::new(&command))?;
        let info = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        // The service has no standard I/O contract. Inherit NO handles, including
        // pipe duplicates from an upstream CLI; otherwise execFile cannot observe EOF.
        if unsafe {
            CreateProcessW(
                exe.as_ptr(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_NO_WINDOW,
                std::ptr::null(),
                directory.as_ptr(),
                &info,
                &mut process,
            )
        } == 0
        {
            return Err(RuntimeError::Unavailable);
        }
        unsafe {
            CloseHandle(process.hThread);
        }
        Ok(Child {
            pid: process.dwProcessId,
            handle: unsafe { OwnedHandle::from_raw_handle(process.hProcess) },
        })
    }
}
#[cfg(windows)]
pub(crate) use windows::{spawn, Child};
