//! Starting an installer the way Windows starts a double-clicked file, so
//! SmartScreen and the administrator prompt do their part.

use std::path::Path;

/// What came of it.
pub enum Started {
    Running(Process),
    /// Another program took it over: there is nothing to wait for.
    Handed,
    /// The user said no to Windows' question.
    Refused,
    Failed(u32),
}

/// The running installer.
pub struct Process(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a process handle may be used and closed from any thread.
unsafe impl Send for Process {}

impl Process {
    /// Waits for it to close; its exit code.
    pub fn wait(self) -> Option<i32> {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        let mut code = 0u32;
        // SAFETY: the handle is ours and open until drop.
        unsafe {
            (WaitForSingleObject(self.0, INFINITE) == WAIT_OBJECT_0
                && GetExitCodeProcess(self.0, &mut code) != 0)
                .then_some(code as i32)
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Starts `path` in its own folder and waits until Windows has asked what it
/// asks (blocking).
pub fn start(path: &Path) -> Started {
    start_with(path, "")
}

/// [`start`] with arguments, as one line.
pub fn start_with(path: &Path, arguments: &str) -> Started {
    // Windows would say so in a box of its own
    if !path.is_file() {
        return Started::Failed(windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND);
    }
    let path = path.to_path_buf();
    let arguments = arguments.to_string();
    std::thread::Builder::new()
        .name("start-installer".into())
        .spawn(move || open(&path, &arguments))
        .ok()
        .and_then(|thread| thread.join().ok())
        .unwrap_or(Started::Failed(0))
}

fn open(path: &Path, arguments: &str) -> Started {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |text: &std::ffi::OsStr| -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    };
    let target = crate::shell_path(&path.to_string_lossy());
    let file = wide(target.as_ref());
    let parameters = wide(arguments.as_ref());
    let folder = wide(Path::new(&target).parent().unwrap_or(path).as_os_str());
    // SAFETY: the texts outlive the call; COM is closed when it was opened.
    unsafe {
        let com = CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
        info.lpFile = file.as_ptr();
        if !arguments.is_empty() {
            info.lpParameters = parameters.as_ptr();
        }
        info.lpDirectory = folder.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        let opened = ShellExecuteExW(&mut info) != 0;
        let error = GetLastError();
        if com >= 0 {
            CoUninitialize();
        }
        match (opened, error) {
            (true, _) if info.hProcess.is_null() => Started::Handed,
            (true, _) => Started::Running(Process(info.hProcess)),
            (false, ERROR_CANCELLED) => Started::Refused,
            (false, error) => Started::Failed(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program of Windows' own that says something and closes.
    #[test]
    fn waits_for_what_it_started_and_reports_what_is_missing() {
        let program = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\hostname.exe");
        match start(&program) {
            Started::Running(process) => assert_eq!(process.wait(), Some(0)),
            _ => panic!("it didn't start"),
        }
        assert!(matches!(
            start(Path::new(r"C:\no\such\installer.exe")),
            Started::Failed(_)
        ));
    }
}
