//! Owner-only key files on Windows. Both inspection and creation use kernel handles.
#![allow(unsafe_code)]

use crate::read::Read;
use std::{
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{addr_of, addr_of_mut, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile, NtOpenFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_SHARING_VIOLATION, ERROR_SUCCESS, GENERIC_ALL, GENERIC_WRITE, HLOCAL,
            INVALID_HANDLE_VALUE, LocalFree, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError,
            UNICODE_STRING,
        },
        Security::{
            ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAce,
            AddAccessAllowedAceEx,
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid,
            GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor, IsWellKnownSid,
            OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED,
            SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
            SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner,
            TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
            WinCreatorOwnerRightsSid, WinLocalSystemSid,
        },
        Storage::FileSystem::{
            CREATE_NEW, CreateFileW, DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ALL_ACCESS,
            FILE_APPEND_DATA, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
            FILE_GENERIC_WRITE, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
            FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
            FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FILE_WRITE_EA, FileDispositionInfo, FileIdInfo,
            FileRenameInfo, GetFileInformationByHandleEx, OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE,
            SetFileInformationByHandle, WRITE_DAC, WRITE_OWNER,
        },
        System::{
            IO::IO_STATUS_BLOCK,
            SystemServices::{
                ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

const DIR_ACCESS: u32 = FILE_LIST_DIRECTORY
    | FILE_ADD_FILE
    | FILE_ADD_SUBDIRECTORY
    | FILE_TRAVERSE
    | FILE_READ_ATTRIBUTES
    | SYNCHRONIZE;

const DIRECTORY_CHANGE_ACCESS: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_WRITE_EA
    | FILE_WRITE_ATTRIBUTES
    | FILE_DELETE_CHILD
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | GENERIC_WRITE
    | GENERIC_ALL;

struct SecurityDescriptor(HLOCAL);

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn with_user_sid<T>(use_sid: impl FnOnce(PSID) -> T) -> io::Result<T> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    const SIZE: usize = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    let mut buffer = [0usize; SIZE.div_ceil(size_of::<usize>())];
    let mut written = 0;
    unsafe {
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut written,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        Ok(use_sid(user.User.Sid))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grantees {
    OwnerOnly,
    OwnerSystemAndAdministrators,
}

pub(crate) fn admit_owner_only(file: &File) -> Result<(), Read> {
    admit_grantees(file, Grantees::OwnerOnly)
}

unsafe fn admit_directory_descriptor(user: PSID, owner: PSID, acl: *const ACL) -> Result<(), Read> {
    unsafe {
        if user.is_null() || owner.is_null() || acl.is_null() {
            return Err(Read::BadMode);
        }
        let owner_admitted = EqualSid(user, owner) != 0
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
            || IsWellKnownSid(owner, WinLocalSystemSid) != 0;
        if !owner_admitted {
            return Err(Read::Foreign);
        }
        for index in 0..u32::from((*acl).AceCount) {
            let mut entry = null_mut();
            if GetAce(acl, index, &mut entry) == 0 || entry.is_null() {
                return Err(Read::BadMode);
            }
            match u32::from((*entry.cast::<ACE_HEADER>()).AceType) {
                ACCESS_DENIED_ACE_TYPE => {}
                ACCESS_ALLOWED_ACE_TYPE => {
                    let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
                    if (*ace).Mask & DIRECTORY_CHANGE_ACCESS == 0 {
                        continue;
                    }
                    let grantee: PSID = addr_of!((*ace).SidStart).cast_mut().cast();
                    let allowed = EqualSid(grantee, user) != 0
                        || IsWellKnownSid(grantee, WinLocalSystemSid) != 0
                        || IsWellKnownSid(grantee, WinBuiltinAdministratorsSid) != 0
                        || IsWellKnownSid(grantee, WinCreatorOwnerRightsSid) != 0;
                    if !allowed {
                        return Err(Read::BadMode);
                    }
                }
                _ => return Err(Read::BadMode),
            }
        }
        Ok(())
    }
}

pub(crate) fn admit_private_directory(file: &File) -> Result<(), Read> {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    unsafe {
        let status = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return Err(Read::Unreadable(
                io::Error::from_raw_os_error(status as i32).kind(),
            ));
        }
        let _descriptor = SecurityDescriptor(descriptor);
        if owner.is_null() || acl.is_null() {
            return Err(Read::BadMode);
        }
        with_user_sid(|user| admit_directory_descriptor(user, owner, acl))
            .map_err(|err| Read::Unreadable(err.kind()))?
    }
}

unsafe fn admit_descriptor(
    user: PSID,
    owner: PSID,
    acl: *const ACL,
    grantees: Grantees,
) -> Result<(), Read> {
    unsafe {
        if user.is_null() || owner.is_null() || acl.is_null() {
            return Err(Read::BadMode);
        }
        let owner_admitted = EqualSid(user, owner) != 0
            || (grantees == Grantees::OwnerSystemAndAdministrators
                && (IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
                    || IsWellKnownSid(owner, WinLocalSystemSid) != 0));
        if !owner_admitted {
            return Err(Read::Foreign);
        }
        for index in 0..u32::from((*acl).AceCount) {
            let mut entry = null_mut();
            if GetAce(acl, index, &mut entry) == 0 || entry.is_null() {
                return Err(Read::BadMode);
            }
            match u32::from((*entry.cast::<ACE_HEADER>()).AceType) {
                ACCESS_DENIED_ACE_TYPE => {}
                ACCESS_ALLOWED_ACE_TYPE => {
                    let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
                    let grantee: PSID = addr_of!((*ace).SidStart).cast_mut().cast();
                    let admitted = EqualSid(grantee, user) != 0
                        || (grantees == Grantees::OwnerSystemAndAdministrators
                            && (IsWellKnownSid(grantee, WinLocalSystemSid) != 0
                                || IsWellKnownSid(grantee, WinBuiltinAdministratorsSid) != 0));
                    if !admitted {
                        return Err(Read::BadMode);
                    }
                }
                _ => return Err(Read::BadMode),
            }
        }
        Ok(())
    }
}

pub(crate) fn admit_grantees(file: &File, grantees: Grantees) -> Result<(), Read> {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    unsafe {
        let status = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return Err(Read::Unreadable(
                io::Error::from_raw_os_error(status as i32).kind(),
            ));
        }
        let _descriptor = SecurityDescriptor(descriptor);
        if owner.is_null() || acl.is_null() {
            return Err(Read::BadMode);
        }
        with_user_sid(|user| admit_descriptor(user, owner, acl, grantees))
            .map_err(|err| Read::Unreadable(err.kind()))?
    }
}

fn with_owner_only_sd<T>(
    inherit: bool,
    use_sd: impl FnOnce(*const SECURITY_DESCRIPTOR) -> io::Result<T>,
) -> io::Result<T> {
    with_user_sid(|user| {
        const ACL_CAP: usize =
            size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize;
        let mut acl_bytes = [0u32; ACL_CAP.div_ceil(size_of::<u32>())];
        let acl = acl_bytes.as_mut_ptr().cast::<ACL>();
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let sd = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
        unsafe {
            let acl_size = (size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>())
                as u32
                + GetLengthSid(user);
            if InitializeAcl(acl, acl_size, ACL_REVISION) == 0 {
                return Err(io::Error::last_os_error());
            }
            let added = if inherit {
                AddAccessAllowedAceEx(
                    acl,
                    ACL_REVISION,
                    OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                    FILE_ALL_ACCESS,
                    user,
                )
            } else {
                AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, user)
            };
            if added == 0
                || InitializeSecurityDescriptor(sd, SECURITY_DESCRIPTOR_REVISION) == 0
                || SetSecurityDescriptorOwner(sd, user, 0) == 0
                || SetSecurityDescriptorDacl(sd, 1, acl, 0) == 0
                || SetSecurityDescriptorControl(sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
            {
                return Err(io::Error::last_os_error());
            }
            use_sd(&descriptor)
        }
    })?
}

fn encode_component(name: &std::ffi::OsStr) -> io::Result<Vec<u16>> {
    let wide: Vec<u16> = name.encode_wide().collect();
    if wide.is_empty()
        || wide == [u16::from(b'.')]
        || wide == [u16::from(b'.'), u16::from(b'.')]
        || [0, b'/', b':', b'\\']
            .into_iter()
            .any(|ch| wide.contains(&u16::from(ch)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(wide)
}

fn nt_open_at(dir: &File, name: &std::ffi::OsStr, access: u32, options: u32) -> io::Result<File> {
    let mut wide = encode_component(name)?;
    let length =
        u16::try_from(wide.len().saturating_mul(2)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut object_name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: wide.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &mut object_name,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let mut handle = null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            access,
            &attributes,
            &mut status_block,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            options,
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn nt_create_owner_only_at(
    dir: &File,
    name: &std::ffi::OsStr,
    access: u32,
    file_attributes: u32,
    share: u32,
    options: u32,
    inherit: bool,
) -> io::Result<File> {
    let mut wide = encode_component(name)?;
    let length =
        u16::try_from(wide.len().saturating_mul(2)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut object_name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: wide.as_mut_ptr(),
    };
    with_owner_only_sd(inherit, |sd| {
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: dir.as_raw_handle(),
            ObjectName: &mut object_name,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: sd,
            SecurityQualityOfService: null_mut(),
        };
        let mut handle = null_mut();
        let mut status_block = IO_STATUS_BLOCK::default();
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                access,
                &attributes,
                &mut status_block,
                std::ptr::null(),
                file_attributes,
                share,
                FILE_CREATE,
                options,
                std::ptr::null(),
                0,
            )
        };
        if status < 0 {
            return Err(io::Error::from_raw_os_error(
                unsafe { RtlNtStatusToDosError(status) } as i32,
            ));
        }
        Ok(unsafe { File::from_raw_handle(handle) })
    })
}

/// This path spelled with every 8.3 short name of it written out, when the volume holds one.
pub fn long_spelling(path: &Path) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut buffer = vec![0u16; 512];
    loop {
        let written =
            unsafe { GetLongPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
                as usize;
        if written == 0 {
            return None;
        }
        if written < buffer.len() {
            return Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..written],
            )));
        }
        buffer.resize(written + 1, 0);
    }
}

