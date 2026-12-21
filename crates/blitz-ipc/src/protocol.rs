//! Messages between a frontend and the session server, and their framing.
//!
//! Each message is a little-endian `u32` length followed by that many bytes of JSON. The first
//! request on a connection is always [`Request::Hello`], whose shape never changes, so any
//! two versions can at least tell each other that they disagree.

use blitz_core::{
    Cell, Frame, ImageData, ImagePlacement, Key, Launch, Mods, MouseAction, MouseButton, Run,
    SessionId, View,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The protocol version this build speaks. The server refuses any other.
pub const VERSION: u32 = 6;

/// Maximum outstanding export and text requests per client connection.
pub const SLOW_BACKLOG: usize = 64;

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
        /// Cell size in the frontend's device pixels, which images are sized by.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cell: Option<(u16, u16)>,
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
    /// Forwards a pointer press, release, or motion event to a program tracking the mouse.
    Mouse {
        /// Target session.
        id: SessionId,
        /// Press, release, or motion.
        action: MouseAction,
        /// Button associated with the event, if any.
        button: Option<MouseButton>,
        /// Zero-based viewport column.
        col: u16,
        /// Zero-based viewport row.
        row: u16,
        /// Keyboard modifiers held during the event.
        mods: Mods,
        /// Whether any button is currently pressed.
        any_pressed: bool,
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
#[allow(clippy::large_enum_variant)]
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
    /// The running program wrote text to the clipboard via OSC 52.
    ClipboardWrite {
        /// The session that emitted the write.
        id: SessionId,
        /// UTF-8 text payload.
        text: String,
    },
    /// The running program asked to read the clipboard via OSC 52.
    ClipboardRead {
        /// The session that emitted the query.
        id: SessionId,
        /// Selection identifier (usually `"c"`).
        selection: String,
    },
    /// The pixels of an image that a following update places, sent once per attachment.
    Image {
        /// The session owning the image.
        id: SessionId,
        /// Matches [`ImagePlacement::id`].
        image_id: u64,
        /// The pixels, base64 on the wire.
        #[serde(with = "pixels")]
        data: Arc<ImageData>,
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

/// Image pixels as base64. A JSON array of bytes would be about four times their size, past
/// the message limit for a large image.
mod pixels {
    use super::{Arc, ImageData};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

    #[derive(Deserialize, Serialize)]
    struct Wire<'a> {
        width: u32,
        height: u32,
        rgba: std::borrow::Cow<'a, str>,
    }

    pub fn serialize<S: Serializer>(data: &Arc<ImageData>, to: S) -> Result<S::Ok, S::Error> {
        Wire {
            width: data.width,
            height: data.height,
            rgba: STANDARD.encode(&data.rgba).into(),
        }
        .serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<ImageData>, D::Error> {
        let wire = Wire::deserialize(from)?;
        let rgba = STANDARD
            .decode(wire.rgba.as_bytes())
            .map_err(D::Error::custom)?;
        Ok(Arc::new(ImageData {
            width: wire.width,
            height: wire.height,
            rgba,
        }))
    }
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
    /// See [`Frame::mouse_tracking`].
    #[serde(default)]
    pub mouse_tracking: bool,
    /// See [`Frame::view`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
    /// See [`Frame::wrapped_rows`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wrapped_rows: Vec<bool>,
    /// See [`Frame::images`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImagePlacement>,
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
            mouse_tracking: next.mouse_tracking,
            view: next.view,
            wrapped_rows: next.wrapped_rows.clone(),
            images: next.images.clone(),
        }
    }

    /// The frame this update describes, built on `previous` unless it is full.
    pub fn apply(self, previous: Option<&Frame>) -> Frame {
        let Update {
            full,
            height,
            rows: changed,
            matches,
            highlights,
            cursor,
            error,
            ended,
            exit_code,
            title,
            bracketed,
            application,
            cwd,
            shell_pid,
            command_running,
            full_screen,
            mouse_tracking,
            view,
            wrapped_rows,
            images,
        } = self;
        let mut changed = changed;
        changed.sort_by_key(|(i, _)| *i);
        let mut changed = changed.into_iter().peekable();
        let previous = previous.filter(|_| !full);
        let mut rows = Vec::with_capacity(height);
        for i in 0..height {
            let mut replacement = None;
            while let Some((index, _)) = changed.peek() {
                if *index < i {
                    changed.next();
                    continue;
                }
                if *index == i {
                    if let Some((_, row)) = changed.next() {
                        replacement = Some(row);
                    }
                    continue;
                }
                break;
            }
            if let Some(row) = replacement {
                rows.push(row);
            } else if let Some(row) = previous.and_then(|frame| frame.rows.get(i)) {
                rows.push(row.clone());
            } else {
                rows.push(Vec::new());
            }
        }
        Frame {
            rows,
            matches,
            highlights,
            cursor,
            error,
            ended,
            exit_code,
            title,
            bracketed,
            application,
            cwd,
            shell_pid,
            command_running,
            full_screen,
            mouse_tracking,
            view,
            wrapped_rows,
            images,
        }
    }

    /// Like [`Update::apply`], but reuses `previous`'s rows instead of cloning those that stay.
    pub(crate) fn apply_owned(self, previous: Option<Frame>) -> Frame {
        let Update {
            full,
            height,
            rows: changed,
            matches,
            highlights,
            cursor,
            error,
            ended,
            exit_code,
            title,
            bracketed,
            application,
            cwd,
            shell_pid,
            command_running,
            full_screen,
            mouse_tracking,
            view,
            wrapped_rows,
            images,
        } = self;
        let mut rows = match previous {
            Some(previous) if !full => previous.rows,
            _ => Vec::new(),
        };
        rows.resize_with(height, Vec::default);
        for (i, row) in changed {
            if let Some(slot) = rows.get_mut(i) {
                *slot = row;
            }
        }
        Frame {
            rows,
            matches,
            highlights,
            cursor,
            error,
            ended,
            exit_code,
            title,
            bracketed,
            application,
            cwd,
            shell_pid,
            command_running,
            full_screen,
            mouse_tracking,
            view,
            wrapped_rows,
            images,
        }
    }
}

struct ChangedRows<'a> {
    previous: Option<&'a Frame>,
    next: &'a Frame,
}

