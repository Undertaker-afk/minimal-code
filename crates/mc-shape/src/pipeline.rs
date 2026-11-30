//! Generic, tool-independent shaping steps (PLAN §7.5, steps 2–3 and 5).

/// Number of lines at or below which no elision happens.
pub const MAX_LINES: usize = 200;
/// Lines kept from the top of an over-long output.
pub const HEAD_LINES: usize = 40;
/// Lines kept from the bottom of an over-long output.
pub const TAIL_LINES: usize = 120;

/// Line count used by the ledger (`str::lines` semantics).
pub fn count_lines(text: &str) -> usize {
    text.lines().count()
}

/// Length in bytes of the UTF-8 character starting at `b`.
fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// Strip ANSI CSI (`ESC [ … @-~`), OSC (`ESC ] … BEL` / `ESC \`) and stray
/// two-byte escape sequences. Non-escape bytes, including UTF-8, are copied
/// verbatim so byte offsets outside escapes stay stable.
pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != 0x1b {
            let len = utf8_len(bytes[i]).min(bytes.len() - i);
            out.push_str(&input[i..i + len]);
            i += len;
            continue;
        }

        match bytes.get(i + 1).copied() {
            Some(b'[') => {
                i += 2;
                while i < bytes.len() {
                    let c = bytes[i];
                    if c == b'\n' {
                        break;
                    }
                    i += 1;
                    if (0x40..=0x7e).contains(&c) {
                        break;
                    }
                }
            }
            Some(b']') => {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') {
                        i += 2;
                        break;
                    }
                    if bytes[i] == b'\n' {
                        break;
                    }
                    i += 1;
                }
            }
            Some(_) => i += 2,
            None => i += 1,
        }
    }

    out
}

const SPINNER_CHARS: &[char] = &[
    '|', '/', '-', '\\', '⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏', '·',
];

fn is_spinner_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && trimmed.chars().all(|c| SPINNER_CHARS.contains(&c))
}

/// Keep only the final `\r`-terminated state of each progress line and drop
/// spinner-only frames. Blank lines are preserved as structural separators.
pub fn normalize_cr(input: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for raw in input.split('\n') {
        // A CRLF line ending is not a progress redraw: drop the final `\r` first.
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let line = raw.rfind('\r').map_or(raw, |pos| &raw[pos + 1..]);
        if is_spinner_line(line) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Collapse consecutive runs of identical non-blank lines into `line [×N]`.
pub fn collapse_duplicates(input: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut lines = input.split('\n').peekable();

    while let Some(line) = lines.next() {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        let mut count = 1;
        while lines.peek() == Some(&line) {
            lines.next();
            count += 1;
        }
        if count > 1 {
            out.push(format!("{line} [×{count}]"));
        } else {
            out.push(line.to_string());
        }
    }

    out.join("\n")
}

/// Group digits in threes from the right, separated by spaces (`1 873`).
fn spaced_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Keep the first 40 and last 120 lines of an over-long output, inserting a
/// recovery handle for the elided middle. Under 201 lines the input is
/// returned unchanged.
pub fn head_tail(input: &str, artifact_id: &str) -> String {
    let trailing_newline = input.ends_with('\n');
    let body = if trailing_newline {
        &input[..input.len() - 1]
    } else {
        input
    };
    let lines: Vec<&str> = body.split('\n').collect();
    if lines.len() <= MAX_LINES {
        return input.to_string();
    }

    let tail_start = lines.len() - TAIL_LINES;
    let first_elided = HEAD_LINES + 1;
    let last_elided = tail_start;
    let elided = last_elided - first_elided + 1;
    let marker = format!(
        "…[{} lines elided; read out://{}:{}-{}]",
        spaced_count(elided),
        artifact_id,
        first_elided,
        last_elided
    );

    let mut out = String::new();
    for line in &lines[..HEAD_LINES] {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&marker);
    out.push('\n');
    for line in &lines[tail_start..] {
        out.push_str(line);
        out.push('\n');
    }
    if !trailing_newline {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn strips_csi_and_osc() {
        let out = strip_ansi("\x1b[31mred\x1b[0m \x1b]0;title\x07ok\x1b[2K\n");
        assert_eq!(out, "red ok\n");
    }

    #[test]
    fn keeps_utf8_intact() {
        assert_eq!(strip_ansi("héllo · 世界"), "héllo · 世界");
    }

    #[test]
    fn cr_keeps_final_state_and_drops_spinners() {
        let out = normalize_cr("Download: 10%\rDownload: 99%\rDownload: 100%\n⠋\nok\n");
        assert_eq!(out, "Download: 100%\nok\n");
    }

    #[test]
    fn cr_keeps_crlf_lines() {
        assert_eq!(normalize_cr("scripted-ok\r\nsecond\r\n"), "scripted-ok\nsecond\n");
        assert_eq!(normalize_cr("Download: 10%\rDownload: 100%\r\n"), "Download: 100%\n");
    }

    #[test]
    fn collapses_only_adjacent_duplicates() {
        let out = collapse_duplicates("a\na\na\n\nb\na\na\n");
        assert_eq!(out, "a [×3]\n\nb\na [×2]\n");
    }

    #[test]
    fn head_tail_inserts_handle() {
        let input: String = (1..=2033).map(|i| format!("line {i}\n")).collect();
        let out = head_tail(&input, "17");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 161); // 40 + marker + 120, trailing newline ignored by lines()
        assert_eq!(lines[0], "line 1");
        assert_eq!(lines[39], "line 40");
        assert_eq!(lines[40], "…[1 873 lines elided; read out://17:41-1913]");
        assert_eq!(lines[41], "line 1914");
        assert_eq!(lines[160], "line 2033");
    }

    #[test]
    fn head_tail_leaves_short_output_alone() {
        assert_eq!(head_tail("a\nb\n", "1"), "a\nb\n");
    }

    #[test]
    fn strips_ansi_from_realistic_capture() {
        assert!(!strip_ansi(ANSI_PROGRESS).contains('\u{1b}'));
    }

    #[test]
    fn spaced_counts() {
        assert_eq!(spaced_count(42), "42");
        assert_eq!(spaced_count(1873), "1 873");
        assert_eq!(spaced_count(1000000), "1 000 000");
    }
}
