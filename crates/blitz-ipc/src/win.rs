//! Windows adapters for the session server's boundary: creating a pipe the user's other
//! processes may open, reading the process on the far end of a pipe, and starting the server
//! as administrator. Every `unsafe` block wraps one Win32 call; the safe functions above them
//! own each handle and buffer.
#![allow(unsafe_code)]

use crate::elevate::ElevateError;
use std::{
    ffi::{OsStr, c_void},
    io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::Path,
    ptr,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, HANDLE, LocalFree},
    Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    },
    Security::{
        GetSecurityDescriptorControl, GetTokenInformation, MakeSelfRelativeSD,
        PSECURITY_DESCRIPTOR, SE_SELF_RELATIVE, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR_CONTROL,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{
        Memory::{LPTR, LocalAlloc},
        Pipes::GetNamedPipeClientProcessId,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
    UI::{
        Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_HIDE,
    },
};

/// Ask for the process handle and wait for startup, as the caller connects right after.
const ELEVATE_FLAGS: u32 = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;

/// The descriptor of an elevated server's pipe: SYSTEM, Administrators and the launching
/// user may use it, and its Medium integrity label keeps a low-integrity process from writing
/// to it. An elevated process would otherwise give the pipe its own High label and an
/// Administrators-owned DACL, which the non-elevated frontend could not open.
fn elevated_pipe_sddl() -> io::Result<String> {
    let sid = current_user_sid()?;
    Ok(format!(
        "D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid})S:(ML;;NW;;;ME)"
    ))
}

/// Creates one pipe instance. An elevated server's pipe also accepts the launching user's
/// processes; every other pipe keeps the default descriptor.
pub fn create_pipe(name: &str, first: bool, elevated: bool) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    if !elevated {
        return options.create(name);
    }
    let descriptor = SecurityDescriptor::parse(&elevated_pipe_sddl()?)?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: `attributes` points at a live self-relative descriptor, which outlives the
    // call, and the handle created is not inheritable.
    unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) }
}

/// The process on the client end of a connected pipe.
pub fn client_process_id(pipe: &NamedPipeServer) -> Option<u32> {
    let mut pid = 0u32;
    let handle: HANDLE = pipe.as_raw_handle();
    // SAFETY: `pipe` owns its handle and `pid` is a live out pointer.
    let ok = unsafe { GetNamedPipeClientProcessId(handle, &mut pid) };
    (ok != 0).then_some(pid)
}

/// Quotes one argument so `CommandLineToArgvW` parses it back unchanged: backslashes before a
/// quote or the closing quote are doubled, and embedded quotes are escaped.
fn quote_arg(arg: &OsStr) -> String {
    let text = arg.to_string_lossy();
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for ch in text.chars() {
        if ch == '\\' {
            backslashes += 1;
            continue;
        }
        let count = if ch == '"' {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        for _ in 0..count {
            quoted.push('\\');
        }
        backslashes = 0;
        quoted.push(ch);
    }
    for _ in 0..backslashes * 2 {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

/// Starts the session server as administrator. Returns once Windows created the process, or
/// when the user dismissed the consent prompt.
pub fn elevate(server: &Path, dir: &Path, client: u32, nonce: &str) -> Result<(), ElevateError> {
    let verb = wide("runas");
    let file = wide_os(server.as_os_str());
    let parameters = wide(&format!(
        "--dir {} --client {client} --nonce {}",
        quote_arg(dir.as_os_str()),
        quote_arg(OsStr::new(nonce))
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: ELEVATE_FLAGS,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: the strings and `info` stay alive for the call, and every field the API reads
    // is initialized.
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        // SAFETY: reading this thread's last error is always valid.
        let code = unsafe { GetLastError() };
        return Err(if code == ERROR_CANCELLED {
            ElevateError::Cancelled
        } else {
            ElevateError::Failed(io::Error::from_raw_os_error(code as i32).to_string())
        });
    }
    if !info.hProcess.is_null() {
        // SAFETY: the handle belongs to this call and is closed once.
        unsafe { CloseHandle(info.hProcess) };
    }
    Ok(())
}

/// A security descriptor allocated with the Windows allocator.
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    /// Parses an SDDL string into a self-relative descriptor, as object creation requires.
    fn parse(sddl: &str) -> io::Result<Self> {
        let text = wide(sddl);
        let mut raw: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `text` is NUL terminated and `raw` is a live out pointer.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let descriptor = Self(raw);
        let mut control: SECURITY_DESCRIPTOR_CONTROL = 0;
        let mut revision = 0u32;
        // SAFETY: `descriptor.0` is a live descriptor.
        if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if control & SE_SELF_RELATIVE != 0 {
            Ok(descriptor)
        } else {
            descriptor.relative()
        }
    }

    /// Copies an absolute descriptor into a self-relative one.
    fn relative(&self) -> io::Result<Self> {
        let mut length = 0u32;
        // SAFETY: a null buffer asks only for the required size.
        unsafe { MakeSelfRelativeSD(self.0, ptr::null_mut(), &mut length) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `length` was just returned as the size of the copy.
        let buffer = unsafe { LocalAlloc(LPTR, length as usize) }.cast::<c_void>();
        if buffer.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `buffer` holds `length` zeroed bytes and `self.0` is a live descriptor.
        if unsafe { MakeSelfRelativeSD(self.0, buffer, &mut length) } == 0 {
            // SAFETY: `buffer` was allocated above and is not stored anywhere.
            unsafe { LocalFree(buffer) };
            return Err(io::Error::last_os_error());
        }
        Ok(Self(buffer))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: every pointer this type holds came from a local-memory allocation.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_os(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// The current process user's SID in SDDL form.
fn current_user_sid() -> io::Result<String> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo handle is always valid and `token` is a live out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = token_user_sid(token);
    // SAFETY: `token` was opened above and is closed once.
    unsafe { CloseHandle(token) };
    result
}

fn token_user_sid(token: HANDLE) -> io::Result<String> {
    let mut needed = 0u32;
    // SAFETY: a null buffer asks only for the required size.
    unsafe { GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    // SAFETY: `buffer` holds `needed` bytes and is suitably aligned for `TOKEN_USER`.
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `buffer` holds a `TOKEN_USER` written by the call above.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut raw: *mut u16 = ptr::null_mut();
    // SAFETY: the SID lives in `buffer` for this call and `raw` is a live out pointer.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut len = 0usize;
    // SAFETY: `raw` is a NUL-terminated string until its terminator.
    while unsafe { *raw.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` in-bounds UTF-16 units were just found.
    let sid = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(raw, len) });
    // SAFETY: `raw` was allocated above and is freed once.
    unsafe { LocalFree(raw.cast()) };
    Ok(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_for_command_line_to_argv() {
        assert_eq!(quote_arg(OsStr::new(r"C:\tmp")), r#""C:\tmp""#);
        assert_eq!(quote_arg(OsStr::new(r"C:\tmp\")), r#""C:\tmp\\""#);
        assert_eq!(quote_arg(OsStr::new(r#"C:\a"b"#)), r#""C:\a\"b""#);
        let five = "\\".repeat(5);
        assert_eq!(quote_arg(OsStr::new("a\\\\\"b")), format!("\"a{five}\"b\""));
    }

    #[test]
    fn the_pipe_descriptor_names_the_current_user() -> io::Result<()> {
        let sid = current_user_sid()?;
        assert!(sid.starts_with("S-1-"));
        assert!(elevated_pipe_sddl()?.contains(&sid));
        Ok(())
    }
}
