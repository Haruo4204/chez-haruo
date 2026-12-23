//! The running processes, keyed by lowercase name and valued by executable
//! path, plus the Linux details the watcher matches on (cwd, AppImage, Wine
//! prefix).

use std::collections::{HashMap, HashSet};

#[cfg(not(windows))]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::linux_match::LinuxProcess;

/// The Linux process evidence (bounded /proc reads, an allowlisted
/// environment), shared with hydra-capture.
#[cfg(target_os = "linux")]
use hydra_capture::linux_process;

#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    pub cwd: Option<String>,
    /// Linux: WINEPREFIX, STEAM_COMPAT_DATA_PATH, APPIMAGE and
    /// HYDRA_EPIC_INVOCATION_ID only (linux_process.rs ENV_ALLOWLIST).
    pub environ: HashMap<String, String>,
    /// Linux process evidence for Epic launches: the kernel start ticks,
    /// the invocation marker, the canonical prefix, the Windows executable
    /// a Wine process runs and whether the inspection completed.
    pub start_time: Option<String>,
    pub invocation_id: Option<String>,
    pub wine_prefix_path: Option<String>,
    pub pe_executable_path: Option<String>,
    pub inspection_complete: Option<bool>,
}

impl ProcessInfo {
    pub fn env(&self, key: &str) -> Option<&str> {
        self.environ
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
}

/// The process snapshot, then each process's path through a handle that can
/// only query basic information (PROCESS_QUERY_LIMITED_INFORMATION). sysinfo
/// isn't used here: it asks every process, games included, for read access
/// to its memory, which anti-cheats watch for.
#[cfg(windows)]
pub fn list() -> Vec<ProcessInfo> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut processes = Vec::new();
    // SAFETY: plain Win32 calls; the snapshot handle is ours and closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            log::warn!(
                "Process snapshot unavailable: {}",
                std::io::Error::last_os_error()
            );
            return processes;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            processes.push(ProcessInfo {
                pid: entry.th32ProcessID,
                parent_pid: (entry.th32ParentProcessID != 0).then_some(entry.th32ParentProcessID),
                name: String::from_utf16_lossy(&entry.szExeFile[..length]),
                exe: image_path(entry.th32ProcessID),
                ..ProcessInfo::default()
            });
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    processes.sort_by(|a, b| a.pid.cmp(&b.pid).then_with(|| a.name.cmp(&b.name)));
    processes
}

