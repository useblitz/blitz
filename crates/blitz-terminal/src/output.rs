//! Streaming normalization of terminal output before it reaches the VT engine.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// Filters OSC 133 prompt markers in place.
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
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Ground,
    Escape,
    OscPrefix(Prefix),
    Osc,
    OscEscape,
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
    Sem,
}

impl Filter {
    /// Rewrites matching prompt markers in `bytes`. Sequences may span chunks because the
    /// parser state is kept between calls.
    pub fn apply(&mut self, bytes: &mut [u8]) {
        let mut at = 0;
        while at < bytes.len() {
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
                _ => {
                    self.byte(&mut bytes[at]);
                    at += 1;
                }
            }
        }
    }

    fn byte(&mut self, byte: &mut u8) {
        self.state = match (self.state, *byte) {
            (State::Ground, ESC) => State::Escape,
            (State::Ground, _) => State::Ground,
            (State::Escape, b']') => {
                self.vscode = false;
                State::OscPrefix(Prefix::Start)
            }
            (State::Escape, ESC) => State::Escape,
            (State::Escape, _) => State::Ground,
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
            (State::Osc, self::BEL) => State::Ground,
            (State::Osc, ESC) => State::OscEscape,
            (State::Osc, _) => State::Osc,
            (State::OscEscape, b'\\') => State::Ground,
            (State::OscEscape, b']') => State::OscPrefix(Prefix::Start),
            (State::OscEscape, ESC) => State::Escape,
            (State::OscEscape, _) => State::Ground,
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
            b"\x1b]133;P;k=i\x07\x1b]133;B\x07\x1b]2;133;A title\x07\x1b]133\x07\x1b]133;X\x07";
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
}