fn open_dir_access(path: &Path, access: u32) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let file = fs::OpenOptions::new()
        .access_mode(access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !meta.is_dir() {
        return Err(io::Error::other("provider file write refused"));
    }
    Ok(file)
}

pub(crate) fn open_dir(path: &Path) -> io::Result<File> {
    open_dir_access(path, DIR_ACCESS)
}

fn open_dir_acl(path: &Path) -> io::Result<File> {
    open_dir_access(path, DIR_ACCESS | READ_CONTROL)
}

/// Check that a writer directory cannot be changed by other users.
pub fn admit_private_directory_path(path: &Path) -> io::Result<()> {
    let file = open_dir_access(path, FILE_READ_ATTRIBUTES | READ_CONTROL)?;
    admit_private_directory(&file)
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, format!("{error:?}")))
}

pub(crate) fn open_dir_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    let file = nt_open_at(
        dir,
        name,
        DIR_ACCESS,
        FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !meta.is_dir() {
        return Err(io::Error::other("provider file write refused"));
    }
    Ok(file)
}

pub(crate) fn open_file_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    let file = nt_open_at(
        dir,
        name,
        FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !meta.is_file() {
        return Err(io::Error::other("provider file write refused"));
    }
    Ok(file)
}

pub(crate) fn open_read_file_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    let file = nt_open_at(
        dir,
        name,
        FILE_GENERIC_READ | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !meta.is_file() {
        return Err(io::Error::other("provider file write refused"));
    }
    Ok(file)
}

