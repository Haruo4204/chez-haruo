use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use gpui::{App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, PROPERTYKEY, WPARAM};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PVCHF_DEFAULT, PropVariantChangeType,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM, STGM_READ, STGM_READWRITE,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    DefSubclassProc, IShellLinkW, RemoveWindowSubclass, SHCNE_UPDATEITEM, SHCNF_PATHW,
    SHChangeNotify, SetWindowSubclass, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, ICON_BIG, ICON_SMALL, SendMessageW, WM_NCDESTROY,
    WM_SETICON,
};
use windows::core::{HSTRING, Interface};

const APP_ID: &str = hydra_brand::APP_USER_MODEL_ID;
const APP_NAME: &str = hydra_brand::NAME;
const WINDOW_SUBCLASS: usize = 1;
const LONG_PATH_CAPACITY: usize = 32_768;
const PROPERTIES: [PROPERTYKEY; 4] = [
    PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchIconResource,
    PKEY_AppUserModel_RelaunchDisplayNameResource,
    PKEY_AppUserModel_ID,
];

pub(crate) fn initialize(cx: &App) {
    cx.set_app_identity(APP_ID, APP_NAME);

    let (Ok(exe), Some(app_data)) = (std::env::current_exe(), std::env::var_os("APPDATA")) else {
        return;
    };
    let pins =
        Path::new(&app_data).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let Ok(entries) = std::fs::read_dir(pins) else {
        return;
    };
    let target: Vec<u16> = exe.as_os_str().encode_wide().collect();
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Err(error) = update_pin(&path, &target)
        {
            log::debug!("Could not update a Hydra taskbar shortcut: {error}");
        }
    }
}

/// After an update: Windows reads the program's icon again for the shortcuts
/// that show it.
pub(crate) fn program_changed() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let path = HSTRING::from(exe.as_os_str());
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(path.as_ptr().cast()),
            None,
        );
    }
}

fn load_shortcut(path: &HSTRING, mode: STGM) -> windows::core::Result<IShellLinkW> {
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shortcut.cast::<IPersistFile>()?.Load(path, mode)?;
        Ok(shortcut)
    }
}

/// Gives the pinned shortcut to `exe` Hydra's AppUserModel ID. Every pin is
/// read with `STGM_READ`; only Hydra's own pin, when it lacks the ID or shows
/// an earlier logo, is opened again to write it. With every pin opened read-write, Kaspersky's
/// rollback listed the Chrome and Explorer pins as changed by Hydra
/// (LBX-1723).
fn update_pin(path: &Path, exe: &[u16]) -> windows::core::Result<()> {
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        let shortcut = load_shortcut(&path, STGM_READ)?;

        let mut arguments = [0u16; 2];
        shortcut.GetArguments(&mut arguments)?;
        if arguments[0] != 0 {
            return Ok(());
        }

        let mut target = vec![0u16; LONG_PATH_CAPACITY];
        shortcut.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        let target = target.split(|&unit| unit == 0).next().unwrap_or_default();
        if CompareStringOrdinal(target, exe, true) != CSTR_EQUAL {
            return Ok(());
        }

        let store: IPropertyStore = shortcut.cast()?;
        let named = !store.GetValue(&PKEY_AppUserModel_ID)?.is_empty();
        // A pin made from the open window keeps the icon's number, which the
        // next logo takes away. An icon from another file is the person's own.
        let mut icon = vec![0u16; LONG_PATH_CAPACITY];
        let mut index = 0;
        shortcut.GetIconLocation(&mut icon, &mut index)?;
        let icon = icon.split(|&unit| unit == 0).next().unwrap_or_default();
        let ours = icon.is_empty() || CompareStringOrdinal(icon, exe, true) == CSTR_EQUAL;
        let current = !ours || (!icon.is_empty() && index == icon_index());
        if named && current {
            return Ok(());
        }
        let shortcut = load_shortcut(&path, STGM_READWRITE)?;
        if !named {
            write_string(&shortcut.cast()?, &PKEY_AppUserModel_ID, APP_ID)?;
        }
        if !current {
            shortcut.SetIconLocation(&HSTRING::from_wide(exe), icon_index())?;
        }
        shortcut.cast::<IPersistFile>()?.Save(&path, true)?;
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(path.as_ptr().cast()),
            None,
        );
    }
    Ok(())
}

pub(super) fn configure(window: &Window) {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
    else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    set_icon(hwnd);
    if let Err(error) = set_relaunch_properties(hwnd) {
        log::warn!("Could not configure the Hydra taskbar relaunch: {error}");
    }
}

fn set_icon(hwnd: HWND) {
    unsafe {
        let large = GetClassLongPtrW(hwnd, GCLP_HICON);
        if large == 0 {
            return;
        }
        let small = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        let small = if small == 0 { large } else { small };
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(large as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small as isize)),
        );
    }
}

/// Where the taskbar finds the icon: its number changes with the logo
/// (build.rs), or Windows would go on showing the one it remembers.
fn icon_location(exe: &str) -> String {
    format!("{exe},{}", icon_index())
}

/// Negative: a resource's number, not its place in the file.
fn icon_index() -> i32 {
    -env!("TASKBAR_ICON").parse::<i32>().unwrap_or(1)
}

