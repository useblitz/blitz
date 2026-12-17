//! Operating systems and architectures a plugin can declare.

use serde::Deserialize;

/// An operating system Blitz runs on.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    /// Microsoft Windows.
    Windows,
    /// Apple macOS.
    Macos,
    /// Linux distributions, on Wayland or X11.
    Linux,
}

/// A processor architecture Blitz builds for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Arch {
    /// 64-bit x86.
    X86_64,
    /// 64-bit Arm.
    Aarch64,
}

/// The system a plugin is checked against.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Platform {
    /// The running operating system.
    pub os: Os,
    /// The running architecture, if Blitz knows it.
    pub arch: Option<Arch>,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Self {
        let os = if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => Some(Arch::X86_64),
            "aarch64" => Some(Arch::Aarch64),
            _ => None,
        };
        Self { os, arch }
    }
}
