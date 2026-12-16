//! Keys and passwords in messages, hidden where they would be read over someone's shoulder.

use std::sync::LazyLock;

use regex::Regex;

/// What a hidden key or password shows. The window shows the same, and the key on a click.
pub const HIDDEN: &str = "••••••";

/// Keys in the shapes services give them out. Kept like the window's `secrets.ts`.
static KEYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\b\d{6,12}:[A-Za-z0-9_-]{30,}", // Telegram bot
        r"\bsk-[A-Za-z0-9_-]{20,}",       // OpenAI, Anthropic
        r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})", // GitHub
        r"\bAIza[0-9A-Za-z_-]{30,}",      // Google
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", // Amazon
        r"\bxox[abprs]-[A-Za-z0-9-]{10,}", // Slack
        r"\b[rs]k_(?:live|test)_[A-Za-z0-9]{16,}", // Stripe
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}", // signed tokens
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
    ]
    .iter()
    .map(|k| Regex::new(k).expect("a valid pattern"))
    .collect()
});
/// What follows a word like "password:".
static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:password|passwd|passcode|passphrase|pwd|psw|pw|pass|token|secret|api[ _-]?key|chiave)\s*[:=]\s*(\S+)")
        .expect("a valid pattern")
});
/// Two digits and then two signs, like Mario42!?: how passwords are often made.
static MADE_UP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\d{2}[!@#$%^&*()\-_=+\[\]{};:'",.<>/?\\|~`€£§°]{2}"#).expect("a valid pattern")
});

/// Where the keys and passwords are: start and end of each, in order, not overlapping.
fn ranges(text: &str) -> Vec<(usize, usize)> {
    let mut found: Vec<(usize, usize)> = KEYS
        .iter()
        .flat_map(|k| k.find_iter(text).map(|m| (m.start(), m.end())))
        .collect();
    found.extend(
        LABELLED
            .captures_iter(text)
            .filter_map(|c| c.get(1))
            .map(|m| (m.start(), m.end())),
    );
    // A made-up password needs two letters, so 50%) or 10:30!! stay; links stay too.
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(from)) => {
                let word = &text[from..i];
                let link = ["http:", "https:", "www."]
                    .iter()
                    .any(|p| word.to_lowercase().starts_with(p));
                if !link
                    && word.chars().filter(|c| c.is_alphabetic()).count() >= 2
                    && MADE_UP.is_match(word)
                {
                    found.push((from, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    found.sort_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in found {
        match merged.last_mut() {
            Some(last) if start < last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// The text with its keys and passwords replaced by dots.
pub fn hide(text: &str) -> String {
    let (mut shown, mut end) = (String::with_capacity(text.len()), 0);
    for (start, stop) in ranges(text) {
        shown.push_str(&text[end..start]);
        shown.push_str(HIDDEN);
        end = stop;
    }
    shown.push_str(&text[end..]);
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_passwords_are_hidden_the_words_around_them_are_not() {
        for (text, expected) in [
            (
                "bot 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw0 ok",
                "bot •••••• ok",
            ),
            (
                "key sk-ant-api03-abcdefghijklmnopqrstuvwx yes",
                "key •••••• yes",
            ),
            ("ghp_abcdefghijklmnopqrstuvwxyz0123456789", "••••••"),
            ("AIzaSyA1234567890abcdefghijklmnopqrstuv", "••••••"),
            ("aws AKIAIOSFODNN7EXAMPLE", "aws ••••••"),
            (
                "password: Lupo.Mannaro to log in",
                "password: •••••• to log in",
            ),
            ("Pwd=hunter2", "Pwd=••••••"),
            ("use Mario42!? tomorrow", "use •••••• tomorrow"),
            ("ciao bella12#$x", "ciao ••••••"),
        ] {
            assert_eq!(hide(text), expected, "{text}");
        }
        for text in [
            "at 10:30!",
            "about 50%)",
            "call me at 12:00",
            "see https://a.it/x12!?",
            "just text",
        ] {
            assert_eq!(hide(text), text);
        }
    }
}
