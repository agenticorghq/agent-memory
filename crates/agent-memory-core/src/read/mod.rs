//! Read operations. Each module owns one operation; `entities`, `walk` and `lexical` are the
//! shared machinery of the read paths (recall §2, §3.1, §7, §8).

pub mod about;
pub mod about_sections;
pub mod about_sources;
pub(crate) mod brief;
pub mod check;
pub mod context;
pub(crate) mod curator_context;
pub mod entities;
pub mod get;
pub(crate) mod insight;
pub mod inspect;
pub mod lexical;
pub mod list;
pub(crate) mod missing;
pub mod privacy;
pub mod recall;
pub mod relations;
pub mod reminders;
pub mod review;
pub mod rules;
pub(crate) mod said_by;
pub(crate) mod setting;
pub mod sketch;
pub mod status;
pub mod trace;
pub mod walk;
pub(crate) mod wishes;
