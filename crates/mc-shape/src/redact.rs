//! High-precision secret redaction (PLAN §19.6). Best effort: a pattern must
//! be unambiguous before we replace it with `<redacted:kind>`, so ordinary
//! source code and prose pass through untouched.

use std::cmp::Reverse;

/// Kinds of secret recognised by the high-precision detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    AwsKey,
    GitHubToken,
    Jwt,
    PemKey,
    SkKey,
    HighEntropy,
}

impl SecretKind {
    /// Text used in the `<redacted:kind>` replacement.
    pub fn label(self) -> &'static str {
        match self {
            Self::AwsKey => "aws",
            Self::GitHubToken => "github",
            Self::Jwt => "jwt",
            Self::PemKey => "pem",
            Self::SkKey => "sk",
            Self::HighEntropy => "secret",
        }
    }
}

/// One recognised secret, as a half-open byte range into the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: SecretKind,
    pub start: usize,
    pub end: usize,
}

/// Redacted text plus the accepted findings, for audit/telemetry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionResult {
    pub text: String,
    pub findings: Vec<Finding>,
}

/// Specificity rank: lower numbers win when two patterns overlap.
fn rank(kind: SecretKind) -> u8 {
    match kind {
        SecretKind::PemKey => 0,
        SecretKind::GitHubToken => 1,
        SecretKind::AwsKey => 2,
        SecretKind::Jwt => 3,
        SecretKind::SkKey => 4,
        SecretKind::HighEntropy => 5,
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_b64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// `AKIA`/`ASIA` followed by exactly 16 uppercase alphanumerics.
fn find_aws(input: &str, out: &mut Vec<Finding>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 20 <= bytes.len() {
        let prefix_ok = matches!(&bytes[i..i + 4], b"AKIA" | b"ASIA");
        if prefix_ok
            && (i == 0 || !is_word(bytes[i - 1]))
            && bytes[i + 4..i + 20]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && (i + 20 == bytes.len() || !is_word(bytes[i + 20]))
        {
            out.push(Finding {
                kind: SecretKind::AwsKey,
                start: i,
                end: i + 20,
            });
            i += 20;
            continue;
        }
        i += 1;
    }
}

/// `gh[pousr]_` tokens with at least 36 alphanumeric/underscore chars.
fn find_github(input: &str, out: &mut Vec<Finding>) {
    let bytes = input.as_bytes();
    let prefixes: [&[u8]; 6] = [b"ghp_", b"gho_", b"ghu_", b"ghs_", b"ghr_", b"github_pat_"];
    let mut i = 0;
    while i < bytes.len() {
        let prefix = prefixes.iter().find(|p| bytes[i..].starts_with(p));
        let Some(prefix) = prefix else {
            i += 1;
            continue;
        };
        if i > 0 && is_word(bytes[i - 1]) {
            i += 1;
            continue;
        }
        let min_len = if prefix.len() == 4 { 36 } else { 40 };
        let mut end = i + prefix.len();
        while end < bytes.len() && is_word(bytes[end]) {
            end += 1;
        }
        if end - i - prefix.len() >= min_len && (end == bytes.len() || !is_word(bytes[end])) {
            out.push(Finding {
                kind: SecretKind::GitHubToken,
                start: i,
                end,
            });
            i = end;
            continue;
        }
        i += 1;
    }
}

/// `eyJ….….…` base64url JWTs with three non-trivial segments.
fn find_jwt(input: &str, out: &mut Vec<Finding>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] != b"eyJ" || (i > 0 && is_word(bytes[i - 1])) {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i + 3;
        let mut lengths = [0usize; 3];
        let mut segment = 0;
        while segment < 3 {
            while j < bytes.len() && is_b64url(bytes[j]) {
                j += 1;
                lengths[segment] += 1;
            }
            if segment == 2 || j >= bytes.len() || bytes[j] != b'.' {
                break;
            }
            j += 1;
            segment += 1;
        }
        let followed_by_more = j < bytes.len() && (is_b64url(bytes[j]) || bytes[j] == b'.');
        if segment == 2 && lengths.iter().all(|&n| n >= 8) && !followed_by_more {
            out.push(Finding {
                kind: SecretKind::Jwt,
                start,
                end: j,
            });
            i = j;
            continue;
        }
        i += 1;
    }
}

/// OpenAI-style `sk-` keys with at least 20 base64url-ish chars.
fn find_sk(input: &str, out: &mut Vec<Finding>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] != b"sk-" || (i > 0 && is_word(bytes[i - 1])) {
            i += 1;
            continue;
        }
        let mut end = i + 3;
        while end < bytes.len() && is_b64url(bytes[end]) {
            end += 1;
        }
        if end - i - 3 >= 20 && (end == bytes.len() || !is_b64url(bytes[end])) {
            out.push(Finding {
                kind: SecretKind::SkKey,
                start: i,
                end,
            });
            i = end;
            continue;
        }
        i += 1;
    }
}

/// Complete PEM private-key blocks, including their BEGIN/END lines.
fn find_pem(input: &str, out: &mut Vec<Finding>) {
    let mut search = 0;
    while let Some(rel) = input[search..].find("-----BEGIN ") {
        let start = search + rel;
        let line_end = input[start..].find('\n').map_or(input.len(), |p| start + p);
        let label = input[start..line_end]
            .strip_prefix("-----BEGIN ")
            .and_then(|s| s.strip_suffix(" PRIVATE KEY-----"));
        let Some(label) =
            label.filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric()))
        else {
            search = start + 1;
            continue;
        };

        let end_marker = format!("-----END {label} PRIVATE KEY-----");
        let Some(rel_end) = input[line_end..].find(&end_marker) else {
            search = start + 1;
            continue;
        };
        let end = line_end + rel_end + end_marker.len();
        out.push(Finding {
            kind: SecretKind::PemKey,
            start,
            end,
        });
        search = end;
    }
}

