//! C6: fuzzy name matching (ingestion §11 step 3): the Jaccard similarity of the 3-character
//! shingle sets of two name keys. Keys shorter than [`FUZZY_MIN_CHARS`] match exactly only.

use std::collections::BTreeSet;

/// A fuzzy match needs this similarity (ingestion §11).
pub const FUZZY_MIN: f32 = 0.82;
/// Shorter keys match exactly only.
pub const FUZZY_MIN_CHARS: usize = 6;

/// The 3-character shingles of a name key (by `char`).
pub fn shingles(key: &str) -> BTreeSet<String> {
    let chars: Vec<char> = key.chars().collect();
    chars.windows(3).map(|w| w.iter().collect()).collect()
}

/// The digit runs of a key (`project_alpha_2` → `["2"]`).
fn numbers(key: &str) -> Vec<&str> {
    key.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).collect()
}

/// The shingle Jaccard of two name keys; 0 when they differ and either is shorter than
/// [`FUZZY_MIN_CHARS`], or their numbers differ (`Project_Alpha_2` is not `Project_Alpha_3`).
pub fn name_similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    if a.chars().count() < FUZZY_MIN_CHARS || b.chars().count() < FUZZY_MIN_CHARS || numbers(a) != numbers(b) {
        return 0.0;
    }
    let (x, y) = (shingles(a), shingles(b));
    let inter = x.intersection(&y).count();
    let union = x.len() + y.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f32 / union as f32
    }
}

/// The best similarity of a key to a node's name key and alias keys.
pub fn node_similarity(key: &str, node: &crate::storage::Node) -> f32 {
    std::iter::once(node.name_key.clone())
        .chain(node.aliases.iter().map(|a| super::name_key(a)))
        .map(|k| name_similarity(key, &k))
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_spellings_pass_and_short_keys_do_not() {
        assert!(name_similarity("kubernetes_cluster", "kubernetes_clusters") >= FUZZY_MIN);
        assert!(name_similarity("billing_service", "billing_services") >= FUZZY_MIN);
        assert!(name_similarity("billing_service", "ledger_service") < FUZZY_MIN);
        assert_eq!(name_similarity("redis", "rediss"), 0.0);
        assert_eq!(name_similarity("redis", "redis"), 1.0);
        assert_eq!(name_similarity("project_alpha_2", "project_alpha_3"), 0.0, "numbers differ");
        assert!(name_similarity("postgresql_16", "postgres_ql_16") > 0.5);
    }
}
