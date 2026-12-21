//! Windows adapters for the session server's boundary: creating a pipe the user's other
//! processes may open, reading the process on the far end of a pipe, and starting the server
//! as administrator. Every `unsafe` block wraps one Win32 call; the safe functions above them
//! own each handle and buffer.
#![allow(unsafe_code)]

use crate::elevate::ElevateError;
use std::{
    ffi::{OsStr, c_void},
    fs, io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::Path,
    ptr,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_SUCCESS, GetLastError, HANDLE,
        LocalFree,
    },
    Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    },
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        GetAce, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        GetSecurityDescriptorOwner, GetTokenInformation, INHERITED_ACE, MakeSelfRelativeSD,
        OBJECT_INHERIT_ACE, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
        SE_SELF_RELATIVE, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR_CONTROL, TOKEN_OWNER,
        TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
    },
    Storage::FileSystem::{CreateDirectoryW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT},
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

/// Built-in Administrators group SID. An elevated session server creates its endpoint
/// directory and token owned by this group by default.
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// The descriptor of an elevated server's pipe: SYSTEM, Administrators and the launching
/// user may read and write it, and its Medium integrity label keeps a low-integrity process
/// from writing to it. An elevated process would otherwise give the pipe its own High label
/// and an Administrators-owned DACL, which the non-elevated frontend could not open.
fn elevated_pipe_sddl() -> io::Result<String> {
    let sid = current_user_sid()?;
    Ok(format!(
        "D:(A;;GRGW;;;SY)(A;;GRGW;;;BA)(A;;GRGW;;;{sid})S:(ML;;NW;;;ME)"
    ))
}

/// The descriptor of an endpoint directory or token: a protected DACL for SYSTEM,
/// Administrators and the current user only. Directories inherit it to new entries.
fn private_sddl(inherit: bool) -> io::Result<String> {
    let sid = current_user_sid()?;
    let flags = if inherit { "OICI" } else { "" };
    Ok(format!(
        "D:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)(A;{flags};FA;;;{sid})"
    ))
}

/// Creates the endpoint directory with a private descriptor, or repairs an existing custom
/// directory owned by this user. Refuses links and files in its place.
pub fn prepare_directory(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let sddl = private_sddl(true)?;
    let descriptor = SecurityDescriptor::parse(&sddl)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let text = wide_os(path.as_os_str());
    // SAFETY: `text` is NUL terminated and `attributes` points at a live descriptor.
    let created = unsafe { CreateDirectoryW(text.as_ptr(), &attributes) };
    if created == 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
            return Err(err);
        }
    }
    verify_path(path, true)?;
    verify_owner(path)?;
    set_private_dacl(path, &sddl)?;
    verify_private_directory(path)
}

/// Applies a protected private ACL to a token file created inside the endpoint directory.
pub fn secure_file(path: &Path) -> io::Result<()> {
    verify_path(path, false)?;
    verify_owner(path)?;
    let sddl = private_sddl(false)?;
    set_private_dacl(path, &sddl)?;
    verify_private_file(path)
}

/// Verifies that the endpoint directory is owned by this user and has a private DACL.
pub fn verify_private_directory(path: &Path) -> io::Result<()> {
    verify_path(path, true)?;
    verify_dacl(path, PrivateKind::Directory)
}

/// Verifies that a token is a regular file owned by this user with a private DACL.
pub fn verify_private_file(path: &Path) -> io::Result<()> {
    verify_path(path, false)?;
    verify_dacl(path, PrivateKind::File)
}

fn verify_path(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is a link", path.display()),
        ));
    }
    let kind_ok = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if !kind_ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has the wrong kind", path.display()),
        ));
    }
    Ok(())
}

enum PrivateKind {
    Directory,
    File,
}

fn verify_owner(path: &Path) -> io::Result<()> {
    let descriptor = named_security_descriptor(path, OWNER_SECURITY_INFORMATION)?;
    check_owner(&descriptor, path)
}

fn check_owner(descriptor: &SecurityDescriptor, path: &Path) -> io::Result<()> {
    let mut owner: PSID = ptr::null_mut();
    let mut owner_defaulted = 0;
    // SAFETY: `descriptor` is a live descriptor and `owner` is a live out pointer.
    if unsafe { GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut owner_defaulted) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if owner.is_null() || !owned_by_this_user(&sid_to_string(owner)?)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not owned by this user", path.display()),
        ));
    }
    Ok(())
}

