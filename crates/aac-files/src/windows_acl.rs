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
    ptr::{addr_of, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAce,
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid, GetTokenInformation,
        InitializeAcl, InitializeSecurityDescriptor, OWNER_SECURITY_INFORMATION, PSID,
        SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
        SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL},
    System::{
        SystemServices::{
            ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

fn with_user_sid<T>(use_sid: impl FnOnce(PSID) -> T) -> io::Result<T> {
    let mut token = null_mut();
    // SAFETY: the process pseudo-handle is valid and token is a writable handle slot.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcessToken gave us ownership of the handle.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    const SIZE: usize = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    let mut buffer = [0usize; SIZE.div_ceil(size_of::<usize>())];
    let mut written = 0;
    // SAFETY: the aligned buffer can hold TOKEN_USER and the maximum SID, and stays live
    // through use_sid because TOKEN_USER points into this buffer.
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

pub(crate) fn admit_owner_only(file: &File) -> Result<(), Read> {
    struct Descriptor(windows_sys::Win32::Foundation::HLOCAL);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: GetSecurityInfo allocates the descriptor with LocalAlloc.
            unsafe { LocalFree(self.0) };
        }
    }

    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: the handle is borrowed, all requested outputs are writable, and the returned
    // owner and ACL point into the descriptor we keep alive until inspection is complete.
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
        let _descriptor = Descriptor(descriptor);
        if owner.is_null() || acl.is_null() {
            return Err(Read::BadMode);
        }
        let mine = with_user_sid(|user| EqualSid(user, owner) != 0)
            .map_err(|err| Read::Unreadable(err.kind()))?;
        if !mine {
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
                    if EqualSid(addr_of!((*ace).SidStart).cast_mut().cast(), owner) == 0 {
                        return Err(Read::BadMode);
                    }
                }
                // A conditional or object-specific grant needs a separate access analysis.
                _ => return Err(Read::BadMode),
            }
        }
        Ok(())
    }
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

    with_user_sid(|user| {
        const ACL_CAP: usize =
            size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize;
        let mut acl_bytes = [0u32; ACL_CAP.div_ceil(size_of::<u32>())];
        let acl = acl_bytes.as_mut_ptr().cast::<ACL>();
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let sd = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
        // SAFETY: all buffers are aligned and live for the call. The user SID is valid and
        // borrowed from with_user_sid. CreateFileW consumes the descriptor synchronously.
        unsafe {
            let acl_size = (size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>())
                as u32
                + GetLengthSid(user);
            if InitializeAcl(acl, acl_size, ACL_REVISION) == 0
                || AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, user) == 0
                || InitializeSecurityDescriptor(sd, SECURITY_DESCRIPTOR_REVISION) == 0
                || SetSecurityDescriptorOwner(sd, user, 0) == 0
                || SetSecurityDescriptorDacl(sd, 1, acl, 0) == 0
                || SetSecurityDescriptorControl(sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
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
        }
    })?
}
