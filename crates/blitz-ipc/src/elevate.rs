//! Starting the session server with administrator rights.
//!
//! Only Windows elevates through a server of its own: an elevated console needs an elevated
//! process, and consent comes from the UAC prompt. On Unix the admin shell is an ordinary
//! `sudo` or `doas` launcher inside its tab, so there is nothing to start here.

use std::{fmt, path::Path};

/// Why an elevated session server could not be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ElevateError {
    /// The user dismissed the consent prompt.
    Cancelled,
    /// Windows could not create the process, or the server was not found.
    Failed(String),
}

impl fmt::Display for ElevateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("elevation was cancelled"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ElevateError {}

/// Starts `server` with administrator rights on the endpoint in `dir`, serving only the
/// frontend process `client`. Blocks while the consent prompt is open, so call it off the
/// UI thread. Windows creates the process after consent; everything after that is the
/// server's own startup.
pub fn start_server(
    server: &Path,
    dir: &Path,
    client: u32,
    nonce: &str,
) -> Result<(), ElevateError> {
    #[cfg(windows)]
    {
        crate::win::elevate(server, dir, client, nonce)
    }
    #[cfg(not(windows))]
    {
        let _ = (server, dir, client, nonce);
        Err(ElevateError::Failed(
            "an elevated session server needs Windows".into(),
        ))
    }
}
