//! Names as they are searched: `rios` finds `Ríos`, and `Ríos` finds
//! `rios`.

use std::ops::Range;

use unicode_normalization::UnicodeNormalization;

/// `text` in lowercase and without accents.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars().flat_map(letters).collect()
}

/// Where `query` sits in `text`, whatever the case and accents of either.
pub fn find(text: &str, query: &str) -> Option<Range<usize>> {
    let query = fold(query);
    if query.is_empty() {
        return None;
    }
    // The folded text, and the character of `text` each byte of it is from.
    let mut folded = String::with_capacity(text.len());
    let mut from = Vec::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        folded.extend(letters(c));
        from.resize(folded.len(), at);
    }
    let start = folded.find(&query)?;
    let after = start + query.len();
    let last = from[after - 1];
    let end = from[after..].iter().copied().find(|&at| at > last).unwrap_or(text.len());
    Some(from[start]..end)
}

/// A character's lowercase letters, less their accents. Only those of the
/// alphabets that can do without them: a Japanese or Hindi mark makes
/// another letter.
fn letters(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().nfd().filter(|c| !matches!(c, '\u{300}'..='\u{36f}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_and_case_do_not_count_either_way() {
        assert_eq!(fold("David Ríos"), "david rios");
        assert_eq!(fold("ÁÜÑç"), "aunc");
        // Written as a letter and its accent apart, as macOS does.
        assert_eq!(fold("Ri\u{301}os"), "rios");
        assert_eq!(fold("Dávid"), fold("DAVID"));
        assert_ne!(fold("が"), fold("か"));
    }

    #[test]
    fn what_is_found_is_marked_whole() {
        let marked = |text: &'static str, query: &str| find(text, query).map(|range| &text[range]);
        assert_eq!(marked("David Ríos", "rios"), Some("Ríos"));
        assert_eq!(marked("David Ríos", "RÍ"), Some("Rí"));
        assert_eq!(marked("David Ri\u{301}os", "ri"), Some("Ri\u{301}"));
        assert_eq!(marked("José", "jose"), Some("José"));
        assert_eq!(marked("David", "Dáv"), Some("Dav"));
        assert_eq!(marked("David", "rios"), None);
        assert_eq!(marked("David", ""), None);
    }
}
