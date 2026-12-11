//! Question facets (recall §3.8, round 46): one query, several things to find.
//!
//! Two question shapes need evidence that one ranking of the whole question tends to miss:
//!
//! - **Aggregates** ("how many …", "how much … in total", "which … the most"): the answer is spread
//!   over several sessions, each of which mentions only one instance, often by its own name rather
//!   than the question's category word. The question's **topic** (the question without its
//!   question words: "model kits worked on or bought") is searched again on its own, and the final
//!   list puts the best memory of each session ahead of the second-best of any session.
//! - **Choices** ("who … first, Tom or Alex?", "which did I do first, the pottery class or the
//!   guitar lessons?"): each **option** is searched on its own, so the memory about the option the
//!   question names second is not crowded out by the first.
//!
//! The sub-queries run on the lexical generator only (no extra embedding), and their lists join the
//! fusion at `sub_weight` times the lexical weight. English and generic: no domain words.

use crate::storage::*;

/// What a question asks for beyond its own words.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facets {
    /// The answer combines several memories (count, sum, superlative across sessions).
    pub aggregate: bool,
    /// The question without its question words, for an aggregate (empty: none).
    pub topic: String,
    /// The options of a choice ("A or B"), at most 4.
    pub options: Vec<String>,
}

impl Facets {
    pub fn is_empty(&self) -> bool {
        !self.aggregate && self.options.is_empty()
    }

    /// The sub-queries to search on their own.
    pub fn queries(&self) -> Vec<&str> {
        let mut q: Vec<&str> = self.options.iter().map(String::as_str).collect();
        if self.aggregate && !self.topic.is_empty() {
            q.push(&self.topic);
        }
        q
    }
}

/// Word sequences that make a question an aggregate.
const AGGREGATE: [&[&str]; 14] = [
    &["how", "many"],
    &["how", "much"],
    &["in", "total"],
    &["total"],
    &["combined"],
    &["altogether"],
    &["all", "the"],
    &["different"],
    &["average"],
    &["the", "most"],
    &["the", "least"],
    &["each", "of"],
    &["sum"],
    &["count"],
];

/// "How many days ago", "how long ago": one event and a date difference, not an aggregate.
const NOT_AGGREGATE: [&[&str]; 4] = [
    &["days", "ago"],
    &["weeks", "ago"],
    &["months", "ago"],
    &["long", "ago"],
];

/// Leading and inner words dropped to form the topic.
const STOP: [&str; 44] = [
    "how", "many", "much", "what", "which", "who", "when", "where", "is", "are", "was", "were", "the", "a", "an", "do",
    "does", "did", "have", "has", "had", "i", "me", "my", "in", "total", "all", "of", "combined", "altogether", "average",
    "different", "most", "least", "each", "sum", "count", "currently", "so", "far", "that", "there", "to", "you",
];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|x| !x.is_empty())
        .map(|x| x.replace('\'', "").to_lowercase())
        .collect()
}

fn has(w: &[String], p: &[&str]) -> bool {
    w.windows(p.len()).any(|win| win.iter().zip(p).all(|(a, b)| a == b))
}

/// The facets of a question (English; an empty [`Facets`] for anything else).
pub fn plan(query: &str) -> Facets {
    let w = words(query);
    let mut f = Facets {
        aggregate: AGGREGATE.iter().any(|p| has(&w, p)) && !NOT_AGGREGATE.iter().any(|p| has(&w, p)),
        ..Default::default()
    };
    if f.aggregate {
        f.topic = w
            .iter()
            .filter(|x| !STOP.contains(&x.as_str()))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
    }
    f.options = options(query);
    f
}

/// The options of "…, A or B?" / "…: A, B or C?" (the clause after the last colon, else the last
/// comma, when it holds " or "), each at most 8 words. A question that is a single clause has none.
fn options(query: &str) -> Vec<String> {
    let q = query.trim().trim_end_matches(['?', '.', '!']);
    let lower = q.to_lowercase();
    if !lower.contains(" or ") {
        return vec![];
    }
    // After a colon ("…: A, B or C"), else after the last comma ("…, A or B").
    let cut = q.rfind(':').or_else(|| q.rfind(',')).map(|i| i + 1);
    let Some(cut) = cut else { return vec![] };
    let tail = &q[cut..];
    if !tail.to_lowercase().contains(" or ") {
        return vec![];
    }
    let parts: Vec<String> = tail
        .split([','])
        .flat_map(|p| p.split(" or ").map(str::to_string).collect::<Vec<_>>())
        .map(|p| {
            let p = p.trim();
            let p = p.strip_prefix("or ").unwrap_or(p).trim();
            p.strip_prefix("the ").unwrap_or(p).trim().to_string()
        })
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 2 || parts.len() > 4 || parts.iter().any(|p| p.split_whitespace().count() > 8) {
        return vec![];
    }
    parts
}

/// The facets of `query` when the lever is on, and the lexical hits of each sub-query (`limit`
/// each, best first); their rows join `rows`.
pub fn gather(
    txn: &dyn ReadTxn,
    filter: &MemoryFilter,
    query: &str,
    on: bool,
    limit: u32,
    cfg: &crate::read::lexical::LexConfig,
    rows: &mut std::collections::HashMap<MemRid, Memory>,
) -> Result<(Facets, Vec<Vec<MemRid>>), StoreError> {
    let facets = if on { plan(query) } else { Facets::default() };
    let mut lists = Vec::new();
    for q in facets.queries() {
        let r = crate::read::lexical::search(txn, filter, q, limit, cfg)?;
        lists.push(r.hits.iter().map(|(m, _)| m.rid).collect());
        for (m, _) in r.hits {
            rows.entry(m.rid).or_insert(m);
        }
    }
    Ok((facets, lists))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_and_topics() {
        let f = plan("How many model kits have I worked on or bought?");
        assert!(f.aggregate);
        assert_eq!(f.topic, "model kits worked on or bought");
        assert!(f.options.is_empty(), "no comma: not a choice");
        assert!(plan("What is the total amount I spent on luxury items in the past few months?").aggregate);
        assert!(plan("Which grocery store did I spend the most money at in the past month?").aggregate);
        assert!(!plan("How many days ago did I buy the plant?").aggregate);
        assert!(!plan("What did I name my dog?").aggregate);
        assert!(plan("What did I name my dog?").is_empty());
    }

    #[test]
    fn choices() {
        assert_eq!(plan("Who became a parent first, Tom or Alex?").options, vec!["Tom", "Alex"]);
        assert_eq!(
            plan("Which did I start first, the guitar lessons or the pottery class?").options,
            vec!["guitar lessons", "pottery class"]
        );
        assert_eq!(plan("Which came first: hiking, kayaking or the climbing gym?").options, vec![
            "hiking",
            "kayaking",
            "climbing gym"
        ]);
        assert!(plan("Should I take the bus or walk?").options.is_empty());
        assert!(plan("Did I go to Paris or Rome, back then?").options.is_empty());
    }
}
