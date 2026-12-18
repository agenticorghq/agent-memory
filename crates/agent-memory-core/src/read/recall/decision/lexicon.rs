//! Conservative noun typing from the bundled Princeton WordNet 3.0 data.
//!
//! This lookup is independent of whether the offered noun phrase was asserted,
//! and cannot establish a relationship to a person, event, or action.

mod format;
pub(in crate::read::recall) mod semantic;

use format::{MAX_BYTES, MAX_WORDS, NOUN_ENDINGS};

// Format and regeneration instructions are in tools/m16/wordnet/README.md.
const WORDNET: &[u8] = include_bytes!("lexicon/wordnet.bin");

/// Check a complete offered noun phrase against a single required noun class.
/// The result requires a shared, specific hypernym for the offered noun's
/// significant tagged senses.
pub(super) fn instance_of(value: &str, class: &str) -> bool {
    let Some(value) = noun_phrase(value, MAX_WORDS) else {
        return false;
    };
    let Some(class) = noun_phrase(class, 1).and_then(|phrase| lookup(&phrase)) else {
        return false;
    };
    let contains = |entry: &Entry<'_>, id| ids(entry.ancestors).any(|ancestor| ancestor == id);
    if let Some(record) = lookup(&value) {
        return ids(class.classes).any(|id| contains(&record, id));
    }
    // For a new two-word compound, require independent support from
    // the head and from other attested uses of the same modifier.
    let Some((modifier, head)) = value.split_once(' ') else {
        return false;
    };
    if head.contains(' ') {
        return false;
    }
    let (Some(left), Some(right)) = (exact(&format!("#{modifier}")), exact(head)) else {
        return false;
    };
    ids(class.classes).any(|id| contains(&left, id) && contains(&right, id))
}

fn noun_phrase(input: &str, max_words: usize) -> Option<String> {
    let input = input.trim();
    if input.len() > MAX_BYTES {
        return None;
    }
    let mut words = input.split_ascii_whitespace().peekable();
    let first = words.peek()?;
    if is_determiner(first) {
        words.next();
    }
    let mut phrase = String::new();
    for (index, word) in words.enumerate() {
        if index >= max_words || !word.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return None;
        }
        if index != 0 {
            phrase.push(' ');
        }
        phrase.push_str(word);
    }
    if phrase.is_empty() {
        return None;
    }
    phrase.make_ascii_lowercase();
    Some(phrase)
}

fn is_determiner(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "a" | "an" | "the" | "this" | "that" | "these" | "those" | "my" | "your" | "his" | "her" | "its" | "our" | "their" | "some"
    )
}

struct Entry<'a> {
    classes: &'a [u8],
    ancestors: &'a [u8],
}

fn ids(encoded: &[u8]) -> impl Iterator<Item = u16> + '_ {
    encoded.chunks_exact(2).map(|id| u16::from_le_bytes([id[0], id[1]]))
}

fn lookup(phrase: &str) -> Option<Entry<'static>> {
    if let Some(record) = exact(phrase) {
        return Some(record);
    }
    let mut result = None;
    for (plural, singular) in NOUN_ENDINGS {
        if let Some(stem) = phrase.strip_suffix(plural) {
            let base = format!("{stem}{singular}");
            if let Some(record) = exact(&base) {
                if result.is_some() {
                    return None;
                }
                result = Some(record);
            }
        }
    }
    result
}

fn table_u32(index: usize) -> usize {
    let offset = index * 4;
    u32::from_le_bytes(WORDNET[offset..offset + 4].try_into().expect("WordNet table offset")) as usize
}

fn exact(phrase: &str) -> Option<Entry<'static>> {
    let mut low = 0;
    let mut high = table_u32(0);
    while low < high {
        let middle = low + (high - low) / 2;
        let record = &WORDNET[table_u32(middle + 1)..table_u32(middle + 2)];
        let separator = record.iter().position(|byte| *byte == 0).expect("WordNet key terminator");
        match record[..separator].cmp(phrase.as_bytes()) {
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Greater => high = middle,
            std::cmp::Ordering::Equal => {
                let class_end = separator + 2 + 2 * usize::from(record[separator + 1]);
                return Some(Entry {
                    classes: &record[separator + 2..class_end],
                    ancestors: &record[class_end..],
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{instance_of, table_u32, WORDNET};

    #[test]
    fn matches_a_specific_class_over_noun_hypernyms() {
        for (offered, required) in [
            ("a sparrow", "bird"),
            ("their sparrows", "birds"),
            ("the geese", "birds"),
            ("a wild horse", "mammal"),
            ("automatic sensor", "device"),
            ("ginger tea", "drink"),
            ("coffee", "beverage"),
            ("sofas", "furniture"),
            ("citrus", "fruit"),
            ("a potato", "vegetable"),
            ("dogs", "animals"),
        ] {
            assert!(instance_of(offered, required), "{offered:?} / {required:?}");
        }
    }

    #[test]
    fn rejects_wrong_classes_and_relationships() {
        for (offered, required) in [
            ("sparrow", "beverage"),
            ("sofa", "cushion"),
            ("coffee", "cup"),
            ("bird", "sparrow"),
            ("sofa", "entity"),
            ("dog", "animal owner"),
            ("coffee", "cold beverage"),
            ("ginger tea", "plant"),
            ("automatic sparrow", "bird"),
        ] {
            assert!(!instance_of(offered, required), "{offered:?} / {required:?}");
        }
    }

    #[test]
    fn rejects_negation_and_unresolved_noun_phrases() {
        for (offered, required) in [
            ("not a sparrow", "bird"),
            ("no sparrows", "bird"),
            ("a toy sparrow", "bird"),
            ("a pretend wild horse", "mammal"),
            ("a formerly owned sofa", "furniture"),
            ("never drink coffee", "beverage"),
            ("a sparrow or a stone", "bird"),
            ("the hot dog", "animal"),
            ("bass", "fish"),
            ("axes", "tool"),
            ("", "bird"),
        ] {
            assert!(!instance_of(offered, required), "{offered:?} / {required:?}");
        }
    }

    #[test]
    fn ships_the_original_license_with_the_table() {
        let end = table_u32(table_u32(0) + 1);
        assert_eq!(&WORDNET[end..], include_bytes!("lexicon/LICENSE.txt"));
        assert!(WORDNET.len() <= 250 * 1024);
    }
}