fn set_relaunch_properties(hwnd: HWND) -> anyhow::Result<()> {
    let path = std::env::current_exe()?;
    let exe = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Invalid executable path"))?;
    let values = [
        format!("\"{exe}\""),
        icon_location(exe),
        format!("@{exe},-2"),
        APP_ID.to_owned(),
    ];
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
        if !SetWindowSubclass(hwnd, Some(cleanup_window), WINDOW_SUBCLASS, 0).as_bool() {
            anyhow::bail!("Could not attach taskbar property cleanup");
        }
        for (key, value) in PROPERTIES.iter().zip(&values) {
            write_string(&store, key, value)?;
        }
    }
    Ok(())
}

fn write_string(
    store: &IPropertyStore,
    key: &PROPERTYKEY,
    value: &str,
) -> windows::core::Result<()> {
    let source = PROPVARIANT::from(value);
    let mut value = PROPVARIANT::default();
    unsafe {
        PropVariantChangeType(&mut value, &source, PVCHF_DEFAULT, VT_LPWSTR)?;
        store.SetValue(key, &value)
    }
}

unsafe extern "system" fn cleanup_window(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY {
            if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) {
                let empty = PROPVARIANT::default();
                for key in PROPERTIES.iter().rev() {
                    let _ = store.SetValue(key, &empty);
                }
            }
            let _ = RemoveWindowSubclass(hwnd, Some(cleanup_window), subclass);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    fn shortcut(path: &Path, target: &Path) {
        unsafe {
            let shortcut: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            shortcut
                .SetPath(&HSTRING::from(target.as_os_str()))
                .unwrap();
            let file: IPersistFile = shortcut.cast().unwrap();
            file.Save(&HSTRING::from(path.as_os_str()), true).unwrap();
        }
    }

    fn app_id(path: &Path) -> String {
        let shortcut = load_shortcut(&HSTRING::from(path.as_os_str()), STGM_READ).unwrap();
        let store: IPropertyStore = shortcut.cast().unwrap();
        unsafe { store.GetValue(&PKEY_AppUserModel_ID).unwrap().to_string() }
    }

    fn icon(path: &Path) -> (String, i32) {
        let shortcut = load_shortcut(&HSTRING::from(path.as_os_str()), STGM_READ).unwrap();
        let (mut file, mut index) = (vec![0u16; LONG_PATH_CAPACITY], 0);
        unsafe { shortcut.GetIconLocation(&mut file, &mut index).unwrap() };
        let end = file.iter().position(|&unit| unit == 0).unwrap();
        (String::from_utf16_lossy(&file[..end]), index)
    }

    fn set_icon_of(path: &Path, file: &Path, index: i32) {
        let name = HSTRING::from(path.as_os_str());
        let shortcut = load_shortcut(&name, STGM_READWRITE).unwrap();
        unsafe {
            shortcut
                .SetIconLocation(&HSTRING::from(file.as_os_str()), index)
                .unwrap();
            let file: IPersistFile = shortcut.cast().unwrap();
            file.Save(&name, true).unwrap();
        }
    }

    #[test]
    fn a_pin_gets_the_new_logo_but_keeps_a_chosen_icon() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("hydra-pins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let target: Vec<u16> = exe.as_os_str().encode_wide().collect();
        let (old, chosen) = (dir.join("Old.lnk"), dir.join("Chosen.lnk"));
        shortcut(&old, &exe);
        shortcut(&chosen, &exe);
        update_pin(&old, &target).unwrap();
        // an earlier logo's number, on a pin that already has the ID
        set_icon_of(&old, &exe, -1);
        let own = Path::new(r"C:\Windows\explorer.exe");
        set_icon_of(&chosen, own, 0);

        update_pin(&old, &target).unwrap();
        update_pin(&chosen, &target).unwrap();

        let (file, index) = icon(&old);
        assert!(file.eq_ignore_ascii_case(&exe.to_string_lossy()));
        assert_eq!(index, icon_index());
        assert_eq!(app_id(&old), APP_ID);
        let (file, index) = icon(&chosen);
        assert!(file.eq_ignore_ascii_case(&own.to_string_lossy()));
        assert_eq!(index, 0);
        assert_eq!(app_id(&chosen), APP_ID);
        let before = std::fs::read(&old).unwrap();
        update_pin(&old, &target).unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_pin_to_the_exe_is_written() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("hydra-pins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let other = Path::new(r"C:\Windows\explorer.exe");
        let (own, foreign) = (dir.join("Hydra.lnk"), dir.join("Explorer.lnk"));
        shortcut(&own, &exe);
        shortcut(&foreign, other);
        let foreign_before = std::fs::read(&foreign).unwrap();
        let target: Vec<u16> = exe.as_os_str().encode_wide().collect();

        update_pin(&own, &target).unwrap();
        {
            // Another app's pin, held open with read sharing only: opening it
            // for writing fails, so `update_pin` succeeds only if it reads.
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            let _held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&foreign)
                .unwrap();
            update_pin(&foreign, &target).unwrap();
        }

        assert_eq!(app_id(&own), APP_ID);
        assert_eq!(std::fs::read(&foreign).unwrap(), foreign_before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
