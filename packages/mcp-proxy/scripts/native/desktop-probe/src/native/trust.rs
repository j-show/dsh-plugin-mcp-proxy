use super::system::Handle;
use super::*;
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Security::{Authorization::*, Cryptography::*, *},
        System::Threading::*,
    },
};
struct Local(*mut std::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0)));
        }
    }
}
pub fn protect(path: &str) -> Result<Value> {
    use std::os::windows::fs::MetadataExt;
    if std::fs::symlink_metadata(path)?.file_attributes() & 0x400 != 0 {
        return fail("Linked state directory");
    }
    if !std::fs::metadata(path)?.is_dir() {
        return fail("State directory required");
    }
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
    }
    let token = Handle(token);
    let mut size = 0;
    unsafe {
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut size);
    }
    if size == 0 || size > 65536 {
        return fail("User token unavailable");
    }
    let mut buf = vec![0u64; (size as usize + 7) / 8];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
    }
    let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    let mut sid = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(user.User.Sid, &mut sid)?;
    }
    let _sid = Local(sid.0.cast());
    let sid = unsafe {
        sid.to_string()
            .map_err(|_| Error::from("Invalid user SID"))?
    };
    let sddl = wide(&format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})"));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
    }
    let _sd = Local(sd.0);
    let mut present = windows::core::BOOL(0);
    let mut defaulted = windows::core::BOOL(0);
    let mut acl = std::ptr::null_mut();
    unsafe {
        GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted)?;
    }
    if !present.as_bool() || acl.is_null() {
        return fail("Private state ACL unavailable");
    }
    unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(wide(path).as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(acl),
            None,
        )
        .ok()?;
    }
    Ok(json!({"protectedState":true}))
}
struct Store(HCERTSTORE);
impl Drop for Store {
    fn drop(&mut self) {
        unsafe {
            let _ = CertCloseStore(Some(self.0), 0);
        }
    }
}
struct Cert(*mut CERT_CONTEXT);
impl Drop for Cert {
    fn drop(&mut self) {
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}
fn thumb(cert: *const CERT_CONTEXT) -> Result<Vec<u8>> {
    let mut size = 20;
    let mut hash = vec![0u8; 20];
    unsafe {
        CertGetCertificateContextProperty(
            cert,
            CERT_SHA1_HASH_PROP_ID,
            Some(hash.as_mut_ptr().cast()),
            &mut size,
        )?;
    }
    if size != 20 {
        return fail("Certificate fingerprint unavailable");
    }
    Ok(hash)
}
fn find(store: HCERTSTORE, hash: &[u8]) -> Result<Option<Cert>> {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: hash.len() as u32,
        pbData: hash.as_ptr() as *mut u8,
    };
    let cert = unsafe {
        CertFindCertificateInStore(
            store,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            0,
            CERT_FIND_HASH,
            Some(&blob as *const _ as _),
            None,
        )
    };
    if cert.is_null() {
        if unsafe { GetLastError() }.0 == 0x80092004 {
            Ok(None)
        } else {
            Err(windows::core::Error::from_thread().into())
        }
    } else {
        Ok(Some(Cert(cert)))
    }
}
pub fn certificate(op: &str, value: &str) -> Result<Value> {
    let store = Store(unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            CERT_QUERY_ENCODING_TYPE(0),
            None,
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER) | CERT_STORE_OPEN_EXISTING_FLAG,
            Some(w!("ROOT").as_ptr().cast()),
        )?
    });
    certificate_in(&store, op, value)
}
fn certificate_in(store: &Store, op: &str, value: &str) -> Result<Value> {
    if op == "ca-add" {
        let bytes = std::fs::read(value)?;
        if bytes.len() > 262144 {
            return fail("Certificate file too large");
        }
        let pem = String::from_utf8(bytes).map_err(|_| Error::from("Invalid certificate text"))?;
        let data: Vec<u16> = pem.encode_utf16().collect();
        let mut length = 0;
        unsafe {
            CryptStringToBinaryW(
                &data,
                CRYPT_STRING_BASE64HEADER,
                None,
                &mut length,
                None,
                None,
            )?;
        }
        let mut der = vec![0u8; length as usize];
        unsafe {
            CryptStringToBinaryW(
                &data,
                CRYPT_STRING_BASE64HEADER,
                Some(der.as_mut_ptr()),
                &mut length,
                None,
                None,
            )?;
        }
        let cert = unsafe { CertCreateCertificateContext(X509_ASN_ENCODING, &der) };
        if cert.is_null() {
            return fail("Invalid certificate");
        };
        let cert = Cert(cert);
        let hash = thumb(cert.0)?;
        if find(store.0, &hash)?.is_some() {
            return fail("Certificate already exists; not owned");
        }
        // Native certificate API retains Windows root-store consent; no silent trust flags.
        unsafe {
            CertAddCertificateContextToStore(Some(store.0), cert.0, CERT_STORE_ADD_NEW, None)?;
        }
        if find(store.0, &hash)?.is_none() {
            return fail("Certificate add was not observed");
        }
        Ok(
            json!({"thumbprint":hash.iter().map(|b|format!("{b:02X}")).collect::<String>(),"added":true}),
        )
    } else {
        if value.len() != 40
            || !value
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(&c))
        {
            return fail("Invalid owned certificate identity");
        }
        let hash = (0..40)
            .step_by(2)
            .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        while let Some(cert) = find(store.0, &hash)? {
            let raw = cert.0;
            std::mem::forget(cert);
            unsafe {
                CertDeleteCertificateFromStore(raw)?;
            }
        }
        if find(store.0, &hash)?.is_some() {
            return fail("Certificate removal failed");
        }
        Ok(json!({"removed":true}))
    }
}

/// Exercise the real certificate implementation in a memory store, never Root.
pub fn fixture(file: &str) -> Result<Value> {
    let store = Store(unsafe {
        CertOpenStore(
            CERT_STORE_PROV_MEMORY,
            CERT_QUERY_ENCODING_TYPE(0),
            None,
            CERT_OPEN_STORE_FLAGS(0),
            None,
        )?
    });
    let added = certificate_in(&store, "ca-add", file)?;
    match certificate_in(&store, "ca-add", file) {
        Err(Error::Message(s)) if s == "Certificate already exists; not owned" => {}
        _ => return fail("Existing certificate was not refused"),
    }
    let fingerprint = added["thumbprint"]
        .as_str()
        .ok_or("Certificate fingerprint unavailable")?;
    let removed = certificate_in(&store, "ca-remove", fingerprint)?;
    if removed["removed"] != true {
        return fail("Memory certificate was not removed");
    }
    Ok(
        json!({"thumbprint":fingerprint,"added":true,"duplicateRefused":true,"removed":true,"systemTrustChanged":false}),
    )
}
