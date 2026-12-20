use regex::{Captures, Regex};
use std::{borrow::Cow, sync::OnceLock};

const PATTERNS: &[(&str, &str)] = &[
    (
        r"\bsk-(?:proj-)?[A-Za-z0-9_-]{20,}\b",
        "<REDACTED:openai-key>",
    ),
    (r"\bsk-ant-[A-Za-z0-9_-]{20,}\b", "<REDACTED:anthropic-key>"),
    (
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        "<REDACTED:aws-access-key>",
    ),
    (r"\bgh[opsur]_[A-Za-z0-9]{36,}\b", "<REDACTED:github-token>"),
    (r"\bgithub_pat_[A-Za-z0-9_]{40,}\b", "<REDACTED:github-pat>"),
    (r"\bAIza[0-9A-Za-z_-]{35}\b", "<REDACTED:google-api-key>"),
    (
        r"\bxox[bpsare]-[A-Za-z0-9-]{10,}\b",
        "<REDACTED:slack-token>",
    ),
    (
        r"\b(?:sk|pk|rk)_(?:live|test)_[A-Za-z0-9]{24,}\b",
        "<REDACTED:stripe-key>",
    ),
    (
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b",
        "<REDACTED:jwt>",
    ),
    (r"\bBearer\s+[A-Za-z0-9._-]{20,}", "<REDACTED:bearer>"),
];

fn private_keys(text: &str) -> Cow<'_, str> {
    const MASK: &str = "<REDACTED:private-key>";
    static BOUNDARY: OnceLock<Regex> = OnceLock::new();
    if !text.contains("PRIVATE KEY") {
        return Cow::Borrowed(text);
    }
    let boundary = BOUNDARY.get_or_init(|| {
        Regex::new(r"-----(BEGIN|END) ((?:[A-Z0-9]+[ -])*PRIVATE KEY(?: BLOCK)?)-----").unwrap()
    });
    let mut out = String::new();
    let mut cursor = 0;
    let mut open = None;
    for captures in boundary.captures_iter(text) {
        let marker = captures.get(0).unwrap();
        let (_, [kind, label]) = captures.extract();
        let before = text[..marker.start()].trim_end_matches([' ', '\t', '+', '-']);
        let after = text[marker.end()..].trim_start_matches([' ', '\t']);
        let escaped_start = before.strip_suffix(['r', 'n']).is_some_and(|prefix| {
            prefix.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
        });
        let starts_line = escaped_start || before.is_empty() || before.ends_with(['\r', '\n']);
        let escaped_end = after.starts_with(r"\n") || after.starts_with(r"\r");
        let ends_line = after.is_empty() || after.starts_with(['\r', '\n']) || escaped_end;
        match (kind, open) {
            ("BEGIN", None) if ends_line => {
                out.push_str(&text[cursor..marker.start()]);
                out.push_str(MASK);
                open = Some((label, escaped_end));
            }
            ("END", Some((expected, escaped)))
                if label == expected && starts_line && escaped == escaped_start =>
            {
                cursor = marker.end();
                open = None;
            }
            ("END", None) if starts_line => {
                out.push_str(MASK);
                cursor = marker.end();
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Cow::Borrowed(text);
    }
    if open.is_none() {
        out.push_str(&text[cursor..]);
    }
    Cow::Owned(out)
}

pub fn sensitive(text: &str) -> Cow<'_, str> {
    static REDACTIONS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static ASSIGNMENT: OnceLock<Regex> = OnceLock::new();
    let rules = REDACTIONS.get_or_init(|| {
        PATTERNS
            .iter()
            .map(|(pattern, mask)| (Regex::new(pattern).unwrap(), *mask))
            .collect()
    });
    let assignment = ASSIGNMENT.get_or_init(|| Regex::new(
        r#"(?i)\b((?:[A-Z][A-Z0-9_]*)?(?:API[_-]?KEY|SECRET(?:[_-]?KEY)?|ACCESS[_-]?TOKEN|AUTH[_-]?TOKEN|PASSWORD|PASSWD|PRIVATE[_-]?KEY|CLIENT[_-]?SECRET)[A-Z0-9_]*)\s*[:=]\s*(?:"((?:[^"\\]|\\(?s:.))*)"|'((?:[^'\\]|\\(?s:.))*)'|[^\s"';|&]+)"#
    ).unwrap());
    let mut out = private_keys(text);
    for (re, mask) in rules {
        if let Cow::Owned(next) = re.replace_all(&out, *mask) {
            out = Cow::Owned(next);
        }
    }
    if let Cow::Owned(next) = assignment.replace_all(&out, |captures: &Captures<'_>| {
        let quote = if captures.get(2).is_some() {
            "\""
        } else if captures.get(3).is_some() {
            "'"
        } else {
            ""
        };
        format!("{}={quote}<REDACTED>{quote}", &captures[1])
    }) {
        out = Cow::Owned(next);
    }
    out
}
