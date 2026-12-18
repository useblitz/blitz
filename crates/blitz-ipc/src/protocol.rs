//! Messages between a frontend and the session server, and their framing.
//!
//! Each message is a little-endian `u32` length followed by that many bytes of JSON. The first
//! request on a connection is always [`Request::Hello`], whose shape never changes, so any
//! two versions can at least tell each other that they disagree.

use blitz_core::{Cell, Frame, Key, Launch, Mods, Run, SessionId, View};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The protocol version this build speaks. The server refuses any other.
pub const VERSION: u32 = 4;

/// The largest message either side accepts, so a corrupt length cannot exhaust memory.
const MAX_MESSAGE: usize = 64 << 20;

/// What a frontend asks of the server.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub enum Request {
    /// Opens a connection: the protocol version and the endpoint's token.
    Hello {
        /// The client's [`VERSION`].
        version: u32,
        /// The secret the server wrote to the endpoint directory.
        token: String,
    },
    /// Asks for [`Reply::Sessions`].
    List,
    /// Starts a shell under an ID the client chose, and attaches to it.
    Spawn {
        /// A new, random ID.
        id: SessionId,
        /// What to run.
        launch: Launch,
        /// Grid width in cells.
        cols: u16,
        /// Grid height in cells.
        rows: u16,
        /// History from [`Reply::Exported`] to replay into scrollback before the shell starts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        history: Option<String>,
    },
    /// Asks for [`Reply::Exported`]: a session's history and directory, captured to restore
    /// it later. A full-screen program loses its screen, so export only before closing.
    Export {
        /// The session to capture.
        id: SessionId,
    },
    /// Starts receiving a session's frames, beginning with a full one.
    Attach {
        /// The session to show.
        id: SessionId,
    },
    /// Stops receiving a session's frames. The shell keeps running.
    Detach {
        /// The session to stop showing.
        id: SessionId,
    },
    /// Writes bytes to the shell.
    Input {
        /// The session to write to.
        id: SessionId,
        /// Text or escape sequences, already encoded.
        bytes: Vec<u8>,
    },
    /// Writes a key the server encodes against the program's current modes.
    Key {
        /// The session to write to.
        id: SessionId,
        /// The key pressed.
        key: Key,
        /// Modifiers held with it.
        mods: Mods,
    },
    /// Resizes the grid.
    Resize {
        /// The session to resize.
        id: SessionId,
        /// Grid width in cells.
        cols: u16,
        /// Grid height in cells.
        rows: u16,
    },
    /// Search output, with zero for a fresh query and signed steps for navigation.
    Find {
        /// Target session.
        id: SessionId,
        /// Regular expression, empty to dismiss.
        pattern: String,
        /// Navigation direction.
        step: i8,
    },
    /// Scrolls, positive toward older output. Servers that predate `at` move the history.
    Scroll {
        /// The session to scroll.
        id: SessionId,
        /// Lines to move.
        lines: i32,
        /// The column and row under the pointer when the wheel moved. The running program gets
        /// the wheel if it wants it. None always moves the history.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<(u16, u16)>,
    },
    /// Asks for [`Reply::Text`]: plain text from the history, both ends inclusive. Only servers
    /// that report a [`Frame::view`] know this request.
    Text {
        /// The session to read.
        id: SessionId,
        /// The first cell, by history row.
        start: Cell,
        /// The last cell, by history row.
        end: Cell,
    },
    /// Ends the shell and forgets the session.
    Close {
        /// The session to end.
        id: SessionId,
    },
}

/// What the server sends a frontend.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub enum Reply {
    /// The server accepted [`Request::Hello`].
    Welcome {
        /// The server's [`VERSION`].
        version: u32,
    },
    /// The server refused [`Request::Hello`] and will close the connection.
    Refused {
        /// Why, for the user.
        reason: String,
    },
    /// Every session the server holds, oldest first.
    Sessions(Vec<SessionInfo>),
    /// A session's display changed.
    Update {
        /// The session that changed.
        id: SessionId,
        /// What changed since the previous update on this connection.
        update: Update,
    },
    /// The answer to [`Request::Export`].
    Exported {
        /// The session captured.
        id: SessionId,
        /// Scrollback and screen as VT text, empty when the session could not be captured.
        history: String,
        /// The local directory the shell last reported.
        cwd: Option<PathBuf>,
    },
    /// The answer to [`Request::Text`].
    Text {
        /// The session read.
        id: SessionId,
        /// Its text, empty when it could not be read.
        text: String,
    },
    /// The session does not exist (any more).
    Gone {
        /// The missing session.
        id: SessionId,
    },
}

