//! Detect line endings and a leading BOM, then split into LF display lines.

/// How the bytes on disk separate lines.
///
/// [`Eol::Mixed`] means more than one ending style was present (LF, CRLF, or a bare CR).
/// Restoring a mixed file uses LF: the original per-line endings are not kept.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Eol {
    Lf,
    Crlf,
    Mixed,
}

impl Eol {
    /// Separator used when writing this file back out.
    pub fn restore_sep(self) -> &'static str {
        match self {
            Eol::Crlf => "\r\n",
            // Mixed files are canonicalised to LF. The model never sees a CR.
            Eol::Lf | Eol::Mixed => "\n",
        }
    }
}

/// Bytes were not valid UTF-8 after an optional UTF-8 BOM was removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// Byte index in the post-BOM slice where UTF-8 ended.
    pub valid_up_to: usize,
}

/// A file split into display lines.
///
/// `lines` do not contain `\n` or a trailing line-ending. A final empty line is kept only when
/// the file ends with a blank line (`"a\n\n"` → `["a", ""]`), not merely because of the last
/// newline (`"a\n"` → `["a"]` with [`Self::final_newline`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    pub lines: Vec<String>,
    pub eol: Eol,
    pub bom: bool,
    pub final_newline: bool,
}

impl Normalized {
    /// Decode UTF-8, strip one leading UTF-8 BOM, and split lines.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        let (bom, rest) = strip_bom(bytes);
        let text = std::str::from_utf8(rest).map_err(|err| DecodeError {
            valid_up_to: err.valid_up_to(),
        })?;
        let mut norm = Self::from_text(text);
        // `from_text` also strips a U+FEFF that survived as a character. The byte BOM wins.
        if bom {
            norm.bom = true;
        }
        Ok(norm)
    }

    /// Split an already-decoded string. A leading U+FEFF is recorded as a BOM and removed.
    pub fn from_text(text: &str) -> Self {
        let (bom, text) = if let Some(rest) = text.strip_prefix('\u{feff}') {
            (true, rest)
        } else {
            (false, text)
        };
        let (lines, eol, final_newline) = split_lines(text);
        Self {
            lines,
            eol,
            bom,
            final_newline,
        }
    }

    pub fn line_count(&self) -> u32 {
        self.lines.len() as u32
    }

    /// LF-joined display text, including a trailing `\n` only when [`Self::final_newline`].
    pub fn lf_text(&self) -> String {
        join_lines(&self.lines, "\n", self.final_newline)
    }

    /// Bytes to write: optional UTF-8 BOM, original ending style, original final-newline flag.
    pub fn restore(&self) -> Vec<u8> {
        let mut out = String::new();
        if self.bom {
            out.push('\u{feff}');
        }
        out.push_str(&join_lines(&self.lines, self.eol.restore_sep(), self.final_newline));
        out.into_bytes()
    }
}

fn strip_bom(bytes: &[u8]) -> (bool, &[u8]) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (true, &bytes[3..])
    } else {
        (false, bytes)
    }
}

fn split_lines(text: &str) -> (Vec<String>, Eol, bool) {
    if text.is_empty() {
        return (Vec::new(), Eol::Lf, false);
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut crlf = 0u32;
    let mut lf = 0u32;
    let mut bare_cr = 0u32;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if i + 1 < bytes.len() && bytes[i + 1] == b'\n' => {
                lines.push(text[start..i].to_owned());
                crlf += 1;
                i += 2;
                start = i;
            }
            b'\r' => {
                lines.push(text[start..i].to_owned());
                bare_cr += 1;
                i += 1;
                start = i;
            }
            b'\n' => {
                lines.push(text[start..i].to_owned());
                lf += 1;
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    let final_newline = start == text.len() && crlf + lf + bare_cr > 0;
    if start < text.len() {
        lines.push(text[start..].to_owned());
    }
    let eol = match (crlf > 0, lf > 0, bare_cr > 0) {
        (true, false, false) => Eol::Crlf,
        (false, true, false) | (false, false, false) => Eol::Lf,
        // Bare CR alone, or any combination of styles.
        _ => Eol::Mixed,
    };
    (lines, eol, final_newline)
}

fn join_lines(lines: &[String], sep: &str, final_newline: bool) -> String {
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(line);
    }
    if final_newline && !lines.is_empty() {
        out.push_str(sep);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(bytes: &[u8]) -> Normalized {
        Normalized::from_bytes(bytes).unwrap()
    }

    #[test]
    fn empty_and_single_newline() {
        let empty = norm(b"");
        assert!(empty.lines.is_empty());
        assert!(!empty.final_newline);
        assert_eq!(empty.eol, Eol::Lf);
        assert_eq!(empty.restore(), b"");

        let nl = norm(b"\n");
        assert_eq!(nl.lines, vec![""]);
        assert!(nl.final_newline);
        assert_eq!(nl.restore(), b"\n");
    }

    #[test]
    fn lf_and_crlf_roundtrip() {
        for bytes in [b"a\nb\n".as_slice(), b"a\nb", b"a\r\nb\r\n", b"a\r\nb", b"\r\n"] {
            let n = norm(bytes);
            assert_eq!(n.restore(), bytes, "{}", String::from_utf8_lossy(bytes));
        }
        assert_eq!(norm(b"a\nb\n").eol, Eol::Lf);
        assert_eq!(norm(b"a\r\nb\r\n").eol, Eol::Crlf);
        assert!(norm(b"a\nb\n").final_newline);
        assert!(!norm(b"a\nb").final_newline);
        assert_eq!(norm(b"a\nb").lines, vec!["a", "b"]);
        assert_eq!(norm(b"a\n\n").lines, vec!["a", ""]);
    }

    #[test]
    fn mixed_endings_restore_as_lf() {
        // A trailing CR is an ending, so the file has a final newline. Styles disagree → Mixed → LF.
        let n = norm(b"a\r\nb\nc\r");
        assert_eq!(n.eol, Eol::Mixed);
        assert_eq!(n.lines, vec!["a", "b", "c"]);
        assert!(n.final_newline);
        assert_eq!(n.restore(), b"a\nb\nc\n");

        let bare = norm(b"a\rb");
        assert_eq!(bare.eol, Eol::Mixed);
        assert_eq!(bare.lines, vec!["a", "b"]);
        assert_eq!(bare.restore(), b"a\nb");
    }

    #[test]
    fn bom_is_stripped_and_restored() {
        let bytes = b"\xEF\xBB\xBFa\r\nb\r\n";
        let n = norm(bytes);
        assert!(n.bom);
        assert_eq!(n.lines, vec!["a", "b"]);
        assert_eq!(n.eol, Eol::Crlf);
        assert_eq!(n.restore(), bytes);
        assert!(!n.lf_text().starts_with('\u{feff}'));
    }

    #[test]
    fn character_bom_on_str() {
        let n = Normalized::from_text("\u{feff}a\nb\n");
        assert!(n.bom);
        assert_eq!(n.lines, vec!["a", "b"]);
        assert_eq!(n.restore(), b"\xEF\xBB\xBFa\nb\n");
    }

    #[test]
    fn trailing_whitespace_stays_in_the_line() {
        let n = norm(b"a  \n\tb\t\n");
        assert_eq!(n.lines, vec!["a  ", "\tb\t"]);
    }

    #[test]
    fn invalid_utf8() {
        let err = Normalized::from_bytes(b"a\xFFb").unwrap_err();
        assert_eq!(err.valid_up_to, 1);
        let err = Normalized::from_bytes(b"\xEF\xBB\xBFa\xFF").unwrap_err();
        assert_eq!(err.valid_up_to, 1);
    }
}