pub(crate) fn create_owner_only_dir_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    nt_create_owner_only_at(
        dir,
        name,
        DIR_ACCESS,
        FILE_ATTRIBUTE_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        true,
    )
}

pub(crate) fn create_owner_only_file_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    nt_create_owner_only_at(
        dir,
        name,
        FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
        FILE_ATTRIBUTE_NORMAL,
        0,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        false,
    )
}

fn encode_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    wide.push(0);
    Ok(wide)
}

/// An exclusive live handle claim on one directory, able to rename that directory by handle.
pub struct DirectoryClaim(File);

impl DirectoryClaim {
    fn acquire_handle(directory: &Path, exclusive: bool) -> io::Result<File> {
        let wide = encode_path(directory)?;
        let access = if exclusive {
            DELETE | FILE_READ_ATTRIBUTES
        } else {
            FILE_READ_ATTRIBUTES
        };
        let share =
            FILE_SHARE_READ | FILE_SHARE_WRITE | if exclusive { 0 } else { FILE_SHARE_DELETE };
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                access,
                share,
                null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    /// Claim `directory` exclusively, denying delete access to later opens while this handle lives.
    pub fn acquire(directory: &Path) -> io::Result<Self> {
        Self::acquire_handle(directory, true).map(Self)
    }

    fn identity(file: &File) -> io::Result<(u64, [u8; 16])> {
        let mut identity = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                addr_of_mut!(identity).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if identity.FileId.Identifier.iter().all(|byte| *byte == 0) {
            return Err(io::Error::other("Writer directory has no file identity"));
        }
        Ok((identity.VolumeSerialNumber, identity.FileId.Identifier))
    }

    /// Verify that this handle still names `directory` and remains its only delete-capable claim.
    pub fn check(&self, directory: &Path) -> io::Result<()> {
        let private = open_dir_acl(directory)?;
        if let Err(error) = admit_private_directory(&private) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{error:?}"),
            ));
        }
        drop(private);
        let observed = Self::acquire_handle(directory, false)?;
        if Self::identity(&self.0)? != Self::identity(&observed)? {
            return Err(io::Error::other("Writer directory changed"));
        }
        drop(observed);
        match Self::acquire_handle(directory, true) {
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Err(io::Error::other("Directory claim is not exclusive")),
        }
    }

    /// Rename the claimed directory from `source` to `destination` without replacing `destination`.
    pub fn rename(&self, source: &Path, destination: &Path) -> io::Result<()> {
        self.check(source)?;
        rename_handle(&self.0, destination)?;
        self.check(destination)
    }
}

