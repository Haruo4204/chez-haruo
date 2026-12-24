//! Who made a program, as far as Windows can tell.

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
};
#[cfg(windows)]
use windows_sys::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};

/// Who signed the file: the name in its certificate, when its Authenticode
/// signature is valid and chained to a root Windows trusts (blocking).
#[cfg(windows)]
pub fn signer(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut file;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` points at `file`, which points at `wide`; all three
    // outlive both calls. The close call frees the state the verify
    // call left in `data`.
    let trusted = unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    } == 0;
    // SAFETY: the state data is valid until the close call below.
    let name = trusted.then(|| unsafe { signer_name(&data) }).flatten();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above.
    unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
    }
    name
}

#[cfg(not(windows))]
pub fn signer(_path: &Path) -> Option<String> {
    None
}

/// The line under "Run this installer?" (on the UI thread).
pub fn words(signer: Option<String>) -> Option<gpui::SharedString> {
    if !cfg!(windows) {
        return None;
    }
    Some(match signer {
        Some(name) => crate::app::tr_with("safety.publisher", &[("name", name.into())]),
        None => crate::app::tr("safety.publisher_unknown"),
    })
}

/// The signing certificate's subject name.
///
/// # Safety
/// `data` holds the state of a successful verify call, not yet closed.
#[cfg(windows)]
unsafe fn signer_name(data: &WINTRUST_DATA) -> Option<String> {
    // SAFETY: the caller's state data; each pointer is checked before use.
    unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        // the chain's first certificate is the one that signed
        let cert = (*(*signer).pasCertChain).pCert;
        if cert.is_null() {
            return None;
        }
        let mut name = [0u16; 256];
        let len = CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            name.as_mut_ptr(),
            name.len() as u32,
        ) as usize;
        // the length counts the terminating NUL
        (len > 1).then(|| String::from_utf16_lossy(&name[..len - 1]))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_a_signed_program_has_a_publisher() {
        let ours = std::env::current_exe().unwrap();
        assert_eq!(signer(&ours), None);
        assert_eq!(signer(Path::new("C:/no/such/file.exe")), None);
        let defender = std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap())
            .join(r"Windows Defender\MpCmdRun.exe");
        if defender.is_file() {
            assert!(signer(&defender).is_some_and(|name| name.starts_with("Microsoft")));
        }
    }
}
