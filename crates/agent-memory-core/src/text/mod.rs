//! Shared text helpers: name keys (recall §2.1), the token estimator (recall §10), lexical terms
//! and gist normalization (ingestion §3.7).

mod name_key;
mod tokens;

pub use name_key::{is_identity, name_key};
pub use tokens::{estimate_tokens, normalize_gist, terms, text_hash};
