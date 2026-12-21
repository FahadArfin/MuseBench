//! Conservative incremental PTY text decoder. This is not a terminal emulator.
//! Only complete, valid UTF-8 lines without controls are returned verbatim.
//! Rewritten or decorated lines are hidden rather than reconstructed.

use zeroize::Zeroize;
const MAX_CHUNK: usize = 64 * 1024;
const MAX_LINE: usize = 4096;
const MAX_RESULTS: usize = 256;
const HIDDEN: &str = "[line hidden]";

#[derive(Clone, Copy, PartialEq, Eq)]
enum State { Text, Escape, Csi, String, StringEscape }

pub(super) struct Decoder {
    state: State,
    line: Vec<u8>,
    hidden: bool,
    failed: bool,
    pending_cr: bool,
    progress: bool,
    progress_frames: u16,
    progress_width: usize,
    progress_sealed: bool,
    erase_candidate: bool,
    string_bytes: usize,
    string_bel: bool,
    style_candidate: bool,
    concealed: bool,
    csi: Vec<u8>,
}

impl Decoder {
    pub(super) fn new() -> Self {
        Self { state: State::Text, line: Vec::new(), hidden: false, failed: false, pending_cr: false, progress: false, progress_frames: 0, progress_width: 0, progress_sealed: false, erase_candidate: false, string_bytes: 0, string_bel: false, style_candidate: false, concealed: false, csi: Vec::new() }
    }

    /// The caller must apply its credential and prompt disclosure policy to this
    /// uncommitted text; later bytes may invalidate or rewrite it.
    pub(super) fn preview(&self) -> Option<&str> {
        if self.failed || self.hidden || self.concealed || self.pending_cr || self.progress || self.state != State::Text || self.line.is_empty() { return None; }
        std::str::from_utf8(&self.line).ok().filter(|s| safe_text(s))
    }

