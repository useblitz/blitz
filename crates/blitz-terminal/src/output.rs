//! Streaming normalization of terminal output before it reaches the VT engine.

use crate::graphics::MAX_ENCODED_BYTES;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// CAN and SUB abort a control sequence.
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Side-channel events extracted from the raw PTY stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StreamEvent {
    /// An OSC 52 clipboard read query (`ESC ] 52 ; <sel> ; ? BEL|ST`).
    ClipboardRead { selection: String },
    /// An iTerm2 inline image payload (the body after `OSC 1337 ; File=`).
    Iterm2Image { body: Vec<u8> },
    /// A Sixel DCS: its parameters before `q`, and the body after it and before `ST`.
    SixelImage { params: Vec<u8>, body: Vec<u8> },
}

/// Filters OSC 133 prompt markers in place and captures OSC 52 reads, OSC 1337 inline images,
/// and Sixel DCS streams.
///
/// Shells such as Nushell redraw their prompt on every keystroke and start each redraw with
/// `OSC 133 ; A`. Ghostty treats `A` as "fresh line, then new prompt": if the cursor is not in
/// the first column, it emits a carriage return and line feed. On the bottom row that scrolls
/// the screen, so each keystroke pushes a line into scrollback. Common terminals such as
/// Windows Terminal only mark the prompt and leave the cursor alone. Rewrite `A` and its alias
/// `N` to `P`, Ghostty's prompt mark at the current cursor, which keeps prompt tracking without
/// moving the cursor.
#[derive(Default)]
pub(crate) struct Filter {
    state: State,
    pub running: bool,
    vscode: bool,
    capture: Vec<u8>,
    /// The parameters of the DCS being read.
    params: Vec<u8>,
    /// Sequences completed by the last [`Filter::apply`], each with the offset just past its
    /// end, so the caller can handle them at the right point in the stream.
    events: Vec<(usize, StreamEvent)>,
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Ground,
    Escape,
    OscPrefix(Prefix),
    Osc,
    OscEscape,
    Osc52Capture,
    Osc52Escape,
    Osc1337Capture,
    Osc1337Escape,
    DcsParams,
    DcsSixel,
    DcsSixelEscape,
    DcsIgnore,
    DcsIgnoreEscape,
}

#[derive(Clone, Copy, Default)]
enum Prefix {
    #[default]
    Start,
    Six,
    SixtyThree,
    One,
    Thirteen,
    OneThree,
    OneThreeThree,
    Five,
    FiftyTwo,
    Sem,
}

impl Filter {
    /// Rewrites matching prompt markers in `bytes` and records any side-channel events.
    /// Sequences may span chunks because the parser state is kept between calls.
    pub fn apply(&mut self, bytes: &mut [u8]) {
        let mut at = 0;
        while at < bytes.len() {
            let before = self.events.len();
            match self.state {
                // Plain text and OSC payloads only care about a few delimiter bytes. Skip them
                // in slices instead of running the full state match on every byte.
                State::Ground => {
                    let Some(offset) = bytes[at..].iter().position(|&byte| byte == ESC) else {
                        return;
                    };
                    at += offset;
                    self.state = State::Escape;
                    at += 1;
                }
                State::Osc => {
                    let Some(offset) = bytes[at..]
                        .iter()
                        .position(|&byte| byte == BEL || byte == ESC)
                    else {
                        return;
                    };
                    at += offset;
                    self.state = if bytes[at] == BEL {
                        State::Ground
                    } else {
                        State::OscEscape
                    };
                    at += 1;
                }
                // Image payloads run to megabytes. Append them a slice at a time.
                State::Osc1337Capture | State::DcsSixel => {
                    let run = bytes[at..]
                        .iter()
                        .position(|&byte| matches!(byte, ESC | BEL | CAN | SUB))
                        .unwrap_or(bytes.len() - at);
                    if run > 0 && self.capture.len() + run <= MAX_ENCODED_BYTES {
                        self.capture.extend_from_slice(&bytes[at..at + run]);
                        at += run;
                    } else {
                        self.byte(&mut bytes[at]);
                        at += 1;
                    }
                }
                _ => {
                    self.byte(&mut bytes[at]);
                    at += 1;
                }
            }
            for event in &mut self.events[before..] {
                event.0 = at;
            }
        }
    }

