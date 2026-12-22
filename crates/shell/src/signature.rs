//! Whether a file of this Windows carries Microsoft's own signature. Most system files carry none
//! inside: a signed catalog lists their hash. Nothing here uses the network.

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::Catalog::{
    CATALOG_INFO, CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminEnumCatalogFromHash,
    CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext,
};
use windows::Win32::Security::Cryptography::{
    CERT_CHAIN_POLICY_MICROSOFT_ROOT, CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_STATUS, CERT_NAME_SIMPLE_DISPLAY_TYPE,
    CertGetNameStringW, CertVerifyCertificateChainPolicy,
};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
    WTD_CHOICE_CATALOG, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::core::{HSTRING, PCWSTR, w};

/// The signer of Windows' own components.
const WINDOWS_SIGNER: &str = "Microsoft Windows";

/// Fails unless `file` (open on `path`, so nothing can replace it before its use) is signed as a
/// component of Windows, by a certificate that ends at Microsoft's root.
pub fn windows_component(file: &File, path: &Path) -> Result<(), String> {
    let name = HSTRING::from(path.as_os_str());
    let handle = HANDLE(file.as_raw_handle());
    match Catalog::listing(handle)? {
        Some(catalog) => {
            let mut info = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(catalog.file.as_ptr()),
                pcwszMemberTag: PCWSTR(catalog.tag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(name.as_ptr()),
                hMemberFile: handle,
                pbCalculatedFileHash: catalog.hash.as_ptr().cast_mut(),
                cbCalculatedFileHash: catalog.hash.len() as u32,
                hCatAdmin: catalog.admin.0,
                ..Default::default()
            };
            let mut data = WINTRUST_DATA { dwUnionChoice: WTD_CHOICE_CATALOG, ..Default::default() };
            data.Anonymous.pCatalog = &mut info;
            verify(data)
        }
        None => {
            let mut info = WINTRUST_FILE_INFO {
                cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
                pcwszFilePath: PCWSTR(name.as_ptr()),
                hFile: handle,
                ..Default::default()
            };
            let mut data = WINTRUST_DATA { dwUnionChoice: WTD_CHOICE_FILE, ..Default::default() };
            data.Anonymous.pFile = &mut info;
            verify(data)
        }
    }
}

struct Admin(isize);

impl Drop for Admin {
    fn drop(&mut self) {
        // SAFETY: releases the context this struct acquired.
        let _ = unsafe { CryptCATAdminReleaseContext(self.0, 0) };
    }
}

struct Catalog {
    admin: Admin,
    file: [u16; 260],
    /// The file's hash in hexadecimal: its name inside the catalog.
    tag: Vec<u16>,
    hash: Vec<u8>,
}

impl Catalog {
    /// The installed catalog that lists this file, if one does.
    fn listing(file: HANDLE) -> Result<Option<Self>, String> {
        let mut context = 0isize;
        // SAFETY: every buffer below outlives its call and has the size passed with it; the
        // contexts are released by `Admin` and right after the path is copied.
        unsafe {
            CryptCATAdminAcquireContext2(&mut context, None, w!("SHA256"), None, None).map_err(|e| format!("catalog context: {e}"))?;
            let admin = Admin(context);
            let mut length = 0u32;
            let _ = CryptCATAdminCalcHashFromFileHandle2(admin.0, file, &mut length, None, None);
            let mut hash = vec![0u8; length as usize];
            CryptCATAdminCalcHashFromFileHandle2(admin.0, file, &mut length, Some(hash.as_mut_ptr()), None)
                .map_err(|e| format!("file hash: {e}"))?;
            hash.truncate(length as usize);
            let entry = CryptCATAdminEnumCatalogFromHash(admin.0, &hash, None, None);
            if entry == 0 {
                return Ok(None);
            }
            let mut info = CATALOG_INFO { cbStruct: size_of::<CATALOG_INFO>() as u32, ..Default::default() };
            let read = CryptCATCatalogInfoFromContext(entry, &mut info, 0);
            let _ = CryptCATAdminReleaseCatalogContext(admin.0, entry, 0);
            read.map_err(|e| format!("catalog path: {e}"))?;
            let tag = hash.iter().map(|byte| format!("{byte:02X}")).collect::<String>().encode_utf16().chain([0]).collect();
            Ok(Some(Self { admin, file: info.wszCatalogFile, tag, hash }))
        }
    }
}

/// `data` holds what to check; the policy is filled in here.
fn verify(mut data: WINTRUST_DATA) -> Result<(), String> {
    data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` points at structures its caller keeps alive; the state it opens is read
    // before the second call closes it.
    unsafe {
        let status = WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        let signer = if status == 0 { signer_of(data.hWVTStateData) } else { Err(format!("signature refused, status {status:#x}")) };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        match signer? {
            name if name == WINDOWS_SIGNER => Ok(()),
            name => Err(format!("signed by {name:?}, not by {WINDOWS_SIGNER:?}")),
        }
    }
}

/// The signer's name, once its chain is known to end at a Microsoft root.
///
/// # Safety
/// `state` is the open state of a verification that succeeded.
unsafe fn signer_of(state: HANDLE) -> Result<String, String> {
    // SAFETY: every pointer belongs to the open state and is checked before use.
    unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return Err("no signature data".into());
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() || (*signer).pChainContext.is_null() {
            return Err("no signer".into());
        }
        let policy = CERT_CHAIN_POLICY_PARA { cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32, ..Default::default() };
        let mut result = CERT_CHAIN_POLICY_STATUS { cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32, ..Default::default() };
        if !CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_MICROSOFT_ROOT, (*signer).pChainContext, &policy, &mut result).as_bool()
            || result.dwError != 0
        {
            return Err(format!("the certificate does not end at a Microsoft root ({:#x})", result.dwError));
        }
        let mut name = [0u16; 256];
        let length = CertGetNameStringW((*(*signer).pasCertChain).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
        Ok(String::from_utf16_lossy(&name[..(length as usize).saturating_sub(1)]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(path: &Path) -> Result<(), String> {
        windows_component(&File::open(path).unwrap(), path)
    }

    fn system32(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join(name)
    }

    #[test]
    fn a_windows_component_is_accepted_and_the_same_file_changed_is_not() {
        let original = system32("cmd.exe");
        check(&original).unwrap();
        let mut bytes = std::fs::read(&original).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        let copy = std::env::temp_dir().join(format!("explorust-signature-{}.exe", std::process::id()));
        std::fs::write(&copy, bytes).unwrap();
        let changed = check(&copy);
        std::fs::remove_file(&copy).unwrap();
        assert!(changed.is_err());
    }

    #[test]
    fn a_program_that_is_not_windows_own_is_refused() {
        assert!(check(&std::env::current_exe().unwrap()).is_err());
    }
}