fn verify_dacl(path: &Path, kind: PrivateKind) -> io::Result<()> {
    let descriptor =
        named_security_descriptor(path, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION)?;
    check_owner(&descriptor, path)?;
    let current = current_user_sid()?;
    let mut control: SECURITY_DESCRIPTOR_CONTROL = 0;
    let mut revision = 0u32;
    // SAFETY: `descriptor` is a live descriptor and the out pointers are valid.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if control & SE_DACL_PROTECTED == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} inherits access", path.display()),
        ));
    }
    let mut present = 0;
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut dacl_defaulted = 0;
    // SAFETY: `descriptor` is a live descriptor and the out pointers are valid.
    if unsafe {
        GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut dacl_defaulted)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || dacl.is_null() || dacl_defaulted != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} has no explicit access list", path.display()),
        ));
    }
    // SAFETY: `dacl` is a live ACL from the descriptor above.
    let ace_count = unsafe { (*dacl).AceCount };
    if ace_count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} has an empty access list", path.display()),
        ));
    }
    let mut saw_user = false;
    for index in 0..u32::from(ace_count) {
        let mut raw: *mut c_void = ptr::null_mut();
        // SAFETY: `dacl` is live and `raw` is a live out pointer.
        if unsafe { GetAce(dacl, index, &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if raw.is_null() {
            return Err(io::Error::other("an access rule was missing"));
        }
        // SAFETY: `GetAce` returned a pointer to a complete ACE header.
        let header = unsafe { &*raw.cast::<ACE_HEADER>() };
        // 0 is ACCESS_ALLOWED_ACE_TYPE, the only rule an endpoint accepts.
        if header.AceType != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} has a non-allow rule", path.display()),
            ));
        }
        let ace_flags = u32::from(header.AceFlags);
        if ace_flags & INHERITED_ACE != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} inherits an access rule", path.display()),
            ));
        }
        let inherit = ace_flags & (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE);
        let expected = match kind {
            PrivateKind::Directory => OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
            PrivateKind::File => 0,
        };
        if inherit != expected {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} has an unexpected inheritance rule", path.display()),
            ));
        }
        // SAFETY: an allowed ACE begins with a header followed by the mask and SID.
        let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
        if ace.Mask != FILE_ALL_ACCESS {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} grants unexpected rights", path.display()),
            ));
        }
        let sid: PSID = ptr::addr_of!(ace.SidStart).cast_mut().cast();
        let sid = sid_to_string(sid)?;
        if sid == current {
            saw_user = true;
        }
        if !matches!(sid.as_str(), "S-1-5-18" | ADMINISTRATORS_SID) && sid != current {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} grants access to another account", path.display()),
            ));
        }
    }
    if !saw_user {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} does not grant this user access", path.display()),
        ));
    }
    Ok(())
}

