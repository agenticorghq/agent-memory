// WordNet's regular noun detachment rules. The reverse rules let the generator
// record ambiguous and lexicalized forms that must block detachment.
pub const NOUN_ENDINGS: [(&str, &str); 8] = [
    ("s", ""),
    ("ses", "s"),
    ("xes", "x"),
    ("zes", "z"),
    ("ches", "ch"),
    ("shes", "sh"),
    ("men", "man"),
    ("ies", "y"),
];

// Four dictionary words plus an optional determiner in the input phrase.
pub const MAX_WORDS: usize = 4;
pub const MAX_BYTES: usize = 100;
