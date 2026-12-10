//! Mentions: in the text of a message they are `@` and the number of an address.

/// Shorter numbers after an `@` are ordinary text.
const MIN_DIGITS: usize = 6;

/// Puts what `name` returns in place of each number that it knows.
pub fn replace(text: &str, name: impl Fn(&str) -> Option<String>) -> String {
    let mut parts = text.split('@');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let end = part
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(part.len());
        let (number, rest) = part.split_at(end);
        let known = (number.len() >= MIN_DIGITS).then(|| name(number)).flatten();
        out.push('@');
        out.push_str(known.as_deref().unwrap_or(number));
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_numbers_change() {
        let name = |n: &str| (n == "393331112222").then(|| "Anna".to_string());
        for (text, shown) in [
            ("ciao @393331112222, vieni?", "ciao @Anna, vieni?"),
            ("@393331112222@393331112222", "@Anna@Anna"),
            ("@390000000000 no", "@390000000000 no"),
            ("a@b.it @ 12 @12", "a@b.it @ 12 @12"),
            ("", ""),
        ] {
            assert_eq!(replace(text, name), shown);
        }
    }
}
