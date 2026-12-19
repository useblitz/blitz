//! Unix adapters for the endpoint boundary: the process's effective user ID and the
//! no-follow flag used when opening a private token.
#![allow(unsafe_code)]

/// The process's effective user ID.
pub fn effective_uid() -> u32 {
    // SAFETY: `geteuid` takes no arguments, has no preconditions and always succeeds.
    unsafe { geteuid() }
}

/// Do not follow a symbolic link at the final path component.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub const O_NOFOLLOW: i32 = 0o400000;

/// Do not follow a symbolic link at the final path component.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub const O_NOFOLLOW: i32 = 0x0100;

unsafe extern "C" {
    fn geteuid() -> u32;
}
