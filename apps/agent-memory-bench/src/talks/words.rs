//! Whether a text states a thing of the test: by its words and numbers, not by the exact sentence, because people
//! say "I just fixed that critical bug" about the task "Fix critical bug".

/// The least share of a thing's words that must be in the text.
const ENOUGH: f64 = 0.75;
const SMALL: &[&str] = &[
    "a", "an", "the", "to", "of", "and", "or", "for", "in", "on", "at", "with", "is", "are", "be", "my", "i", "it", "that", "this", "from",
    "by", "as", "into", "s",
];

fn words(text: &str) -> Vec<String> {
    let (mut all, mut word) = (Vec::new(), String::new());
    let chars: Vec<char> = text.to_lowercase().chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let digit = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(char::is_ascii_digit);
        let inside = digit(i.checked_sub(1)) && digit(Some(i + 1));
        match c {
            // 4,956 and 3.66
            ',' if inside => continue,
            '.' if inside => word.push(c),
            c if c.is_alphanumeric() => {
                let number = word.chars().next().map(|w| w.is_ascii_digit());
                if number.is_some_and(|n| n != c.is_ascii_digit()) {
                    all.push(std::mem::take(&mut word));
                }
                word.push(c);
            }
            _ if !word.is_empty() => all.push(std::mem::take(&mut word)),
            _ => {}
        }
    }
    all.push(word);
    all.retain(|w| !w.is_empty());
    all
}

/// The same word, whatever its ending.
fn same(thing: &str, said: &str) -> bool {
    if let (Ok(a), Ok(b)) = (thing.parse::<f64>(), said.parse::<f64>()) {
        return a == b;
    }
    match thing.char_indices().nth(5) {
        Some((five, _)) => said.starts_with(&thing[..five]),
        None => said
            .strip_prefix(thing)
            .is_some_and(|end| ["", "s", "es", "ed", "ing"].contains(&end)),
    }
}

/// Whether `text` states `thing`.
pub fn states(text: &str, thing: &str) -> bool {
    let said = words(text);
    let mut wanted = words(thing);
    if wanted.iter().any(|w| !SMALL.contains(&w.as_str())) {
        wanted.retain(|w| !SMALL.contains(&w.as_str()));
    }
    let there = wanted.iter().filter(|w| said.iter().any(|s| same(w, s))).count();
    !wanted.is_empty() && there as f64 >= ENOUGH * wanted.len() as f64
}

#[cfg(test)]
mod tests {
    use super::states;

    #[test]
    fn a_thing_is_found_in_other_words() {
        assert!(states("I just fixed that critical bug.", "Fix critical bug"));
        assert!(states("I actually finished buying groceries", "Buy groceries"));
        assert!(states("Lately I listen to music of the 1980s", "1980s"));
        assert!(!states("I still need to buy a gift", "Buy groceries"));
        assert!(!states("the data privacy and compliance officer", "Chief Operating Officer"));
        assert!(!states("a warm day", "war"));
        assert!(!states("", "war"));
    }

    #[test]
    fn numbers_are_compared_by_value() {
        assert!(states("I walked 4,956 steps today", "4956"));
        assert!(states("a coffee for $3.50.", "3.5"));
        assert!(!states("a coffee for $13.50", "3.5"));
    }
}