    /// Finalize only after confirmed EOF. A trailing CR or unfinished control
    /// sequence is never interpreted as ordinary visible text.
    pub(super) fn finish(&mut self) -> Result<Option<String>, ()> {
        if self.failed || self.state != State::Text { self.failed = true; return Err(()); }
        if self.line.is_empty() && !self.hidden && !self.pending_cr { return Ok(None); }
        if self.pending_cr {
            self.pending_cr = false;
            if !numeric_progress(&self.line) { self.hidden = true; }
        }
        Ok(self.push(b"\n")?.into_iter().next())
    }
    /// Reject oversized input and permanently fail closed if the output batch
    /// exceeds its bound. Callers must not display an incomplete line.
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, ()> {
        if self.failed || bytes.len() > MAX_CHUNK { self.failed = true; return Err(()); }
        let mut output = Vec::new();
        for &byte in bytes {
            if self.pending_cr {
                self.pending_cr = false;
                if byte != b'\n' {
                    // Accept only complete, unstyled numeric percentage frames.
                    // Never splice frames or reveal one before the line ends.
                    // A shorter replacement leaves terminal cells from its predecessor.
                    if self.hidden || !numeric_progress(&self.line) || self.line.len() < self.progress_width || self.progress_frames >= 256 {
                        self.hidden = true;
                    } else {
                        self.progress = true;
                        self.progress_frames += 1;
                        self.progress_width = self.line.len();
                        self.progress_sealed = false;
                        self.line.zeroize();
                    }
                }
            }
            if matches!(self.state, State::String | State::StringEscape) {
                self.string_bytes += 1;
                if self.string_bytes > MAX_LINE { self.failed = true; return Err(()); }
            }
            match self.state {
                State::Text => {
                    // An erase is accepted only at the end of a numeric frame.
                    // Anything except its terminator invalidates the whole line.
                    if self.progress_sealed && !matches!(byte, b'\r' | b'\n') { self.hidden = true; }
                    if self.concealed && !matches!(byte, b'\x1b' | b'\r' | b'\n') { self.hidden = true; }
                    match byte {
                    b'\x1b' => {
                        self.style_candidate = !self.hidden && !self.progress && self.line.is_empty();
                        self.erase_candidate = !self.hidden && self.progress && numeric_progress(&self.line);
                        self.state = State::Escape;
                    }
                    b'\r' => { self.pending_cr = true; }
                    b'\n' => {
                        if output.len() == MAX_RESULTS { self.failed = true; return Err(()); }
                        let text = std::str::from_utf8(&self.line).ok()
                            .filter(|s| !s.chars().any(|c| c.is_control() || matches!(c,
                                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}')));
                        output.push(if self.hidden || (self.progress && (!numeric_progress(&self.line) || self.line.len() < self.progress_width)) { HIDDEN.to_owned() } else {
                            text.unwrap_or(HIDDEN).to_owned()
                        });
                        self.line.zeroize(); self.hidden = false; self.progress = false; self.progress_frames = 0; self.progress_width = 0; self.progress_sealed = false; self.erase_candidate = false;
                    }
                    0..=31 | 127 => { self.hidden = true; }
                    _ => {
                        if self.line.len() == MAX_LINE { self.hidden = true; }
                        else if !self.hidden { self.line.push(byte); }
                    }
                    }
                },
                State::Escape => match byte {
                    b'[' => { self.csi.zeroize(); self.state = State::Csi; },
                    b']' | b'P' | b'X' | b'^' | b'_' => { self.hidden = true; self.style_candidate = false; self.string_bytes = 0; self.string_bel = byte == b']'; self.state = State::String; },
                    // Unknown escapes fail closed until the next line.
                    b'\r' => { self.pending_cr = true; }
                    b'\n' => { self.state = State::Text; self.line.zeroize();
                        if output.len() == MAX_RESULTS { self.failed = true; return Err(()); }
                        output.push(HIDDEN.to_owned()); self.hidden = false; self.progress = false; self.progress_frames = 0; self.progress_width = 0; self.progress_sealed = false; self.erase_candidate = false; }
                    _ => { self.hidden = true; self.style_candidate = false; self.state = State::Text; },
                },
                State::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        if byte == b'm' {
                            // A conceal setting survives line breaks. Reject ambiguous
                            // SGR entirely rather than risk releasing concealed output.
                            let was_concealed = self.concealed;
                            self.concealed = match sgr_concealed(&self.csi, self.concealed) {
                                Some(value) => value,
                                None => { self.failed = true; return Err(()); }
                            };
                            if was_concealed || self.concealed { self.hidden = true; }
                        }
                        let allowed = match byte {
                            b'm' => true,
                            // Bracketed-paste mode reports are display metadata only.
                            // This does not authorize paste or emit paste delimiters.
                            b'l' | b'h' => matches!(self.csi.as_slice(), b"?9001" | b"?1004" | b"?25" | b"?2004"),
                            _ => false,
                        };
                        let erase = byte == b'K' && self.erase_candidate
                            && matches!(self.csi.as_slice(), b"" | b"0");
                        if erase {
                            // CSI K/0K erases from the cursor to end of line,
                            // eliminating the older frame's residual suffix.
                            self.progress_width = self.line.len();
                            self.progress_sealed = true;
                        } else if !allowed || !(self.style_candidate
                            // SGR changes only the style of subsequent cells.
                            // Its parser separately tracks concealment; rewritten
                            // progress and any already-hidden line remain hidden.
                            || (byte == b'm' && !self.hidden && !self.progress && !self.progress_sealed)) {
                            self.hidden = true;
                        }
                        self.style_candidate = false; self.erase_candidate = false; self.state = State::Text;
                    } else if !(0x20..=0x3f).contains(&byte) { self.failed = true; return Err(()); }
                    else if self.csi.len() < 32 { self.csi.push(byte); }
                    else { self.failed = true; return Err(()); }
                }
                State::String => match byte {
                    7 if self.string_bel => self.state = State::Text,
                    27 => self.state = State::StringEscape,
                    _ => {}
                },
                State::StringEscape => {
                    self.state = if byte == b'\\' { State::Text } else if byte == 27 { State::StringEscape } else { State::String };
                }
            }
            if self.hidden { self.line.zeroize(); }
        }
        Ok(output)
    }
}

