//! Keeps the Windows named pipe to one user: the player creates it owned by and open to the current user
//! only, and a client refuses a pipe somebody else created under the same name.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::RawHandle;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// A security descriptor that makes the current user the owner and the only one with access.
pub(crate) struct OwnerOnly(PSECURITY_DESCRIPTOR);

impl OwnerOnly {
    pub(crate) fn new() -> io::Result<Self> {
        let sid = current_user_sid()?;
        let sddl: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid})").encode_utf16().chain([0]).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `sddl` is NUL-terminated and `descriptor` is writable; the result is freed in `drop`.
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }

    /// For `CreateNamedPipe`; valid while `self` lives.
    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0, bInheritHandle: 0 }
    }
}

impl Drop for OwnerOnly {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(self.0) };
    }
}

/// # Errors
/// `PermissionDenied` when the pipe behind `handle` is owned by another user.
pub(crate) fn require_own_pipe(handle: RawHandle) -> io::Result<()> {
    let mut owner: PSID = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the handle is an open pipe; `owner` points into `descriptor`, which is freed below.
    let status = unsafe {
        GetSecurityInfo(handle as HANDLE, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, null_mut(), null_mut(), null_mut(), &mut descriptor)
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let owner = sid_string(owner);
    // SAFETY: allocated by GetSecurityInfo.
    unsafe { LocalFree(descriptor) };
    if owner? != current_user_sid()? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the player pipe belongs to another user"));
    }
    Ok(())
}

fn current_user_sid() -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle of this process is always valid; `token` is writable and closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // TOKEN_USER is followed by the SID it points to; u64 storage keeps it aligned.
    let mut buffer = [0u64; 32];
    let mut needed = 0u32;
    // SAFETY: the buffer is writable for the length passed.
    let ok = unsafe { GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast::<c_void>(), size_of_val(&buffer) as u32, &mut needed) };
    let result = if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: GetTokenInformation filled the buffer with a TOKEN_USER.
        sid_string(unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid })
    };
    // SAFETY: `token` came from OpenProcessToken.
    unsafe { CloseHandle(token) };
    result
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` is a valid SID and `text` is writable; the string is freed below.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `text` is a NUL-terminated string allocated by ConvertSidToStringSidW.
    unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let string = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(string)
    }
}
