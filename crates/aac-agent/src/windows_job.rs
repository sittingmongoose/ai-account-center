//! A Windows process tree whose lifetime is bounded by an owned job handle.
#![allow(unsafe_code)]

use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{from_ref, null},
    sync::{Mutex, PoisonError},
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

pub(crate) struct Job(Mutex<Option<OwnedHandle>>);

impl Job {
    pub(crate) fn create() -> Option<Self> {
        // SAFETY: null pointers create an anonymous, non-inheritable job handle.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: the successful call gave us sole ownership of the new handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the live info struct matches both the information class and the byte size.
        let configured = unsafe {
            SetInformationJobObject(
                handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        };
        (configured != 0).then(|| Self(Mutex::new(Some(handle))))
    }

    /// A closed job will not accept a late child. Call before allowing the child to do work.
    pub(crate) fn assign(&self, process: &impl AsRawHandle) -> bool {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(job) = guard.as_ref() else {
            return false;
        };
        // SAFETY: both borrowed handles remain open throughout the call.
        unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) != 0 }
    }

    pub(crate) fn close(&self) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drop(guard.take());
    }
}