impl Serialize for ChangedRows<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(None)?;
        for (i, row) in self.next.rows.iter().enumerate() {
            if self.previous.is_none_or(|p| p.rows.get(i) != Some(row)) {
                seq.serialize_element(&(i, row))?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct UpdateRef<'a> {
    full: bool,
    height: usize,
    rows: ChangedRows<'a>,
    matches: Option<(usize, usize)>,
    highlights: &'a [(usize, usize, usize, bool)],
    cursor: Option<(usize, usize)>,
    error: Option<&'a str>,
    ended: bool,
    exit_code: Option<u32>,
    title: &'a str,
    bracketed: bool,
    application: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<&'a PathBuf>,
    shell_pid: Option<u32>,
    command_running: bool,
    full_screen: bool,
    mouse_tracking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    view: Option<View>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    wrapped_rows: &'a [bool],
    #[serde(skip_serializing_if = "slice_is_empty")]
    images: &'a [ImagePlacement],
}

fn slice_is_empty<T>(slice: &&[T]) -> bool {
    slice.is_empty()
}

impl<'a> UpdateRef<'a> {
    fn new(previous: Option<&'a Frame>, next: &'a Frame) -> Self {
        Self {
            full: previous.is_none(),
            height: next.rows.len(),
            rows: ChangedRows { previous, next },
            matches: next.matches,
            highlights: &next.highlights,
            cursor: next.cursor,
            error: next.error.as_deref(),
            ended: next.ended,
            exit_code: next.exit_code,
            title: &next.title,
            bracketed: next.bracketed,
            application: next.application,
            cwd: next.cwd.as_ref(),
            shell_pid: next.shell_pid,
            command_running: next.command_running,
            full_screen: next.full_screen,
            mouse_tracking: next.mouse_tracking,
            view: next.view,
            wrapped_rows: &next.wrapped_rows,
            images: &next.images,
        }
    }
}

#[derive(Serialize)]
enum ReplyRef<'a> {
    Update {
        id: SessionId,
        update: UpdateRef<'a>,
    },
}

fn prepare(buf: &mut Vec<u8>) {
    buf.clear();
    buf.extend_from_slice(&[0; 4]);
}

async fn finish<W>(writer: &mut W, buf: &mut [u8]) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let len = buf.len() - 4;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message too large",
        ));
    }
    buf[..4].copy_from_slice(&(len as u32).to_le_bytes());
    writer.write_all(buf).await?;
    writer.flush().await
}

/// Writes one message.
pub async fn write<W, T>(writer: &mut W, message: &T) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut buf = Vec::new();
    write_with(writer, message, &mut buf).await
}

/// Writes one message, reusing `buf` for its storage.
pub async fn write_with<W, T>(writer: &mut W, message: &T, buf: &mut Vec<u8>) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    prepare(buf);
    serde_json::to_writer(&mut *buf, message)?;
    finish(writer, buf).await
}