    pub fn take_events(&mut self) -> Vec<(usize, StreamEvent)> {
        std::mem::take(&mut self.events)
    }

    /// Queues an event. [`Filter::apply`] fills in where its sequence ends.
    fn emit(&mut self, event: StreamEvent) {
        self.events.push((0, event));
    }

    fn finish_osc52(&mut self) {
        if let Some(sep) = self.capture.iter().position(|&b| b == b';') {
            let sel = &self.capture[..sep];
            let data = &self.capture[sep + 1..];
            if data.trim_ascii() == b"?" && sel.len() <= 16 {
                let selection = String::from_utf8_lossy(sel).into_owned();
                self.emit(StreamEvent::ClipboardRead { selection });
            }
        }
        self.capture.clear();
    }

    fn finish_osc1337(&mut self) {
        if let Some(body) = self.capture.strip_prefix(b"File=") {
            let body = body.to_vec();
            self.emit(StreamEvent::Iterm2Image { body });
        }
        // An image buffer is not worth keeping between sequences.
        self.capture = Vec::new();
    }

    fn finish_sixel(&mut self) {
        if !self.capture.is_empty() {
            let body = std::mem::take(&mut self.capture);
            let params = std::mem::take(&mut self.params);
            self.emit(StreamEvent::SixelImage { params, body });
        }
    }

    fn push_capture(&mut self, byte: u8, limit: usize) {
        if self.capture.len() < limit {
            self.capture.push(byte);
        } else {
            // Exceeded limit: drop capture and stop buffering this sequence.
            self.capture = Vec::new();
            self.state = match self.state {
                State::DcsSixel => State::DcsIgnore,
                _ => State::Osc,
            };
        }
    }