/// A session as [`Request::List`] reports it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SessionInfo {
    /// Its ID.
    pub id: SessionId,
    /// What it runs.
    pub launch: Launch,
    /// Its current terminal title.
    pub title: String,
    /// Whether any frontend is showing it. Unattached sessions are orphans to recover.
    pub attached: bool,
    /// Whether its shell has exited.
    pub ended: bool,
}

/// A frame relative to the last one sent on the same connection: every row on attach, only
/// the rows that changed after that. A connection is ordered and lossless, so a missed update
/// cannot happen; a new attachment starts over with a full frame.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Update {
    /// `rows` holds every row, and nothing is kept from before.
    pub full: bool,
    /// The number of rows in the frame.
    pub height: usize,
    /// Changed rows by index.
    pub rows: Vec<(usize, Vec<Run>)>,
    /// Search position and count.
    pub matches: Option<(usize, usize)>,
    /// Visible result spans.
    pub highlights: Vec<(usize, usize, usize, bool)>,
    /// See [`Frame::cursor`].
    pub cursor: Option<(usize, usize)>,
    /// See [`Frame::error`].
    pub error: Option<String>,
    /// See [`Frame::ended`].
    pub ended: bool,
    /// See [`Frame::exit_code`].
    pub exit_code: Option<u32>,
    /// See [`Frame::title`].
    pub title: String,
    /// See [`Frame::bracketed`].
    pub bracketed: bool,
    /// See [`Frame::application`].
    pub application: bool,
    /// See [`Frame::cwd`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Local shell process ID.
    pub shell_pid: Option<u32>,
    /// Current shell integration execution state.
    #[serde(default)]
    pub command_running: bool,
    /// See [`Frame::full_screen`].
    #[serde(default)]
    pub full_screen: bool,
    /// See [`Frame::view`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
}

impl Update {
    /// What turns `previous` into `next`, or all of `next` when there is no previous frame.
    pub fn between(previous: Option<&Frame>, next: &Frame) -> Self {
        let rows = next
            .rows
            .iter()
            .enumerate()
            .filter(|(i, row)| previous.is_none_or(|p| p.rows.get(*i) != Some(*row)))
            .map(|(i, row)| (i, row.clone()))
            .collect();
        Self {
            full: previous.is_none(),
            height: next.rows.len(),
            rows,
            matches: next.matches,
            highlights: next.highlights.clone(),
            cursor: next.cursor,
            error: next.error.clone(),
            ended: next.ended,
            exit_code: next.exit_code,
            title: next.title.clone(),
            bracketed: next.bracketed,
            application: next.application,
            cwd: next.cwd.clone(),
            shell_pid: next.shell_pid,
            command_running: next.command_running,
            full_screen: next.full_screen,
            view: next.view,
        }
    }

    /// The frame this update describes, built on `previous` unless it is full.
    pub fn apply(self, previous: Option<&Frame>) -> Frame {
        let mut rows = match previous {
            Some(previous) if !self.full => previous.rows.clone(),
            _ => Vec::new(),
        };
        rows.resize_with(self.height, Vec::new);
        for (i, row) in self.rows {
            if let Some(slot) = rows.get_mut(i) {
                *slot = row;
            }
        }
        Frame {
            rows,
            matches: self.matches,
            highlights: self.highlights,
            cursor: self.cursor,
            error: self.error,
            ended: self.ended,
            exit_code: self.exit_code,
            title: self.title,
            bracketed: self.bracketed,
            application: self.application,
            cwd: self.cwd,
            shell_pid: self.shell_pid,
            command_running: self.command_running,
            full_screen: self.full_screen,
            view: self.view,
        }
    }
}