// Parse SGR parameters without treating palette indexes or RGB components as
// independent commands. Unsupported or ambiguous color syntax fails closed.
fn sgr_concealed(bytes: &[u8], mut concealed: bool) -> Option<bool> {
    if !bytes.iter().all(|b| b.is_ascii_digit() || matches!(*b, b';' | b':')) { return None; }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut params = text.split(';');
    while let Some(part) = params.next() {
        if part.contains(':') {
            // Colon subparameters stay inside a single SGR parameter. Never
            // interpret component values as reset or concealment commands.
            let mut fields = part.split(':');
            if !matches!(fields.next()?.parse::<u16>().ok()?, 38 | 48 | 58) { return None; }
            match fields.next()? {
                "5" => { fields.next()?.parse::<u8>().ok()?; }
                "2" => {
                    let first = fields.next()?;
                    let second = fields.next()?;
                    let third = fields.next()?;
                    if let Some(last) = fields.next() {
                        if !matches!(first, "" | "0") { return None; }
                        last.parse::<u8>().ok()?;
                    } else {
                        first.parse::<u8>().ok()?;
                    }
                    second.parse::<u8>().ok()?;
                    third.parse::<u8>().ok()?;
                }
                _ => return None,
            }
            if fields.next().is_some() { return None; }
            continue;
        }
        let code: u16 = if part.is_empty() { 0 } else { part.parse().ok()? };
        match code {
            0 | 28 => concealed = false,
            8 => concealed = true,
            38 | 48 | 58 => {
                let components = match params.next()?.parse::<u8>().ok()? {
                    5 => 1,
                    2 => 3,
                    _ => return None,
                };
                for _ in 0..components {
                    params.next()?.parse::<u8>().ok()?;
                }
            }
            _ => {}
        }
    }
    Some(concealed)
}

// Restrict replacement frames to unambiguous 0–100 percentages. The
// existing downstream credential filter still applies to every displayed line.
fn numeric_progress(frame: &[u8]) -> bool {
    let frame = frame.strip_suffix(b"%").unwrap_or(&[]);
    !frame.is_empty() && frame.len() <= 3 && frame.iter().all(u8::is_ascii_digit)
        && frame.iter().fold(0u16, |n, byte| n * 10 + u16::from(*byte - b'0')) <= 100
}

