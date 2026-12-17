//! Starting one shell as administrator.
//!
//! Windows keeps an elevated shell on a session server of its own, started through the UAC
//! consent prompt, because only an elevated process can create an elevated console. Unix has
//! no equivalent that attaches to a PTY, so its tab runs the system's escalation launcher in
//! front of the shell and asks for the password in the terminal.

use blitz_core::Launch;
use std::path::PathBuf;

/// How this platform starts an administrator shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// Unix: the tab runs this launcher in front of the shell.
    #[cfg_attr(windows, allow(dead_code))]
    Launcher(PathBuf),
    /// Windows: the shell runs on the separate, elevated session server.
    #[cfg_attr(not(windows), allow(dead_code))]
    Server,
}

/// How this platform starts an administrator shell, or `None` when it cannot.
pub fn method() -> Option<Method> {
    #[cfg(windows)]
    {
        Some(Method::Server)
    }
    #[cfg(not(windows))]
    {
        let var = |name: &str| std::env::var(name).ok();
        let exists = |path: &std::path::Path| path.is_file();
        ["sudo", "doas"]
            .into_iter()
            .find_map(|name| blitz_plugins::resolve(name, var, exists))
            .map(Method::Launcher)
    }
}

/// The launch for an administrator shell of `shell`.
///
/// On Windows the shell keeps its own launch, because the elevated server runs it as usual.
/// Elsewhere the launcher runs in front of the shell's program with none of its arguments or
/// environment: a plugin's profile arguments point at the user's folders, where root would
/// leave root-owned files that the user's own shell could no longer write.
pub fn launch(method: &Method, shell: &Launch) -> Launch {
    match method {
        Method::Launcher(launcher) => Launch {
            program: launcher.clone(),
            args: vec!["--".into(), shell.program.to_string_lossy().into_owned()],
            env: Vec::new(),
            cwd: shell.cwd.clone(),
        },
        Method::Server => shell.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn managed_shell() -> Launch {
        Launch {
            program: "/home/me/.local/share/Blitz/downloads/blitz.nushell/nu/abc/nu".into(),
            args: vec![
                "--config-home".into(),
                "/home/me/.local/share/Blitz/profiles/blitz.nushell/nu".into(),
            ],
            env: vec![(
                "BLITZ_SHELL_PROFILE".into(),
                "/home/me/.local/share/Blitz/profiles/blitz.nushell/nu".into(),
            )],
            cwd: Some("/work".into()),
        }
    }

    #[test]
    fn a_launcher_admin_shell_drops_the_users_profile_arguments() {
        let method = Method::Launcher(PathBuf::from("/usr/bin/sudo"));
        let launch = super::launch(&method, &managed_shell());
        assert_eq!(launch.program, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            launch.args,
            [
                "--",
                "/home/me/.local/share/Blitz/downloads/blitz.nushell/nu/abc/nu",
            ]
        );
        assert!(launch.env.is_empty());
        assert_eq!(launch.cwd, Some(PathBuf::from("/work")));
    }

    #[test]
    fn a_server_admin_shell_keeps_the_chosen_shell() {
        let shell = managed_shell();
        assert_eq!(super::launch(&Method::Server, &shell), shell);
    }
}
