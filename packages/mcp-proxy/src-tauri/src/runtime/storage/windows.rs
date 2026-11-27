//! Owner/SYSTEM-only ACLs created atomically, without shell commands or Node.
use crate::RuntimeError;
use std::{
    fs::File,
    io,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SE_FILE_OBJECT,
        },
        GetAce, GetTokenInformation, TokenUser, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateDirectoryW, CreateFileW, FileDispositionInfo, GetFileInformationByHandle,
        SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, CREATE_NEW, DELETE,
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn wide(value: &std::ffi::OsStr) -> io::Result<Vec<u16>> {
    let mut text: Vec<_> = value.encode_wide().collect();
    if text.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    text.push(0);
    Ok(text)
}
fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut length = 0;
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    let result = String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe {
        LocalFree(text.cast());
    }
    result.map_err(|_| io::ErrorKind::InvalidData.into())
}
fn current_sid() -> io::Result<String> {
    process_sid(unsafe { GetCurrentProcess() })
}
pub(super) fn process_sid(process: windows_sys::Win32::Foundation::HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0;
    unsafe {
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size);
    }
    if size < size_of::<TOKEN_USER>() as u32 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // u64 storage provides TOKEN_USER's pointer alignment on both Windows architectures.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    sid_text(unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid })
}
pub(super) fn current_process_sid() -> io::Result<String> {
    current_sid()
}
pub(super) fn with_security<T>(
    operation: impl FnOnce(*mut core::ffi::c_void) -> io::Result<T>,
) -> io::Result<T> {
    let descriptor = private_descriptor(false)?;
    let mut attributes = attributes(&descriptor);
    operation(std::ptr::addr_of_mut!(attributes).cast())
}
fn private_descriptor(directory: bool) -> io::Result<Descriptor> {
    let flags = if directory { "OICI" } else { "" };
    let owner = current_sid()?;
    let sddl = format!("O:{owner}D:P(A;{flags};FA;;;{owner})(A;{flags};FA;;;SY)");
    descriptor_from_sddl(&sddl)
}
fn descriptor_from_sddl(sddl: &str) -> io::Result<Descriptor> {
    let sddl = wide(std::ffi::OsStr::new(sddl))?;
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Descriptor(descriptor))
}
fn attributes(descriptor: &Descriptor) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    }
}
pub(super) fn create_directory(path: &Path) -> io::Result<()> {
    let descriptor = private_descriptor(true)?;
    let path = wide(path.as_os_str())?;
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes(&descriptor)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub(super) fn create_file(path: &Path) -> io::Result<File> {
    let descriptor = private_descriptor(false)?;
    create_with_descriptor(path, &descriptor)
}
fn create_with_descriptor(path: &Path, descriptor: &Descriptor) -> io::Result<File> {
    let path = wide(path.as_os_str())?;
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE | DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &attributes(descriptor),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}
#[cfg(test)]
pub(super) fn create_public_fixture(path: &Path) -> io::Result<File> {
    let owner = current_sid()?;
    let descriptor = descriptor_from_sddl(&format!("O:{owner}D:P(A;;FA;;;{owner})(A;;FR;;;WD)"))?;
    create_with_descriptor(path, &descriptor)
}
#[cfg(test)]
pub(super) fn create_legacy_admin_fixture(path: &Path) -> io::Result<File> {
    let owner = current_sid()?;
    let descriptor = descriptor_from_sddl(&format!(
        "O:{owner}D:P(A;;FA;;;{owner})(A;;FA;;;SY)(A;;FA;;;BA)"
    ))?;
    create_with_descriptor(path, &descriptor)
}
pub(super) fn open_file(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}
pub(super) fn open_removable(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}
pub(super) fn remove_owned(file: &File, _path: &Path) -> io::Result<()> {
    let information = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::addr_of!(information).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub(super) fn linked(metadata: &std::fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}
pub(super) fn identity(file: &File) -> io::Result<(u64, u64)> {
    let mut information: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        information.dwVolumeSerialNumber as u64,
        (information.nFileIndexHigh as u64) << 32 | information.nFileIndexLow as u64,
    ))
}
pub(super) fn private(file: &File) -> Result<(), RuntimeError> {
    let mut owner: PSID = null_mut();
    let mut acl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    let _descriptor = Descriptor(descriptor);
    if status != 0 || owner.is_null() || acl.is_null() {
        return Err(RuntimeError::StoragePermission);
    }
    let current = current_sid().map_err(|_| RuntimeError::StoragePermission)?;
    let owner = sid_text(owner).map_err(|_| RuntimeError::StoragePermission)?;
    if owner != current && !privileged_sid(&owner) {
        return Err(RuntimeError::StoragePermission);
    }
    for index in 0..unsafe { (*acl).AceCount } as u32 {
        let mut entry = null_mut();
        if unsafe { GetAce(acl, index, &mut entry) } == 0 || entry.is_null() {
            return Err(RuntimeError::StoragePermission);
        }
        let header = unsafe { &*entry.cast::<ACE_HEADER>() };
        if header.AceType == 1 {
            continue;
        } // A deny ACE cannot grant another principal access.
        if header.AceType != 0 || (header.AceSize as usize) < size_of::<ACCESS_ALLOWED_ACE>() {
            return Err(RuntimeError::StoragePermission);
        }
        let allowed = entry.cast::<ACCESS_ALLOWED_ACE>();
        let sid = unsafe { std::ptr::addr_of!((*allowed).SidStart) }
            .cast_mut()
            .cast();
        let sid = sid_text(sid).map_err(|_| RuntimeError::StoragePermission)?;
        if sid != current && !privileged_sid(&sid) {
            return Err(RuntimeError::StoragePermission);
        }
    }
    Ok(())
}
// Existing Windows app-data files commonly inherit Administrators access. Preserve
// that privileged-OS policy; ordinary-user/group grants remain forbidden. New files
// still receive only the current user and SYSTEM, with an explicit current owner.
fn privileged_sid(sid: &str) -> bool {
    matches!(sid, "S-1-5-18" | "S-1-5-32-544")
}