fn rename_handle(handle: &File, destination: &Path) -> io::Result<()> {
    let wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let byte_len = wide.len().saturating_mul(2);
    let allocation = size_of::<FILE_RENAME_INFO>().saturating_add(byte_len);
    let units = allocation.div_ceil(size_of::<usize>());
    let mut raw = vec![0usize; units];
    let mut info = FILE_RENAME_INFO::default();
    info.Anonymous.Flags = 0;
    info.RootDirectory = null_mut();
    info.FileNameLength = u32::try_from(byte_len).map_err(|_| io::ErrorKind::InvalidInput)?;
    let base = raw.as_mut_ptr().cast::<u8>();
    unsafe {
        std::ptr::write(base.cast::<FILE_RENAME_INFO>(), info);
        let name = base.add(std::mem::offset_of!(FILE_RENAME_INFO, FileName));
        for (index, unit) in wide.iter().enumerate() {
            let bytes = unit.to_le_bytes();
            *name.add(index * 2) = bytes[0];
            *name.add(index * 2 + 1) = bytes[1];
        }
        if SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileRenameInfo,
            base.cast(),
            u32::try_from(allocation).map_err(|_| io::ErrorKind::InvalidInput)?,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(crate) fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let wide = encode_path(source)?;
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let handle = unsafe { File::from_raw_handle(handle) };
    rename_handle(&handle, destination)
}

pub(crate) fn mark_delete_on_close(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            addr_of!(info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Create a new Windows file with a protected DACL granting access only to the current user.
/// The ACL is installed at creation, before anyone can open the file through inherited grants.
pub fn create_owner_only(path: &Path) -> io::Result<File> {
    let invalid_path = || io::Error::from(io::ErrorKind::InvalidInput);
    let parent = fs::canonicalize(path.parent().ok_or_else(invalid_path)?)?;
    let mut name: Vec<_> = parent
        .join(path.file_name().ok_or_else(invalid_path)?)
        .as_os_str()
        .encode_wide()
        .collect();
    if name.contains(&0) {
        return Err(invalid_path());
    }
    name.push(0);

    with_owner_only_sd(false, |sd| unsafe {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.cast_mut().cast(),
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{claude_profile_settings, credential};
    use std::io::Write as _;
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER,
        Security::{SID_AND_ATTRIBUTES, TOKEN_GROUPS, TokenGroups},
        System::SystemServices::{SE_GROUP_ENABLED, SE_GROUP_OWNER, SE_GROUP_USE_FOR_DENY_ONLY},
    };

    const TEST_TOKEN: &str = "sk-ant-oat01-TESTONLY-canary-w1-token-aaaaaaaaaa";
    const GROUP_ENABLED: u32 = SE_GROUP_ENABLED.cast_unsigned();
    const GROUP_OWNER: u32 = SE_GROUP_OWNER.cast_unsigned();
    const GROUP_DENY_ONLY: u32 = SE_GROUP_USE_FOR_DENY_ONLY.cast_unsigned();

    fn groups_allow_administrators_owner(groups: &[SID_AND_ATTRIBUTES]) -> bool {
        let required = GROUP_ENABLED | GROUP_OWNER;
        groups.iter().any(|group| {
            !group.Sid.is_null()
                && (group.Attributes & required) == required
                && (group.Attributes & GROUP_DENY_ONLY) == 0
                && unsafe { IsWellKnownSid(group.Sid, WinBuiltinAdministratorsSid) != 0 }
        })
    }

    fn can_assign_administrators_owner() -> io::Result<bool> {
        let mut token = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenGroups,
                null_mut(),
                0,
                &mut needed,
            )
        } == 0
        {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                return Err(err);
            }
        }
        if needed == 0 {
            return Ok(false);
        }
        let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        let byte_len =
            u32::try_from(buffer.len().saturating_mul(size_of::<usize>())).unwrap_or(u32::MAX);
        unsafe {
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenGroups,
                buffer.as_mut_ptr().cast(),
                byte_len,
                &mut needed,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let groups = buffer.as_ptr().cast::<TOKEN_GROUPS>();
            let count = (*groups).GroupCount as usize;
            let entries = std::slice::from_raw_parts(
                addr_of!((*groups).Groups).cast::<SID_AND_ATTRIBUTES>(),
                count,
            );
            Ok(groups_allow_administrators_owner(entries))
        }
    }

    fn run_icacls(path: &Path, args: &[&str]) -> io::Result<()> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "icacls {:?} failed: stdout={} stderr={}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        Ok(())
    }

    fn write_admin_owned_settings(path: &Path, bytes: &[u8]) -> io::Result<()> {
        {
            let mut file = create_owner_only(path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        run_icacls(path, &["/grant", "*S-1-5-18:F", "*S-1-5-32-544:F"])?;
        run_icacls(path, &["/setowner", "*S-1-5-32-544"])?;
        Ok(())
    }

    fn run_admin_owned_settings_round_trip(can_assign: bool) -> io::Result<bool> {
        if !can_assign {
            eprintln!(
                "skipping Administrators-owned settings round trip: current Windows token lacks an enabled BUILTIN\\Administrators owner group"
            );
            return Ok(false);
        }
        let dir = tempfile::tempdir()?;
        let home = crate::path::node::absolute(dir.path()).expect("absolute tempdir");
        let profile_everyone = home.join(".claude-t3").join("work-everyone");
        let profile_users = home.join(".claude-t3").join("work-users");
        fs::create_dir_all(&profile_everyone)?;
        fs::create_dir_all(&profile_users)?;

        let body = serde_json::to_vec(&serde_json::json!({
            "env": { claude_profile_settings::TOKEN_KEY: TEST_TOKEN }
        }))
        .expect("serialize settings");
        let expected = claude_profile_settings::Inspect::Token(credential::fingerprint(TEST_TOKEN));

        let settings_everyone = profile_everyone.join(claude_profile_settings::FILE_NAME);
        write_admin_owned_settings(&settings_everyone, &body)?;
        {
            let file = File::open(&settings_everyone)?;
            assert!(admit_grantees(&file, Grantees::OwnerSystemAndAdministrators).is_ok());
            assert!(matches!(admit_owner_only(&file), Err(Read::Foreign)));
        }
        assert_eq!(
            claude_profile_settings::inspect(&home, &profile_everyone),
            expected
        );
        assert!(claude_profile_settings::read_owner_only_file(&home, &settings_everyone).is_err());

        run_icacls(&settings_everyone, &["/grant", "*S-1-1-0:R"])?;
        {
            let file = File::open(&settings_everyone)?;
            assert!(matches!(
                admit_grantees(&file, Grantees::OwnerSystemAndAdministrators),
                Err(Read::BadMode)
            ));
        }
        assert_eq!(
            claude_profile_settings::inspect(&home, &profile_everyone),
            claude_profile_settings::Inspect::Unreadable
        );

        let settings_users = profile_users.join(claude_profile_settings::FILE_NAME);
        write_admin_owned_settings(&settings_users, &body)?;
        {
            let file = File::open(&settings_users)?;
            assert!(admit_grantees(&file, Grantees::OwnerSystemAndAdministrators).is_ok());
        }
        assert_eq!(
            claude_profile_settings::inspect(&home, &profile_users),
            expected
        );
        run_icacls(&settings_users, &["/grant", "*S-1-5-32-545:R"])?;
        {
            let file = File::open(&settings_users)?;
            assert!(matches!(
                admit_grantees(&file, Grantees::OwnerSystemAndAdministrators),
                Err(Read::BadMode)
            ));
        }
        assert_eq!(
            claude_profile_settings::inspect(&home, &profile_users),
            claude_profile_settings::Inspect::Unreadable
        );
        eprintln!(
            "ran Administrators-owned settings round trip with enabled BUILTIN\\Administrators owner group"
        );
        Ok(true)
    }

    #[test]
    fn writer_directory_acl_cases_match_shared_table() {
        let table: serde_json::Value = serde_json::from_str(include_str!(
            "../../../scripts/agent-usage/writer-directory-acl-cases.json"
        ))
        .expect("shared writer directory ACL table");
        let holders = &table["holders"];
        let mut failures = Vec::new();
        with_user_sid(|user| {
            for (group, expected_ok) in [("valid", true), ("refused", false)] {
                for case in table[group].as_array().expect("case list") {
                    let result = evaluate_directory_case(case, holders, user);
                    if result.is_ok() != expected_ok {
                        failures.push(format!(
                            "{} {}: {:?}",
                            group,
                            case["name"].as_str().unwrap_or("?"),
                            result
                        ));
                    }
                }
            }
        })
        .expect("current user SID");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    fn directory_token_sid(
        token: &str,
        holders: &serde_json::Value,
        user: PSID,
    ) -> (PSID, Option<HLOCAL>) {
        use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
        if token == "self" {
            return (user, None);
        }
        let text = holders[token].as_str().expect("known holder token");
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sid: PSID = null_mut();
        let ok = unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) };
        assert_ne!(ok, 0, "ConvertStringSidToSidW {text}");
        (sid, Some(sid as HLOCAL))
    }

    fn evaluate_directory_case(
        case: &serde_json::Value,
        holders: &serde_json::Value,
        user: PSID,
    ) -> Result<(), Read> {
        let owner_token = case["owner"].as_str().expect("owner");
        let (owner, owner_owned) = directory_token_sid(owner_token, holders, user);
        let mut freed = Vec::new();
        if let Some(ptr) = owner_owned {
            freed.push(ptr);
        }
        let result = if !case["dacl"].as_bool().expect("dacl flag") {
            unsafe { admit_directory_descriptor(user, owner, std::ptr::null()) }
        } else {
            let entries = case["entries"].as_array().expect("entries");
            let size = size_of::<ACL>()
                + entries.len()
                    * (size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize);
            let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
            let acl = buffer.as_mut_ptr().cast::<ACL>();
            assert_ne!(
                unsafe { InitializeAcl(acl, size as u32, ACL_REVISION) },
                0,
                "InitializeAcl"
            );
            for (index, entry) in entries.iter().enumerate() {
                let grantee_token = entry["grantee"].as_str().expect("grantee");
                let (grantee, grantee_owned) = directory_token_sid(grantee_token, holders, user);
                if let Some(ptr) = grantee_owned {
                    freed.push(ptr);
                }
                let flags = entry["flags"].as_u64().expect("flags") as u32;
                let mask = entry["mask"].as_u64().expect("mask") as u32;
                let kind = entry["type"].as_str().expect("type");
                assert!(kind == "allow" || kind == "unknown", "entry kind {kind}");
                let added =
                    unsafe { AddAccessAllowedAceEx(acl, ACL_REVISION, flags, mask, grantee) };
                assert_ne!(added, 0, "AddAccessAllowedAceEx");
                if index == 0 && kind == "unknown" {
                    let first = unsafe { (acl as *mut u8).add(size_of::<ACL>()) };
                    unsafe { *first = 9 };
                }
            }
            unsafe { admit_directory_descriptor(user, owner, acl) }
        };
        for ptr in freed {
            unsafe { LocalFree(ptr) };
        }
        result
    }

    #[test]
    fn canary_w1_administrators_owned_profile_settings_admits_strict_dacl_and_refuses_loose_or_owner_only()
    -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let home = crate::path::node::absolute(dir.path()).expect("absolute tempdir");
        let body = serde_json::to_vec(&serde_json::json!({
            "env": { claude_profile_settings::TOKEN_KEY: TEST_TOKEN }
        }))
        .expect("serialize settings");
        let owner_only_path = home.join("owner-only.json");
        {
            let mut file = create_owner_only(&owner_only_path)?;
            file.write_all(&body)?;
            file.sync_all()?;
        }
        {
            let file = File::open(&owner_only_path)?;
            assert!(admit_owner_only(&file).is_ok());
        }
        run_icacls(&owner_only_path, &["/grant", "*S-1-5-32-544:R"])?;
        {
            let file = File::open(&owner_only_path)?;
            assert!(matches!(admit_owner_only(&file), Err(Read::BadMode)));
        }
        let _ = run_admin_owned_settings_round_trip(can_assign_administrators_owner()?)?;
        Ok(())
    }

    #[test]
    fn r73_l3_admin_owned_round_trip_gates_on_administrators_owner_privilege() -> io::Result<()> {
        let mut admin = well_known_sid(WinBuiltinAdministratorsSid);
        let mut users = well_known_sid(windows_sys::Win32::Security::WinBuiltinUsersSid);
        let admin_sid: PSID = admin.as_mut_ptr().cast();
        let users_sid: PSID = users.as_mut_ptr().cast();

        assert!(!groups_allow_administrators_owner(&[]));
        assert!(!groups_allow_administrators_owner(&[SID_AND_ATTRIBUTES {
            Sid: users_sid,
            Attributes: GROUP_ENABLED | GROUP_OWNER,
        }]));
        assert!(!groups_allow_administrators_owner(&[SID_AND_ATTRIBUTES {
            Sid: admin_sid,
            Attributes: GROUP_DENY_ONLY,
        }]));
        assert!(!groups_allow_administrators_owner(&[SID_AND_ATTRIBUTES {
            Sid: admin_sid,
            Attributes: GROUP_ENABLED,
        }]));
        assert!(!groups_allow_administrators_owner(&[SID_AND_ATTRIBUTES {
            Sid: admin_sid,
            Attributes: GROUP_OWNER,
        }]));
        assert!(!groups_allow_administrators_owner(&[SID_AND_ATTRIBUTES {
            Sid: admin_sid,
            Attributes: GROUP_ENABLED | GROUP_OWNER | GROUP_DENY_ONLY,
        }]));
        assert!(groups_allow_administrators_owner(&[
            SID_AND_ATTRIBUTES {
                Sid: users_sid,
                Attributes: GROUP_ENABLED,
            },
            SID_AND_ATTRIBUTES {
                Sid: admin_sid,
                Attributes: GROUP_ENABLED | GROUP_OWNER,
            },
        ]));
        assert!(!run_admin_owned_settings_round_trip(false)?);
        Ok(())
    }

    fn well_known_sid(kind: windows_sys::Win32::Security::WELL_KNOWN_SID_TYPE) -> Vec<u32> {
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut buf = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        let ok = unsafe {
            windows_sys::Win32::Security::CreateWellKnownSid(
                kind,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        assert_ne!(ok, 0, "CreateWellKnownSid failed for {kind}");
        buf
    }

    fn with_test_acl<T>(sids: &[PSID], f: impl FnOnce(*const ACL) -> T) -> T {
        let cap = size_of::<ACL>()
            + sids.len() * (size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize);
        let mut buf = vec![0u32; cap.div_ceil(size_of::<u32>())];
        let acl = buf.as_mut_ptr().cast::<ACL>();
        let acl_len = (buf.len() * size_of::<u32>()) as u32;
        unsafe {
            assert_ne!(InitializeAcl(acl, acl_len, ACL_REVISION), 0);
            for &sid in sids {
                assert_ne!(
                    AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, sid),
                    0
                );
            }
        }
        f(acl)
    }

    #[test]
    fn canary_w1_descriptor_admits_system_and_refuses_foreign_owners() -> io::Result<()> {
        let mut admin = well_known_sid(WinBuiltinAdministratorsSid);
        let mut system = well_known_sid(WinLocalSystemSid);
        let mut users = well_known_sid(windows_sys::Win32::Security::WinBuiltinUsersSid);
        let mut everyone = well_known_sid(windows_sys::Win32::Security::WinWorldSid);
        let admin_sid: PSID = admin.as_mut_ptr().cast();
        let system_sid: PSID = system.as_mut_ptr().cast();
        let users_sid: PSID = users.as_mut_ptr().cast();
        let everyone_sid: PSID = everyone.as_mut_ptr().cast();

        with_user_sid(|user| unsafe {
            with_test_acl(&[user, system_sid, admin_sid], |strict_dacl| {
                assert!(
                    admit_descriptor(
                        user,
                        admin_sid,
                        strict_dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    )
                    .is_ok()
                );
                assert!(
                    admit_descriptor(
                        user,
                        system_sid,
                        strict_dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    )
                    .is_ok()
                );
                assert!(
                    admit_descriptor(
                        user,
                        user,
                        strict_dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    )
                    .is_ok()
                );
                assert!(matches!(
                    admit_descriptor(
                        user,
                        users_sid,
                        strict_dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::Foreign)
                ));
                assert!(matches!(
                    admit_descriptor(
                        user,
                        everyone_sid,
                        strict_dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::Foreign)
                ));
                assert!(matches!(
                    admit_descriptor(user, admin_sid, strict_dacl, Grantees::OwnerOnly),
                    Err(Read::Foreign)
                ));
                assert!(matches!(
                    admit_descriptor(user, system_sid, strict_dacl, Grantees::OwnerOnly),
                    Err(Read::Foreign)
                ));
                assert!(matches!(
                    admit_descriptor(user, user, strict_dacl, Grantees::OwnerOnly),
                    Err(Read::BadMode)
                ));
            });

            with_test_acl(&[user, system_sid, admin_sid, everyone_sid], |dacl| {
                assert!(matches!(
                    admit_descriptor(
                        user,
                        admin_sid,
                        dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::BadMode)
                ));
                assert!(matches!(
                    admit_descriptor(
                        user,
                        system_sid,
                        dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::BadMode)
                ));
            });

            with_test_acl(&[user, system_sid, admin_sid, users_sid], |dacl| {
                assert!(matches!(
                    admit_descriptor(
                        user,
                        admin_sid,
                        dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::BadMode)
                ));
                assert!(matches!(
                    admit_descriptor(
                        user,
                        system_sid,
                        dacl,
                        Grantees::OwnerSystemAndAdministrators,
                    ),
                    Err(Read::BadMode)
                ));
            });

            with_test_acl(&[user], |owner_only_dacl| {
                assert!(admit_descriptor(user, user, owner_only_dacl, Grantees::OwnerOnly).is_ok());
                assert!(matches!(
                    admit_descriptor(user, admin_sid, owner_only_dacl, Grantees::OwnerOnly),
                    Err(Read::Foreign)
                ));
                assert!(matches!(
                    admit_descriptor(user, system_sid, owner_only_dacl, Grantees::OwnerOnly),
                    Err(Read::Foreign)
                ));
            });
        })
    }
}