fn shannon_entropy(value: &str) -> f64 {
    let mut counts = [0usize; 128];
    let mut total = 0usize;
    for &byte in value.as_bytes() {
        counts[(byte & 0x7f) as usize] += 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let mut entropy = 0.0;
    for &count in &counts {
        if count > 0 {
            let p = count as f64 / total as f64;
            entropy -= p * p.log2();
        }
    }
    entropy
}

fn is_value_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'/' | b'=' | b'-')
}

fn looks_like_secret_value(value: &str) -> bool {
    if value.len() < 24 || !value.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    if !value.bytes().any(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let snake_case = value.contains('_')
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    !snake_case && shannon_entropy(value) >= 3.9
}

/// High-entropy values assigned to `KEY=`, `TOKEN=` or `SECRET=`.
fn find_high_entropy(input: &str, out: &mut Vec<Finding>) {
    let lower = input.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for key in ["key=", "token=", "secret="] {
        let mut search = 0;
        while let Some(rel) = lower[search..].find(key) {
            let name_start = search + rel;
            // Allow `_KEY=` but reject `MONKEY=` (a name continuing left).
            if name_start > 0 && bytes[name_start - 1].is_ascii_alphanumeric() {
                search = name_start + 1;
                continue;
            }
            let mut value_start = name_start + key.len();
            if matches!(bytes.get(value_start), Some(b'"' | b'\'')) {
                value_start += 1;
            }
            let mut value_end = value_start;
            while value_end < bytes.len() && is_value_byte(bytes[value_end]) {
                value_end += 1;
            }
            let value = &input[value_start..value_end];
            if looks_like_secret_value(value) {
                out.push(Finding {
                    kind: SecretKind::HighEntropy,
                    start: value_start,
                    end: value_end,
                });
            }
            search = name_start + key.len();
        }
    }
}

/// Replace recognised secrets with `<redacted:kind>`, preserving all other
/// bytes. Overlapping candidates are resolved by specificity and length.
pub fn redact_secrets(input: &str) -> RedactionResult {
    let mut candidates = Vec::new();
    find_pem(input, &mut candidates);
    find_github(input, &mut candidates);
    find_aws(input, &mut candidates);
    find_jwt(input, &mut candidates);
    find_sk(input, &mut candidates);
    find_high_entropy(input, &mut candidates);

    candidates.sort_by_key(|f| (f.start, rank(f.kind), Reverse(f.end - f.start)));
    let mut accepted: Vec<Finding> = Vec::new();
    for finding in candidates {
        if accepted
            .last()
            .is_some_and(|previous| finding.start < previous.end)
        {
            continue;
        }
        accepted.push(finding);
    }

    let mut text = String::with_capacity(input.len());
    let mut cursor = 0;
    for finding in &accepted {
        text.push_str(&input[cursor..finding.start]);
        text.push_str(&format!("<redacted:{}>", finding.kind.label()));
        cursor = finding.end;
    }
    text.push_str(&input[cursor..]);

    RedactionResult {
        text,
        findings: accepted,
    }
}

/// Convenience wrapper when only the redacted text is needed.
pub fn redact(input: &str) -> String {
    redact_secrets(input).text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn redacts_each_secret_kind() {
        let out = redact(SECRET_SAMPLES);
        assert!(out.contains("<redacted:aws>"));
        assert!(out.contains("<redacted:github>"));
        assert!(out.contains("<redacted:jwt>"));
        assert!(out.contains("<redacted:pem>"));
        assert!(out.contains("<redacted:sk>"));
        assert!(out.contains("<redacted:secret>"));
        assert!(!out.contains("AKIA"));
        assert!(!out.contains("ghp_"));
        assert!(!out.contains("eyJhbGci"));
        assert!(!out.contains("BEGIN RSA PRIVATE KEY"));
        assert!(!out.contains("sk-proj-"));
    }

    #[test]
    fn reports_kinds_in_offset_order() {
        let result = redact_secrets(SECRET_SAMPLES);
        assert!(result.findings.windows(2).all(|w| w[0].end <= w[1].start));
        assert_eq!(result.findings[0].kind, SecretKind::AwsKey);
        assert!(result.findings.iter().any(|f| f.kind == SecretKind::PemKey));
    }

    #[test]
    fn does_not_redact_normal_code() {
        assert_eq!(redact(NORMAL_CODE), NORMAL_CODE);
    }

    #[test]
    fn does_not_redact_short_or_placeholder_values() {
        let input = "SECRET=hunter2\nTOKEN=placeholder\nKEY=my_long_snake_case_name_here\n";
        assert_eq!(redact(input), input);
    }

    #[test]
    fn redacts_high_entropy_assignment_with_quotes() {
        let out = redact("TOKEN=\"aB3dEf7hIjKlMnOpQrStUvWxYz012345\"\n");
        assert_eq!(out, "TOKEN=\"<redacted:secret>\"\n");
    }

    #[test]
    fn jwt_beats_high_entropy_sniff() {
        let token = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let out = redact(&format!("TOKEN={token}\n"));
        assert_eq!(out, "TOKEN=<redacted:jwt>\n");
    }

    #[test]
    fn pem_block_is_entirely_removed() {
        let out = redact(
            "before\n-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----\nafter\n",
        );
        assert_eq!(out, "before\n<redacted:pem>\nafter\n");
    }

    #[test]
    fn malformed_pem_header_is_untouched() {
        let input = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        assert_eq!(redact(input), input);
    }
}