/// The process's executable, None when it can't be opened (system processes).
#[cfg(windows)]
fn image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    /// The longest path Windows takes.
    const MAX_PATH_UNITS: usize = 32_768;
    if pid == 0 {
        return None;
    }
    let mut buffer = vec![0u16; MAX_PATH_UNITS];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` is the buffer's size; the handle is ours and closed.
    let found = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let found = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut length,
        );
        CloseHandle(handle);
        found != 0
    };
    (found && length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

#[cfg(not(windows))]
pub fn list() -> Vec<ProcessInfo> {
    let mut system = match System::new() {
        Ok(system) => system,
        Err(error) => {
            log::warn!("sysinfo unavailable: {error}");
            return Vec::new();
        }
    };
    // The watcher matches on the exe and the cwd.
    let kind = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .with_cwd(UpdateKind::Always)
        .without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let mut processes: Vec<ProcessInfo> = system
        .processes()
        .values()
        .filter(|p| p.thread_kind().is_none())
        .map(|p| {
            let name = p.name().to_string_lossy().into_owned();
            let mut info = ProcessInfo {
                pid: p.pid().as_u32(),
                parent_pid: p.parent().map(|pid| pid.as_u32()),
                exe: p.exe().map(|e| e.to_string_lossy().into_owned()),
                cwd: p.cwd().map(|c| c.to_string_lossy().into_owned()),
                ..ProcessInfo::default()
            };
            #[cfg(target_os = "linux")]
            {
                let inspection =
                    linux_process::inspect_process(p.pid().as_u32(), p.exe(), &name, p.cwd());
                info.environ = inspection.environment;
                info.start_time = inspection.start_time;
                info.invocation_id = inspection.invocation_id;
                info.wine_prefix_path = inspection.wine_prefix_path;
                info.pe_executable_path = inspection.pe_executable_path;
                info.inspection_complete = Some(inspection.complete);
            }
            info.name = name;
            info
        })
        .collect();
    processes.sort_by(|a, b| a.pid.cmp(&b.pid).then_with(|| a.name.cmp(&b.name)));
    processes
}

/// The path a process is filed under: the exe on Windows, cwd + name
/// elsewhere.
fn map_value(p: &ProcessInfo) -> Option<String> {
    let value = if cfg!(windows) {
        p.exe.clone()
    } else {
        Some(
            std::path::Path::new(p.cwd.as_deref().unwrap_or_default())
                .join(&p.name)
                .to_string_lossy()
                .into_owned(),
        )
    };
    value.filter(|v| !v.is_empty())
}

/// Lowercase name -> paths.
pub fn process_map(processes: &[ProcessInfo]) -> HashMap<String, HashSet<String>> {
    let mut map: HashMap<String, HashSet<String>> = HashMap::new();
    for p in processes {
        let key = p.name.to_lowercase();
        let Some(value) = map_value(p) else {
            continue;
        };
        if key.is_empty() {
            continue;
        }
        map.entry(key).or_default().insert(value);
    }
    map
}

/// Process path -> STEAM_COMPAT_DATA_PATH (Proton games).
pub fn wine_prefix_map(processes: &[ProcessInfo]) -> HashMap<String, String> {
    processes
        .iter()
        .filter(|p| !p.name.is_empty())
        .filter_map(|p| {
            let prefix = p.env("STEAM_COMPAT_DATA_PATH")?;
            Some((map_value(p)?, prefix.to_string()))
        })
        .collect()
}

/// The Linux matching view. AppImage paths are canonicalized
/// and lowercased; the Steam compat path keeps its canonical case.
pub fn linux_processes(processes: &[ProcessInfo]) -> Vec<LinuxProcess> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let mut app_images: HashMap<&str, String> = HashMap::new();
    let mut compat_prefixes: HashMap<&str, String> = HashMap::new();
    let paths = crate::linux_match::PathCache::global();
    processes
        .iter()
        .filter(|p| !p.name.is_empty() && map_value(p).is_some())
        .map(|p| LinuxProcess {
            name: p.name.to_lowercase(),
            cwd: p.cwd.as_deref().unwrap_or_default().to_lowercase(),
            exe: p.exe.as_deref().unwrap_or_default().to_lowercase(),
            pid: p.pid,
            app_image_path: p.env("APPIMAGE").map(|path| {
                app_images
                    .entry(path)
                    .or_insert_with(|| paths.canonical_executable(path).to_lowercase())
                    .clone()
            }),
            steam_compat_data_path: p.env("STEAM_COMPAT_DATA_PATH").map(|path| {
                compat_prefixes
                    .entry(path)
                    .or_insert_with(|| paths.canonical_directory(path))
                    .clone()
            }),
            wine_prefix_path: p.wine_prefix_path.clone(),
            pe_executable_path: p.pe_executable_path.as_deref().map(str::to_lowercase),
        })
        .collect()
}

/// Closes a process: `taskkill /F` on Windows, SIGTERM elsewhere. When
/// that fails (a game running elevated, or as another user) it asks to
/// close it elevated: `taskkill /PID` behind a UAC prompt, or `kill -9`
/// through pkexec.
pub fn kill(pid: u32) {
    if hydra_core::test_mode::block("process kill") {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let forced = hydra_core::process::command("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        // taskkill's 128: no such process (it has exited since the scan)
        const NOT_FOUND: i32 = 128;
        match forced {
            Ok(output) if output.status.success() => {}
            Ok(output) if output.status.code() == Some(NOT_FOUND) => {}
            result => {
                log::warn!(
                    "Failed to close process {pid} ({}), asking to close it elevated",
                    result.map_or_else(
                        |e| e.to_string(),
                        |o| String::from_utf8_lossy(&o.stderr).trim().to_string()
                    )
                );
                // `taskkill /PID <pid>` run as administrator ("RunAs")
                let script = format!(
                    "Start-Process -FilePath taskkill -ArgumentList '/PID','{pid}' -Verb RunAs -WindowStyle Hidden -Wait"
                );
                std::thread::spawn(move || {
                    let elevated = hydra_core::process::command("powershell")
                        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output();
                    match elevated {
                        Ok(output) if output.status.success() => {}
                        Ok(output) => log::error!(
                            "Failed to close process {pid} elevated: {}",
                            String::from_utf8_lossy(&output.stderr).trim()
                        ),
                        Err(error) => {
                            log::error!("Failed to close process {pid} elevated: {error}")
                        }
                    }
                });
            }
        }
    }
    #[cfg(unix)]
    {
        // SAFETY: kill(2) with a plain pid and signal.
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0 {
            return;
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EPERM) {
            log::error!("Failed to close process {pid}: {error}");
            return;
        }
        // `kill -9 <pid>` through pkexec
        log::warn!("Failed to close process {pid} ({error}), asking to close it elevated");
        std::thread::spawn(move || {
            match hydra_core::process::command("pkexec")
                .args(["kill", "-9", &pid.to_string()])
                .output()
            {
                Ok(output) if output.status.success() => {}
                Ok(output) => log::error!(
                    "Failed to close process {pid} elevated: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
                Err(error) => log::error!("Failed to close process {pid} elevated: {error}"),
            }
        });
    }
}

/// SIGKILL, or TerminateProcess on Windows, with no elevated retry (stale
/// Wine processes before a launch, a relaunched shadPS4 core). The error is
/// the caller's to log.
pub fn kill_hard(pid: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        // SAFETY: kill(2) with a plain pid and signal.
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        // SAFETY: plain Win32 calls on a handle we own and close.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let terminated = TerminateProcess(handle, 1);
            let error = std::io::Error::last_os_error();
            CloseHandle(handle);
            if terminated == 0 {
                return Err(error);
            }
        }
    }
    Ok(())
}