fn named_security_descriptor(
    path: &Path,
    info: OBJECT_SECURITY_INFORMATION,
) -> io::Result<SecurityDescriptor> {
    let text = wide_os(path.as_os_str());
    let mut raw: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `text` is NUL terminated and `raw` is a live out pointer; null out pointers are
    // accepted because only the owner and DACL are requested.
    let result = unsafe {
        GetNamedSecurityInfoW(
            text.as_ptr(),
            SE_FILE_OBJECT,
            info,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut raw,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    Ok(SecurityDescriptor(raw))
}

fn set_private_dacl(path: &Path, sddl: &str) -> io::Result<()> {
    let descriptor = SecurityDescriptor::parse(sddl)?;
    let mut present = 0;
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut defaulted = 0;
    // SAFETY: `descriptor` is a live descriptor and the out pointers are valid.
    if unsafe { GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || dacl.is_null() {
        return Err(io::Error::other(
            "the private descriptor has no access list",
        ));
    }
    let text = wide_os(path.as_os_str());
    // SAFETY: `text` is NUL terminated, `dacl` lives in `descriptor`, and only the DACL is
    // changed. The protected flag drops inherited rules.
    let result = unsafe {
        SetNamedSecurityInfoW(
            text.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null(),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    Ok(())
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
    with_process_token(|token| {
        let buffer = token_information(token, TokenUser)?;
        // SAFETY: `buffer` holds a `TOKEN_USER` written by `GetTokenInformation`.
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        sid_to_string(user.User.Sid)
    })
}

/// Whether `owner` is this user, the owner this process gives the objects it creates, or the
/// Administrators group. An elevated administrator's objects belong to the Administrators group
/// by default, and the non-elevated frontend must still read the elevated server's token.
fn owned_by_this_user(owner: &str) -> io::Result<bool> {
    if owner == ADMINISTRATORS_SID || owner == current_user_sid()? {
        return Ok(true);
    }
    let default = with_process_token(|token| {
        let buffer = token_information(token, TokenOwner)?;
        // SAFETY: `buffer` holds a `TOKEN_OWNER` written by `GetTokenInformation`.
        let default = unsafe { &*buffer.as_ptr().cast::<TOKEN_OWNER>() };
        sid_to_string(default.Owner)
    })?;
    Ok(owner == default)
}

fn with_process_token<T>(read: impl FnOnce(HANDLE) -> io::Result<T>) -> io::Result<T> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo handle is always valid and `token` is a live out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = read(token);
    // SAFETY: `token` was opened above and is closed once.
    unsafe { CloseHandle(token) };
    result
}

/// One class of token information, in a buffer aligned for the structure it holds.
fn token_information(
    token: HANDLE,
    class: windows_sys::Win32::Security::TOKEN_INFORMATION_CLASS,
) -> io::Result<Vec<usize>> {
    let mut needed = 0u32;
    // SAFETY: a null buffer asks only for the required size.
    unsafe { GetTokenInformation(token, class, ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    // SAFETY: `buffer` holds `needed` bytes, aligned for the token structures.
    if unsafe {
        GetTokenInformation(
            token,
            class,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

fn sid_to_string(sid: PSID) -> io::Result<String> {
    let mut raw: *mut u16 = ptr::null_mut();
    // SAFETY: `sid` is a valid SID for this call and `raw` is a live out pointer.
    if unsafe { ConvertSidToStringSidW(sid, &mut raw) } == 0 {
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
    fn administrators_owner_is_accepted_from_a_non_elevated_process() -> io::Result<()> {
        assert!(owned_by_this_user(ADMINISTRATORS_SID)?);
        assert!(owned_by_this_user(&current_user_sid()?)?);
        assert!(!owned_by_this_user("S-1-5-21-0-0-0-9999")?);
        Ok(())
    }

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
        use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
        let sid = current_user_sid()?;
        assert!(sid.starts_with("S-1-"));
        let sddl = elevated_pipe_sddl()?;
        assert!(sddl.contains(&sid));
        assert!(sddl.contains("S:(ML;;NW;;;ME)"));
        assert!(sddl.contains("GRGW"));
        assert!(!sddl.contains("FA"));
        let descriptor = SecurityDescriptor::parse(&sddl)?;
        let mut present = 0;
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut defaulted = 0;
        assert_ne!(
            // SAFETY: `descriptor` is a live descriptor and the out pointers are valid.
            unsafe {
                GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted)
            },
            0
        );
        assert_ne!(present, 0);
        assert!(!dacl.is_null());
        // SAFETY: `dacl` is a live ACL from the descriptor above.
        let count = unsafe { (*dacl).AceCount };
        assert_eq!(count, 3);
        for index in 0..u32::from(count) {
            let mut raw: *mut c_void = ptr::null_mut();
            // SAFETY: `dacl` is live and `raw` is a live out pointer.
            assert_ne!(unsafe { GetAce(dacl, index, &mut raw) }, 0);
            // SAFETY: `GetAce` returned a pointer to a complete ACE header.
            let header = unsafe { &*raw.cast::<ACE_HEADER>() };
            assert_eq!(header.AceType, 0);
            // SAFETY: an allowed ACE begins with a header followed by the mask and SID.
            let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
            assert_eq!(ace.Mask, GENERIC_READ | GENERIC_WRITE);
        }
        Ok(())
    }
}