/// Writes a [`Reply::Update`] for `previous` to `next` straight from the frames, without
/// building an owned update or cloning the rows it sends.
pub async fn write_update<W>(
    writer: &mut W,
    id: SessionId,
    previous: Option<&Frame>,
    next: &Frame,
    buf: &mut Vec<u8>,
) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    prepare(buf);
    let reply = ReplyRef::Update {
        id,
        update: UpdateRef::new(previous, next),
    };
    serde_json::to_writer(&mut *buf, &reply)?;
    finish(writer, buf).await
}

/// Reads one message. A clean end of stream is [`io::ErrorKind::UnexpectedEof`].
pub async fn read<R, T>(reader: &mut R) -> io::Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut buf = Vec::new();
    read_with(reader, &mut buf).await
}

/// Reads one message, reusing `buf` for its storage.
pub async fn read_with<R, T>(reader: &mut R, buf: &mut Vec<u8>) -> io::Result<T>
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
    buf.resize(len, 0);
    reader.read_exact(buf).await?;
    Ok(serde_json::from_slice(buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(col: usize, text: &str) -> Run {
        Run {
            col,
            width: text.chars().count(),
            text: text.into(),
            bg: Some(0x102030),
            ..Run::default()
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
    fn the_largest_image_fits_in_a_message() -> io::Result<()> {
        let reply = Reply::Image {
            id: SessionId(1),
            image_id: 7,
            data: Arc::new(ImageData {
                width: 2048,
                height: 2048,
                rgba: (0..16 << 20).map(|i: usize| (i % 251) as u8).collect(),
            }),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        runtime.block_on(async {
            let mut wire = Vec::new();
            write(&mut wire, &reply).await?;
            assert_eq!(read::<_, Reply>(&mut wire.as_slice()).await?, reply);
            Ok(())
        })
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

    #[test]
    fn borrowed_updates_keep_the_exact_wire_format() -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        runtime.block_on(async {
            let first = frame(&["a", "b", "c"]);
            let mut next = frame(&["a", "B", "c", "d"]);
            next.matches = Some((1, 1));
            next.highlights.push((0, 0, 1, true));
            next.error = Some("failed".into());
            next.ended = true;
            next.exit_code = Some(2);
            next.bracketed = true;
            next.application = true;
            next.cwd = Some("C:\\work".into());
            next.shell_pid = Some(9);
            next.command_running = true;
            next.full_screen = true;
            next.view = Some(View { top: 7, total: 11 });
            let mut buf = Vec::new();
            for (previous, next) in [(None, &first), (Some(&first), &next)] {
                let mut borrowed = Vec::new();
                write_update(&mut borrowed, SessionId(7), previous, next, &mut buf).await?;
                let reply = Reply::Update {
                    id: SessionId(7),
                    update: Update::between(previous, next),
                };
                let mut expected = Vec::new();
                write_with(&mut expected, &reply, &mut Vec::new()).await?;
                assert_eq!(borrowed, expected);
            }
            Ok(())
        })
    }

    #[test]
    fn buffered_reads_and_writes_reuse_their_storage() -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        runtime.block_on(async {
            let mut wire = Vec::new();
            let mut write_buf = Vec::new();
            write_with(&mut wire, &Request::List, &mut write_buf).await?;
            let pointer = write_buf.as_ptr();
            let capacity = write_buf.capacity();
            write_with(&mut wire, &Request::List, &mut write_buf).await?;
            assert_eq!(write_buf.as_ptr(), pointer);
            assert_eq!(write_buf.capacity(), capacity);

            let mut input = wire.as_slice();
            let mut read_buf = Vec::new();
            assert_eq!(
                read_with::<_, Request>(&mut input, &mut read_buf).await?,
                Request::List
            );
            let pointer = read_buf.as_ptr();
            let capacity = read_buf.capacity();
            assert_eq!(
                read_with::<_, Request>(&mut input, &mut read_buf).await?,
                Request::List
            );
            assert_eq!(read_buf.as_ptr(), pointer);
            assert_eq!(read_buf.capacity(), capacity);
            Ok(())
        })
    }

    #[test]
    fn applying_updates_keeps_previous_rows_and_ignores_out_of_range_indices() {
        let previous = frame(&["a", "b", "c"]);
        let update = Update {
            full: false,
            height: 2,
            rows: vec![
                (1, vec![run(0, "B")]),
                (0, vec![run(0, "A")]),
                (99, vec![run(0, "x")]),
            ],
            ..Update::default()
        };
        let applied = update.clone().apply(Some(&previous));
        assert_eq!(applied.rows.len(), 2);
        assert_eq!(applied.rows[0][0].text, "A");
        assert_eq!(applied.rows[1][0].text, "B");
        assert_eq!(update.apply_owned(Some(previous)), applied);
    }
}
