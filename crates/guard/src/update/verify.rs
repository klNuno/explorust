//! What a downloaded installer must be before it runs: the bytes GitHub published, signed by
//! explorust's own certificate, and the installer of the version that was asked for.

use super::{api, release::SETUP};
use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::CryptHashCertificate2;
use windows::Win32::Security::WinTrust::{
    CRYPT_PROVIDER_DATA, CRYPT_PROVIDER_SGNR, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::core::{BOOL, GUID, HSTRING, PCWSTR, w};

api! {
    WinTrust, "wintrust.dll",
    WinVerifyTrust: fn(HWND, *mut GUID, *mut c_void) -> i32,
    WTHelperProvDataFromStateData: fn(HANDLE) -> *mut CRYPT_PROVIDER_DATA,
    WTHelperGetProvSignerFromChain: fn(*mut CRYPT_PROVIDER_DATA, u32, BOOL, u32) -> *mut CRYPT_PROVIDER_SGNR,
}

api! {
    Version, "version.dll",
    GetFileVersionInfoSizeW: fn(PCWSTR, *mut u32) -> u32,
    GetFileVersionInfoW: fn(PCWSTR, u32, u32, *mut c_void) -> BOOL,
    VerQueryValueW: fn(*const c_void, PCWSTR, *mut *mut c_void, *mut u32) -> BOOL,
}

/// `file` is open on `path` and keeps others from changing it.
pub fn setup(file: &File, path: &Path, sha256: &[u8; 32], version: &str, certificate: &[u8]) -> Result<(), String> {
    if hash(file)? != *sha256 {
        return Err("The installer download does not match the release".into());
    }
    if signer(file, path)? != certificate {
        return Err("The installer is not signed by explorust".into());
    }
    let (name, product) = names(path)?;
    if name != SETUP || product != version {
        return Err(format!("Wrong installer or version: {name:?} {product:?}"));
    }
    Ok(())
}

fn hash(mut file: &File) -> Result<[u8; 32], String> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let mut hash = [0; 32];
    let mut size = hash.len() as u32;
    // SAFETY: writes at most `size` bytes to `hash`.
    unsafe { CryptHashCertificate2(w!("SHA256"), 0, None, Some(&bytes), Some(hash.as_mut_ptr()), &mut size) }
        .map_err(|e| format!("SHA-256: {e}"))?;
    if size == 32 { Ok(hash) } else { Err("SHA-256: wrong size".into()) }
}

/// The certificate that signed the file, once Windows trusts the signature.
fn signer(file: &File, path: &Path) -> Result<Vec<u8>, String> {
    let trust = WinTrust::load()?;
    let name = HSTRING::from(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut info;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the structures outlive both calls; the state is read before the second closes it, and
    // every pointer in it is checked first.
    unsafe {
        let status = (trust.WinVerifyTrust)(HWND::default(), &mut action, (&raw mut data).cast());
        let certificate = (|| {
            let provider = (trust.WTHelperProvDataFromStateData)(data.hWVTStateData);
            if status != 0 || provider.is_null() {
                return None;
            }
            let signer = (trust.WTHelperGetProvSignerFromChain)(provider, 0, false.into(), 0).as_ref()?;
            let first = signer.pasCertChain.as_ref().filter(|_| signer.csCertChain > 0)?;
            let context = first.pCert.as_ref()?;
            Some(std::slice::from_raw_parts(context.pbCertEncoded, context.cbCertEncoded as usize).to_vec())
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        (trust.WinVerifyTrust)(HWND::default(), &mut action, (&raw mut data).cast());
        certificate.ok_or(format!("Invalid explorust signature, status {status:#x}"))
    }
}

/// `OriginalFilename` and `ProductVersion` of the file's version resource.
fn names(path: &Path) -> Result<(String, String), String> {
    let version = Version::load()?;
    let path = HSTRING::from(path.as_os_str());
    let missing = "The installer has no version";
    // SAFETY: the block has the size Windows asked for, and every value read lies inside it with
    // the length Windows gives.
    unsafe {
        let size = (version.GetFileVersionInfoSizeW)(PCWSTR(path.as_ptr()), std::ptr::null_mut());
        let mut block = vec![0u8; size as usize];
        if size == 0 || !(version.GetFileVersionInfoW)(PCWSTR(path.as_ptr()), 0, size, block.as_mut_ptr().cast()).as_bool() {
            return Err(missing.into());
        }
        let value = |name: &str| {
            let (mut at, mut length) = (std::ptr::null_mut(), 0);
            let found = (version.VerQueryValueW)(block.as_ptr().cast(), PCWSTR(HSTRING::from(name).as_ptr()), &mut at, &mut length).as_bool();
            (found && !at.is_null() && length > 0).then_some((at, length as usize))
        };
        let (language, _) = value(r"\VarFileInfo\Translation").filter(|v| v.1 >= 4).ok_or(missing)?;
        let [language, page] = language.cast::<[u16; 2]>().read_unaligned();
        let text = |name: &str| {
            let (at, length) = value(&format!(r"\StringFileInfo\{language:04x}{page:04x}\{name}")).ok_or(missing)?;
            let text = std::slice::from_raw_parts(at.cast::<u16>(), length);
            Ok::<_, String>(String::from_utf16_lossy(text).trim_end_matches('\0').to_owned())
        };
        Ok((text("OriginalFilename")?, text("ProductVersion")?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_hashed_as_everywhere_else() {
        let path = std::env::temp_dir().join(format!("explorust-hash-{}", std::process::id()));
        std::fs::write(&path, "abc").unwrap();
        let hashed = hash(&File::open(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(hashed.unwrap()[..4], [0xba, 0x78, 0x16, 0xbf]);
    }

    #[test]
    fn an_unsigned_program_is_refused() {
        let path = std::env::current_exe().unwrap();
        let file = File::open(&path).unwrap();
        let hash = hash(&file).unwrap();
        assert!(setup(&File::open(&path).unwrap(), &path, &hash, "1.0.0", b"").unwrap_err().starts_with("Invalid explorust signature"));
    }

    /// `tools/test-update.ps1` runs it on a packaged installer, whose certificate it trusts.
    #[test]
    #[ignore = "needs a signed installer"]
    fn a_signed_installer_passes_and_every_other_is_refused() {
        let var = |name| std::env::var(name).unwrap();
        let (path, version) = (std::path::PathBuf::from(var("EXR_SETUP")), var("EXR_VERSION"));
        let certificate = std::fs::read(var("EXR_CERTIFICATE")).unwrap();
        let sha256 = hash(&File::open(&path).unwrap()).unwrap();
        let check = |sha256: &[u8; 32], version: &str, certificate: &[u8]| {
            setup(&File::open(&path).unwrap(), &path, sha256, version, certificate)
        };
        check(&sha256, &version, &certificate).unwrap();
        assert!(check(&[0; 32], &version, &certificate).unwrap_err().contains("does not match"));
        assert!(check(&sha256, "0.0.0", &certificate).unwrap_err().starts_with("Wrong installer"));
        assert!(check(&sha256, &version, b"other").unwrap_err().contains("not signed by explorust"));
    }
}