fn safe_text(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || matches!(c, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}'))
}
impl Drop for Decoder { fn drop(&mut self) { self.csi.zeroize(); self.line.zeroize(); } }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concealed_sgr_never_exposes_text_or_preview_across_lines() {
        for input in [&b"\x1b[8msecret\nmore\n\x1b[28mvisible\n"[..],
            &b"\x1b[8msecret\n\x1b[0mvisible\n"[..]] {
            for split in 0..=input.len() {
                let mut decoder = Decoder::new();
                let mut lines = decoder.push(&input[..split]).unwrap();
                if input[..split].ends_with(b"secret") { assert!(decoder.preview().is_none()); }
                lines.extend(decoder.push(&input[split..]).unwrap());
                assert!(lines.iter().all(|line| !line.contains("secret") && !line.contains("more")), "split {split}");
            }
        }
        for input in [&b"\x1b[38;5;8mvisible\n"[..], &b"\x1b[48;2;8;0;8mvisible\n"[..]] {
            let mut decoder = Decoder::new();
            assert_eq!(decoder.push(input).unwrap(), ["visible"]);
        }
        let mut decoder = Decoder::new();
        assert_eq!(decoder.push(b"\x1b[8msecret\n\x1b[28mhidden-line\nvisible\n").unwrap(), [HIDDEN, HIDDEN, "visible"]);
        let mut decoder = Decoder::new();
        assert!(decoder.push(b"\x1b[38;2;8msecret\n").is_err());
    }
    #[test]
    fn colon_extended_colors_are_bounded_and_preserve_concealment() {
        for input in [&b"\x1b[38:2::8:0:8mvisible\n"[..],
            &b"\x1b[48:5:8mvisible\n"[..], &b"\x1b[58:2:0:8:8:8mvisible\n"[..]] {
            for split in 0..=input.len() {
                let mut d = Decoder::new();
                let mut lines = d.push(&input[..split]).unwrap();
                lines.extend(d.push(&input[split..]).unwrap());
                assert_eq!(lines, ["visible"], "split {split}");
            }
        }
        let mut d = Decoder::new();
        assert!(d.push(b"\x1b[8;38:5:8msecret").unwrap().is_empty());
        assert!(d.preview().is_none());
        assert_eq!(d.push(b"\nmore\n").unwrap(), [HIDDEN, HIDDEN]);
        for input in [&b"\x1b[38:2:1:2msecret"[..], &b"\x1b[38:5:256msecret"[..],
            &b"\x1b[38:2:3:1:2:3msecret"[..], &b"\x1b[4:3msecret"[..]] {
            let mut d = Decoder::new();
            assert!(d.push(input).is_err());
            assert!(d.preview().is_none());
        }
    }
    #[test]
    fn utf8_is_incremental_and_incomplete_is_not_released() {
        let mut d = Decoder::new();
        assert!(d.push(&[0xc3]).unwrap().is_empty());
        assert_eq!(d.push(&[0xa9, b'\n']).unwrap(), ["é"]);
        assert_eq!(d.push(&[0xff, b'\n']).unwrap(), [HIDDEN]);
    }
    #[test]
    fn controls_and_split_escape_strings_hide_whole_lines() {
        let mut d = Decoder::new();
        assert!(d.push(b"one\x1b]secret\n").unwrap().is_empty());
        assert_eq!(d.push(b"more\x1b\\end\nnormal\n").unwrap(), [HIDDEN, "normal"]);
        assert_eq!(d.push(b"old\rnew\nx\x08y\n").unwrap(), [HIDDEN, HIDDEN]);
        assert!(d.push(b"\x1b[").unwrap().is_empty());
        assert_eq!(d.push(b"31mred\n").unwrap(), ["red"]);
    }
    #[test]
    fn crlf_and_unicode_controls() {
        let mut d = Decoder::new();
        assert!(d.push(b"ordinary\r").unwrap().is_empty());
        assert_eq!(d.push(b"\n").unwrap(), ["ordinary"]);
        assert_eq!(d.push(b"old\rnew\n").unwrap(), [HIDDEN]);
        assert_eq!(d.push("bad\u{202e}text\n".as_bytes()).unwrap(), [HIDDEN]);
        assert_eq!(d.push("bad\u{200b}text\n".as_bytes()).unwrap(), [HIDDEN]);
        for control in ['\u{00ad}', '\u{034f}', '\u{180e}'] {
            let line = format!("prefix{control}suffix\n");
            for split in 0..=line.len() {
                let mut d = Decoder::new();
                let mut rows = d.push(&line.as_bytes()[..split]).unwrap();
                rows.extend(d.push(&line.as_bytes()[split..]).unwrap());
                assert_eq!(rows, [HIDDEN], "split {split}");
            }
        }
    }
    #[test]
    fn control_string_limit_and_repeated_escape() {
        let mut d = Decoder::new();
        assert!(d.push(b"\x1b]secret\x1b\x1b").unwrap().is_empty());
        assert_eq!(d.push(b"\\\nok\n").unwrap(), [HIDDEN, "ok"]);
        assert!(d.push(b"\x1bP").unwrap().is_empty());
        assert!(d.push(&vec![b'x'; MAX_LINE]).unwrap().is_empty());
        assert!(d.push(b"x").is_err());
        assert!(d.push(b"\x1b\\ok\n").is_err());
    }
    #[test]
    fn preview_and_leading_style_are_conservative() {
        let mut d = Decoder::new();
        assert!(d.push(b"\x1b[0").unwrap().is_empty());
        assert!(d.preview().is_none());
        assert!(d.push(b"mContinue? ").unwrap().is_empty());
        assert_eq!(d.preview(), Some("Continue? "));
        assert!(d.push(b"\r").unwrap().is_empty());
        assert!(d.preview().is_none());
        assert_eq!(d.push(b"other\n").unwrap(), [HIDDEN]);
        assert_eq!(d.push(b"x\x1b[31mred\n").unwrap(), ["xred"]);
    }
    #[test]
    fn inline_sgr_preserves_text_without_releasing_hidden_frames() {
        let input = b"status: \x1b[31mfailed\x1b[0m now\r\n";
        for split in 0..=input.len() {
            let mut d = Decoder::new();
            let mut lines = d.push(&input[..split]).unwrap();
            lines.extend(d.push(&input[split..]).unwrap());
            assert_eq!(lines, ["status: failed now"], "split {split}");
        }
        for input in [&b"prefix\x1b[8msecret\n"[..],
            &b"prefix\x1b[2Jsecret\n"[..], &b"10%\r20\x1b[31m%\n"[..]] {
            for split in 0..=input.len() {
                let mut d = Decoder::new();
                let mut lines = d.push(&input[..split]).unwrap();
                lines.extend(d.push(&input[split..]).unwrap());
                assert_eq!(lines, [HIDDEN], "split {split}");
            }
        }
    }
    #[test]
    fn fragmented_conpty_startup_and_final_modes() {
        let bytes = b"\x1b[?9001h\x1b[?1004h\x1b[0mhello\r\n\x1b[?25h";
        for split in 0..=bytes.len() {
            let mut d = Decoder::new();
            let mut lines = d.push(&bytes[..split]).unwrap();
            lines.extend(d.push(&bytes[split..]).unwrap());
            assert_eq!(lines, ["hello"], "split {split}");
            assert_eq!(d.finish().unwrap(), None, "split {split}");
        }
    }
    #[test]
    fn fragmented_hostile_controls_remain_hidden() {
        for bytes in [&b"\x1b[2Jsecret\n"[..], &b"prefix\x1b[?25lsecret\n"[..],
            &b"\x1b]title\x1b\\secret\n"[..]] {
            for split in 0..=bytes.len() {
                let mut d = Decoder::new();
                let mut lines = d.push(&bytes[..split]).unwrap();
                lines.extend(d.push(&bytes[split..]).unwrap());
                assert_eq!(lines, [HIDDEN], "split {split}");
            }
        }
    }    #[::core::prelude::v1::test]
    fn split_bracketed_paste_mode_is_metadata_only() {
        let benign = b"\x1b[?2004hready\r\n\x1b[?2004l";
        for split in 0..=benign.len() {
            let mut d = Decoder::new();
            let mut lines = d.push(&benign[..split]).unwrap();
            lines.extend(d.push(&benign[split..]).unwrap());
            assert_eq!(lines, ["ready"], "split {split}");
            assert_eq!(d.finish().unwrap(), None);
        }
        // A mode change after text or injected paste delimiters do not become
        // visible text or permit multi-line input.
        for bytes in [&b"text\x1b[?2004hmore\n"[..], &b"\x1b[200~payload\n"[..], &b"\x1b[201~payload\n"[..], &b"\x1b[?2004;25hpayload\n"[..]] {
            for split in 0..=bytes.len() {
                let mut d = Decoder::new();
                let mut lines = d.push(&bytes[..split]).unwrap();
                lines.extend(d.push(&bytes[split..]).unwrap());
                assert_eq!(lines, [HIDDEN], "split {split}");
            }
        }
    }
    #[::core::prelude::v1::test]
    fn numeric_progress_is_last_complete_frame_only() {
        for input in [&b"0%\r50%\r100%\n"[..], &b"0%\r50%\r100%\r\n"[..]] {
            for split in 0..=input.len() {
                let mut d = Decoder::new();
                let mut rows = d.push(&input[..split]).unwrap();
                rows.extend(d.push(&input[split..]).unwrap());
                assert_eq!(rows, ["100%"], "split {split}");
            }
        }
        let mut d = Decoder::new();
        assert!(d.push(b"1%\r2%").unwrap().is_empty());
        assert!(d.preview().is_none());
        assert_eq!(d.finish().unwrap().as_deref(), Some("2%"));
        let mut d = Decoder::new();
        assert!(d.push(b"10%\r").unwrap().is_empty());
        assert_eq!(d.finish().unwrap().as_deref(), Some("10%"));
    }
    #[test]
    fn shorter_progress_replacement_hides_residual_terminal_cells() {
        for input in [&b"100%\r1%\n"[..], &b"100%\r1%\r20%\n"[..],
            &b"10%\r9%\r\n"[..]] {
            for split in 0..=input.len() {
                let mut decoder = Decoder::new();
                let mut rows = decoder.push(&input[..split]).unwrap();
                rows.extend(decoder.push(&input[split..]).unwrap());
                assert_eq!(rows, [HIDDEN], "split {split}");
                assert_eq!(decoder.finish().unwrap(), None);
            }
        }
        let mut decoder = Decoder::new();
        assert!(decoder.push(b"100%\r1%").unwrap().is_empty());
        assert_eq!(decoder.finish().unwrap().as_deref(), Some(HIDDEN));
        assert_eq!(decoder.push(b"1%\r10%\r100%\n").unwrap(), ["100%"]);
    }
    #[test]
    fn erased_numeric_progress_is_complete_and_fragment_safe() {
        for input in [&b"100%\r1%\x1b[K\n"[..], &b"100%\r1%\x1b[0K\r\n"[..],
            &b"100%\r1%\x1b[K\r2%\n"[..]] {
            for split in 0..=input.len() {
                let mut decoder = Decoder::new();
                let mut rows = decoder.push(&input[..split]).unwrap();
                if input[..split].contains(&b'\r') { assert!(decoder.preview().is_none()); }
                rows.extend(decoder.push(&input[split..]).unwrap());
                let expected = if input.ends_with(b"2%\n") { "2%" } else { "1%" };
                assert_eq!(rows, [expected], "split {split}");
                assert_eq!(decoder.finish().unwrap(), None);
            }
        }
        let mut decoder = Decoder::new();
        assert!(decoder.push(b"100%\r1%\x1b[0K").unwrap().is_empty());
        assert!(decoder.preview().is_none());
        assert_eq!(decoder.finish().unwrap().as_deref(), Some("1%"));
    }
    #[test]
    fn erased_progress_rejects_unreviewed_controls_and_unsafe_frames() {
        for input in [&b"secret\r1%\x1b[K\n"[..], &b"100%\rsecret\x1b[K\n"[..],
            &b"100%\r1%\x1b[2K\n"[..], &b"100%\r1%\x1b[Kextra\n"[..],
            &b"100%\r1%\x1b[K\x1b[K\n"[..], &b"1%\x1b[K\n"[..]] {
            for split in 0..=input.len() {
                let mut decoder = Decoder::new();
                let mut rows = decoder.push(&input[..split]).unwrap();
                rows.extend(decoder.push(&input[split..]).unwrap());
                assert_eq!(rows, [HIDDEN], "split {split}");
            }
        }
    }
    #[::core::prelude::v1::test]
    fn progress_rejects_other_frames_and_controls() {
        for input in [&b"secret\r50%\n"[..], &b"0%\rsecret\n"[..], &b"101%\r50%\n"[..],
            &b"0%\r50\x1b[0m%\n"[..], &b"0%\r2\x088%\n"[..]] {
            let mut d = Decoder::new();
            assert_eq!(d.push(input).unwrap(), [HIDDEN]);
        }
        let mut d = Decoder::new();
        let input = format!("{}50%\n", "1%\r".repeat(257));
        assert_eq!(d.push(input.as_bytes()).unwrap(), [HIDDEN]);
    }
    #[::core::prelude::v1::test]
    fn progress_fragmentation_never_reveals_discarded_or_unsafe_frames() {
        for input in [&b"sec\rret\r50%\n"[..], &b"0%\r50%\rsecret\n"[..],
            &b"0%\r\x1b[0m50%\n"[..], &b"0%\r\xff\n"[..]] {
            for split in 0..=input.len() {
                let mut d = Decoder::new();
                let mut rows = d.push(&input[..split]).unwrap();
                rows.extend(d.push(&input[split..]).unwrap());
                assert_eq!(rows, [HIDDEN], "split {split}");
                assert_eq!(d.finish().unwrap(), None);
            }
        }
        let mut d = Decoder::new();
        assert!(d.push(b"10%\r20%").unwrap().is_empty());
        assert!(d.preview().is_none());
        assert_eq!(d.push(b"\rwrong\nnormal\n").unwrap(), [HIDDEN, "normal"]);
        assert!(d.preview().is_none());
        assert_eq!(d.push(b"30%\r40%\n").unwrap(), ["40%"]);
    }
    #[test]
    fn limits_fail_closed() {
        let mut d = Decoder::new();
        assert_eq!(d.push(&vec![b'a'; MAX_LINE + 1]).unwrap(), Vec::<String>::new());
        assert_eq!(d.push(b"\n").unwrap(), [HIDDEN]);
        assert!(d.push(&vec![b'\n'; MAX_RESULTS + 1]).is_err());
        assert!(d.push(b"ok\n").is_err());
    }
}