    /// An escape inside a string sequence that is not its terminator ends the string and
    /// starts a new sequence, as the VT engine reads it.
    fn restart(&mut self, byte: &mut u8) -> State {
        self.capture = Vec::new();
        self.state = State::Escape;
        self.byte(byte);
        self.state
    }
    fn byte(&mut self, byte: &mut u8) {
        self.state = match (self.state, *byte) {
            (State::Ground, ESC) => State::Escape,
            (State::Ground, _) => State::Ground,
            (State::Escape, b']') => {
                self.vscode = false;
                State::OscPrefix(Prefix::Start)
            }
            (State::Escape, b'P') => {
                self.params.clear();
                State::DcsParams
            }
            (State::Escape, ESC) => State::Escape,
            (State::Escape, _) => State::Ground,

            // OSC prefixes: 133, 633, 52, 1337.
            (State::OscPrefix(Prefix::Start), b'6') => {
                self.vscode = true;
                State::OscPrefix(Prefix::Six)
            }
            (State::OscPrefix(Prefix::Six), b'3') => State::OscPrefix(Prefix::SixtyThree),
            (State::OscPrefix(Prefix::SixtyThree), b'3') => State::OscPrefix(Prefix::OneThree),
            (State::OscPrefix(Prefix::Start), b'1') => State::OscPrefix(Prefix::One),
            (State::OscPrefix(Prefix::One), b'3') => State::OscPrefix(Prefix::Thirteen),
            (State::OscPrefix(Prefix::Thirteen), b'3') => State::OscPrefix(Prefix::OneThree),
            (State::OscPrefix(Prefix::OneThree), b';') => State::OscPrefix(Prefix::Sem),
            (State::OscPrefix(Prefix::OneThree), b'7') => State::OscPrefix(Prefix::OneThreeThree),
            (State::OscPrefix(Prefix::OneThreeThree), b';') => {
                self.capture.clear();
                State::Osc1337Capture
            }
            (State::OscPrefix(Prefix::Start), b'5') => State::OscPrefix(Prefix::Five),
            (State::OscPrefix(Prefix::Five), b'2') => State::OscPrefix(Prefix::FiftyTwo),
            (State::OscPrefix(Prefix::FiftyTwo), b';') => {
                self.capture.clear();
                State::Osc52Capture
            }
            (State::OscPrefix(Prefix::Sem), b'A' | b'N') => {
                self.running = false;
                if !self.vscode {
                    *byte = b'P';
                }
                State::Osc
            }
            (State::OscPrefix(Prefix::Sem), code @ (b'C' | b'D' | b'B')) => {
                self.running = code == b'C';
                State::Osc
            }
            (State::OscPrefix(_), self::BEL) => State::Ground,
            (State::OscPrefix(_), ESC) => State::OscEscape,
            (State::OscPrefix(_), _) => State::Osc,

            // Generic OSC body.
            (State::Osc, self::BEL) => State::Ground,
            (State::Osc, ESC) => State::OscEscape,
            (State::Osc, _) => State::Osc,
            (State::OscEscape, b'\\') => State::Ground,
            (State::OscEscape, b']') => State::OscPrefix(Prefix::Start),
            (State::OscEscape, b'P') => {
                self.params.clear();
                State::DcsParams
            }
            (State::OscEscape, ESC) => State::Escape,
            (State::OscEscape, _) => State::Ground,

            // OSC 52 capture for read queries.
            (State::Osc52Capture, self::BEL) => {
                self.finish_osc52();
                State::Ground
            }
            (State::Osc52Capture, ESC) => State::Osc52Escape,
            (State::Osc52Capture | State::Osc1337Capture | State::DcsSixel, CAN | SUB)
            | (State::DcsParams | State::DcsIgnore, CAN | SUB) => {
                self.capture = Vec::new();
                State::Ground
            }
            (State::Osc52Capture, b) => {
                self.push_capture(b, 64);
                self.state
            }
            (State::Osc52Escape, b'\\') => {
                self.finish_osc52();
                State::Ground
            }
            (State::Osc52Escape, _) => self.restart(byte),

            // OSC 1337 capture for iTerm2 inline images.
            (State::Osc1337Capture, self::BEL) => {
                self.finish_osc1337();
                State::Ground
            }
            (State::Osc1337Capture, ESC) => State::Osc1337Escape,
            (State::Osc1337Capture, b) => {
                self.push_capture(b, MAX_ENCODED_BYTES);
                self.state
            }
            (State::Osc1337Escape, b'\\') => {
                self.finish_osc1337();
                State::Ground
            }
            (State::Osc1337Escape, _) => self.restart(byte),

            // DCS parameter bytes before final byte. `q` starts a Sixel stream.
            (State::DcsParams, b'0'..=b'9' | b';') => {
                // Sixel takes three short numbers.
                if self.params.len() < 32 {
                    self.params.push(*byte);
                }
                State::DcsParams
            }
            (State::DcsParams, b'q') => {
                self.capture.clear();
                State::DcsSixel
            }
            (State::DcsParams, ESC) => State::DcsIgnoreEscape,
            (State::DcsParams, _) => State::DcsIgnore,

            // Sixel data stream until ST (ESC \).
            (State::DcsSixel, ESC) => State::DcsSixelEscape,
            (State::DcsSixel, b) => {
                self.push_capture(b, MAX_ENCODED_BYTES);
                self.state
            }
            (State::DcsSixelEscape, b'\\') => {
                self.finish_sixel();
                State::Ground
            }
            (State::DcsSixelEscape, _) => self.restart(byte),

            // Non-Sixel DCS stream skipped until ST.
            (State::DcsIgnore, ESC) => State::DcsIgnoreEscape,
            (State::DcsIgnore, _) => State::DcsIgnore,
            (State::DcsIgnoreEscape, b'\\') => State::Ground,
            (State::DcsIgnoreEscape, _) => self.restart(byte),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_command_markers_across_reads() {
        for code in ["133", "633"] {
            let mut parser = Filter::default();
            for byte in format!("\x1b]{code};C\x07").bytes() {
                parser.apply(&mut [byte]);
            }
            assert!(parser.running);
            parser.apply(&mut format!("\x1b]{code};D;1\x1b\\").into_bytes());
            assert!(!parser.running);
        }
    }

    fn filtered(input: &[u8]) -> Vec<u8> {
        let mut filter = Filter::default();
        let mut bytes = input.to_vec();
        filter.apply(&mut bytes);
        bytes
    }

    #[test]
    fn rewrites_prompt_start_without_moving_the_cursor() {
        let input = b"\x1b]133;A;k=i;click_events=1\x1b\\after\x07\x1b]133;N\x07";
        let expected = b"\x1b]133;P;k=i;click_events=1\x1b\\after\x07\x1b]133;P\x07";
        assert_eq!(filtered(input), expected);
    }

    #[test]
    fn leaves_other_sequences_alone() {
        let input =
            b"\x1b]133;P;k=i\x07\x1b]133;B\x07\x1b]2;133;A title\x07\x1b]133\x07\x1b]633;A\x07";
        assert_eq!(filtered(input), input);
    }

    #[test]
    fn state_survives_every_split_point() {
        let input = b"pre\x1b]133;A;k=i\x1b\\mid\x1b]133;N\x07post";
        let expected = b"pre\x1b]133;P;k=i\x1b\\mid\x1b]133;P\x07post";
        for split in 0..=input.len() {
            let mut filter = Filter::default();
            let mut bytes = input.to_vec();
            let (left, right) = bytes.split_at_mut(split);
            filter.apply(left);
            filter.apply(right);
            assert_eq!(bytes, expected, "split at {split}");
        }
    }

    #[test]
    fn aborted_prefixes_do_not_rewrite_later_bytes() {
        let input = b"\x1b]133;X\x1b]133;A\x07\x1b]33;A\x07\x1b]1133;A\x07\x1b[?2026h";
        let expected = b"\x1b]133;X\x1b]133;P\x07\x1b]33;A\x07\x1b]1133;A\x07\x1b[?2026h";
        assert_eq!(filtered(input), expected);
    }

    #[test]
    fn a_truncated_string_sequence_does_not_swallow_what_follows() {
        for start in [
            &b"\x1bPq??"[..],
            b"\x1bP$q",
            b"\x1b]1337;File=inline=1:AA",
            b"\x1b]52;c;",
        ] {
            for end in [&b""[..], b"\x18"] {
                let input = [start, end, b"\x1b]133;A\x07"].concat();
                let expected = [start, end, b"\x1b]133;P\x07"].concat();
                assert_eq!(filtered(&input), expected, "{}", input.escape_ascii());
            }
        }
    }

    fn events(filter: &mut Filter) -> Vec<(usize, StreamEvent)> {
        filter.take_events()
    }

    #[test]
    fn captures_osc52_read_query_and_ignores_writes() {
        let mut filter = Filter::default();
        filter.apply(&mut b"\x1b]52;c;".to_vec());
        filter.apply(&mut b"?\x07".to_vec());
        assert_eq!(
            events(&mut filter),
            vec![(
                2,
                StreamEvent::ClipboardRead {
                    selection: "c".into()
                }
            )]
        );

        filter.apply(&mut b"\x1b]52;c;aGVsbG8=\x07".to_vec());
        assert!(events(&mut filter).is_empty());
    }

    #[test]
    fn captures_image_payloads_and_where_they_end() {
        let sixel: &[u8] = b"ab\x1bP0;1q#1;2;100;0;0@\x1b\\";
        let iterm: &[u8] = b"\x1b]1337;File=inline=1:AAAA\x07";
        let input = [sixel, iterm, b"cd"].concat();
        let expected = vec![
            StreamEvent::SixelImage {
                params: b"0;1".to_vec(),
                body: b"#1;2;100;0;0@".to_vec(),
            },
            StreamEvent::Iterm2Image {
                body: b"inline=1:AAAA".to_vec(),
            },
        ];
        for split in 0..=input.len() {
            let mut filter = Filter::default();
            let mut bytes = input.clone();
            let (left, right) = bytes.split_at_mut(split);
            let mut seen = Vec::new();
            let mut ends = Vec::new();
            for (start, chunk) in [(0, left), (split, right)] {
                filter.apply(chunk);
                for (end, event) in filter.take_events() {
                    ends.push(start + end);
                    seen.push(event);
                }
            }
            assert_eq!(seen, expected, "split at {split}");
            assert_eq!(
                ends,
                [sixel.len(), sixel.len() + iterm.len()],
                "split at {split}"
            );
        }
    }
}
