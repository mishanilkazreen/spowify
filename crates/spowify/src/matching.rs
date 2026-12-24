//! Finds typed text in names.

use std::ops::Range;

/// Where the text is in a name, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Start,
    Word,
    Inside,
}

/// Returns the bytes of the name that match a text, ignoring case.
pub fn find(name: &str, text: &str) -> Option<(Place, Range<usize>)> {
    if text.is_empty() {
        return None;
    }
    let mut found = None;
    let mut before = None;
    for (start, letter) in name.char_indices() {
        let place = match before {
            None => Place::Start,
            Some(before) if !char::is_alphanumeric(before) => Place::Word,
            Some(_) => Place::Inside,
        };
        before = Some(letter);
        let is_better = found.as_ref().is_none_or(|(best, _)| place < *best);
        if is_better && let Some(length) = length_at(&name[start..], text) {
            found = Some((place, start..start + length));
        }
    }
    found
}

/// Returns how many bytes of the name match the text, if the name starts with it.
fn length_at(name: &str, text: &str) -> Option<usize> {
    let mut wanted = text.chars().flat_map(char::to_lowercase).peekable();
    for (at, letter) in name.char_indices() {
        if wanted.peek().is_none() {
            return Some(at);
        }
        for lower in letter.to_lowercase() {
            // A letter can have several lowercase ones.
            if wanted.next().is_some_and(|next| next != lower) {
                return None;
            }
        }
    }
    wanted.peek().is_none().then_some(name.len())
}

/// Splits a name around the match, unless its letters can't be drawn apart.
pub fn split<'a>(name: &'a str, text: &str) -> (&'a str, &'a str, &'a str) {
    let joins = |c: char| matches!(c, '\u{590}'..='\u{109f}' | '\u{1780}'..='\u{18af}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}');
    match find(name, text) {
        Some((_, at)) if !name.contains(joins) => {
            (&name[..at.start], &name[at.clone()], &name[at.end..])
        }
        _ => ("", name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_start_of_the_name_and_of_words() {
        assert_eq!(find("Kitchen Sunday", "KIT"), Some((Place::Start, 0..3)));
        assert_eq!(find("Resun Sunday", "sun"), Some((Place::Word, 6..9)));
        assert_eq!(find("Rain", "ai"), Some((Place::Inside, 1..3)));
        assert_eq!(find("Rain", "rains"), None);
        assert_eq!(find("Rain", ""), None);
    }

    #[test]
    fn handles_letters_of_any_length() {
        assert_eq!(split("Été à Zürich", "zÜ"), ("Été à ", "Zü", "rich"));
        assert_eq!(split("İstanbul", "i"), ("", "İ", "stanbul"));
        assert_eq!(split("夜の散歩", "散"), ("夜の", "散", "歩"));
        assert_eq!(split("Harbour", "x"), ("", "Harbour", ""));
    }

    #[test]
    fn joined_letters_stay_together() {
        assert_eq!(split("أغاني المساء", "المساء"), ("", "أغاني المساء", ""));
    }
}
