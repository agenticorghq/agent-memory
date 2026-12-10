//! Shared text helpers: name keys (recall §2.1), the token estimator (recall §10), lexical terms
//! and gist normalization (ingestion §3.7), mention spans (storage §3.5).

mod fold;
pub mod fts;
mod fts_tables;
mod fuzzy;
mod name_key;
mod spans;
mod tokens;

pub use fold::{contains_any, fold};
pub use fuzzy::{name_similarity, node_similarity, shingles, FUZZY_MIN, FUZZY_MIN_CHARS};
pub use name_key::{is_identity, name_key};
pub use spans::find_spans;
pub use tokens::{estimate_tokens, normalize_gist, text_hash};