/// Writes one message.
pub async fn write<W, T>(writer: &mut W, message: &T) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut buf = vec![0; 4];
    serde_json::to_writer(&mut buf, message)?;
    let len = buf.len() - 4;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message too large",
        ));
    }
    buf[..4].copy_from_slice(&(len as u32).to_le_bytes());
    writer.write_all(&buf).await?;
    writer.flush().await
}

/// Reads one message. A clean end of stream is [`io::ErrorKind::UnexpectedEof`].
pub async fn read<R, T>(reader: &mut R) -> io::Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let len = reader.read_u32_le().await? as usize;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut buf = vec![0; len];
    reader.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(col: usize, text: &str) -> Run {
        Run {
            col,
            width: text.chars().count(),
            text: text.into(),
            fg: None,
            bg: Some(0x102030),
            fg_source: None,
            bg_source: None,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    fn frame(rows: &[&str]) -> Frame {
        Frame {
            rows: rows.iter().map(|text| vec![run(0, text)]).collect(),
            cursor: Some((1, 0)),
            title: "shell".into(),
            ..Frame::default()
        }
    }

    #[test]
    fn updates_carry_only_changed_rows_and_rebuild_the_frame() {
        let first = frame(&["a", "b", "c"]);
        let full = Update::between(None, &first);
        assert!(full.full);
        assert_eq!(full.rows.len(), 3);
        assert_eq!(full.clone().apply(None), first);

        let mut next = frame(&["a", "B", "c", "d"]);
        next.matches = Some((1, 1));
        next.highlights.push((0, 0, 1, true));
        next.ended = true;
        next.full_screen = true;
        next.view = Some(View { top: 7, total: 11 });
        next.exit_code = Some(2);
        next.cwd = Some("C:\\work".into());
        let diff = Update::between(Some(&first), &next);
        assert!(!diff.full);
        assert_eq!(
            diff.rows.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(diff.apply(Some(&first)), next);

        let shorter = frame(&["a"]);
        assert_eq!(
            Update::between(Some(&next), &shorter).apply(Some(&next)),
            shorter
        );
        // A full update ignores whatever the receiver held before.
        assert_eq!(full.apply(Some(&next)), first);
    }

    #[test]
    fn optional_color_sources_round_trip_and_old_frames_still_decode() -> serde_json::Result<()> {
        let mut row = run(0, "hello");
        let old = serde_json::to_string(&row)?;
        assert!(!old.contains("_source"));
        assert_eq!(serde_json::from_str::<Run>(&old)?, row);
        row.bg_source = Some(blitz_core::ColorSource::Ansi(12));
        let json = serde_json::to_string(&row)?;
        assert_eq!(serde_json::from_str::<Run>(&json)?, row);
        Ok(())
    }

    #[test]
    fn messages_round_trip_through_a_stream() -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        runtime.block_on(async {
            let (mut a, mut b) = tokio::io::duplex(1024);
            let request = Request::Spawn {
                id: SessionId(7),
                launch: Launch {
                    program: "cmd.exe".into(),
                    args: vec!["/k".into()],
                    env: vec![("A".into(), "B".into())],
                    cwd: Some("C:\\work".into()),
                },
                cols: 80,
                rows: 24,
                history: Some("\x1b[0mearlier".into()),
            };
            write(&mut a, &request).await?;
            write(
                &mut a,
                &Request::Input {
                    id: SessionId(7),
                    bytes: b"\x1b[A".to_vec(),
                },
            )
            .await?;
            assert_eq!(read::<_, Request>(&mut b).await?, request);
            assert!(matches!(
                read::<_, Request>(&mut b).await?,
                Request::Input { bytes, .. } if bytes == b"\x1b[A"
            ));
            drop(a);
            let end = read::<_, Request>(&mut b).await;
            assert_eq!(
                end.err().map(|e| e.kind()),
                Some(io::ErrorKind::UnexpectedEof)
            );
            Ok(())
        })
    }

    #[test]
    fn an_oversized_length_is_rejected_before_allocating() -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        runtime.block_on(async {
            let bytes = u32::MAX.to_le_bytes();
            let result = read::<_, Request>(&mut &bytes[..]).await;
            assert_eq!(
                result.err().map(|e| e.kind()),
                Some(io::ErrorKind::InvalidData)
            );
            Ok(())
        })
    }
}
