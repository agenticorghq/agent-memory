//! The command tables: the types the generated `gen/tables.rs` fills in (the `OpSpec` of every
//! method and the field tree of its input), and lookups by CLI words.

/// `Role` numbers of the IDL.
pub const ROLE_NONE: u8 = 1;
pub const ROLE_AGENT: u8 = 2;
pub const ROLE_ADMIN: u8 = 3;

/// How a field's value is written on the wire and typed on the command line.
#[derive(Clone, Copy)]
pub enum Kind {
    Str,
    Bytes,
    Bool,
    /// `uint32` / `uint64`.
    Uint,
    /// `int32` / `int64`.
    Int,
    Float,
    Double,
    /// `(word, number)` pairs, lower case, without the enum prefix.
    Enum(&'static [(&'static str, i32)]),
    /// A nested message (or a map entry).
    Msg(&'static [Field]),
    /// `google.protobuf.Timestamp`: RFC 3339 or Unix milliseconds.
    Time,
}

/// One field of an input message.
#[derive(Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub number: u32,
    pub kind: Kind,
    pub repeated: bool,
    pub map: bool,
}

/// One operation: its `OpSpec` and the fields of its input.
pub struct Op {
    /// The rpc name (`Remember`).
    pub name: &'static str,
    /// The CLI words (`remember`, `note append`).
    pub cli: &'static str,
    /// The positional argument: a dotted field path, or "".
    pub primary: &'static str,
    pub role: u8,
    pub writes: bool,
    pub audience: u8,
    pub phase: &'static str,
    pub fan_out: bool,
    pub streaming: bool,
    pub store_scoped: bool,
    pub input: &'static [Field],
}

mod generated {
    #![allow(non_upper_case_globals)]
    use super::{Field as F, Kind as K, Op};
    include!("gen/tables.rs");
}

pub use generated::OPS;

/// The operation with these CLI words.
pub fn by_cli(words: &str) -> Option<&'static Op> {
    OPS.iter().find(|o| o.cli == words)
}

/// The operation by rpc name or full method path.
pub fn by_method(method: &str) -> Option<&'static Op> {
    let name = method.rsplit('/').next().unwrap_or(method);
    OPS.iter().find(|o| o.name == name)
}

/// Whether some operation's CLI words start with this word followed by a space (`rule`, `note`).
/// Whether some operation's name starts with `prefix` (which ends in a space).
pub fn cli_prefix_exists(prefix: &str) -> bool {
    OPS.iter().any(|o| o.cli.starts_with(prefix))
}

pub fn is_group(word: &str) -> bool {
    OPS.iter().any(|o| o.cli.split_once(' ').is_some_and(|(first, _)| first == word))
}

impl Op {
    /// The full method path of the frame's `Call.method`.
    pub fn path(&self) -> String {
        format!("agentmemory.v1.AgentMemory/{}", self.name)
    }
}

impl Field {
    /// The command-line flag: `max_tokens` is `--max-tokens`.
    pub fn flag(&self) -> String {
        self.name.replace('_', "-")
    }
}

/// Finds a field by its flag spelling (dashes or underscores).
pub fn find_field(fields: &'static [Field], flag: &str) -> Option<&'static Field> {
    let wanted = flag.replace('-', "_");
    fields.iter().find(|f| f.name == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_match_the_catalogue() {
        assert_eq!(OPS.len(), agent_memory_proto::catalogue::METHODS.len());
        for (o, m) in OPS.iter().zip(agent_memory_proto::catalogue::METHODS) {
            assert_eq!(
                (o.name, o.cli, o.primary, o.writes, o.phase),
                (m.name, m.cli, m.primary_field, m.writes, m.phase)
            );
            assert_eq!(u32::from(o.role), m.role as u32, "{}", o.cli);
        }
        assert!(is_group("rule") && is_group("note") && !is_group("remember"));
        assert_eq!(by_cli("remember").unwrap().input[0].name, "text");
        assert_eq!(by_method("agentmemory.v1.AgentMemory/Recall").unwrap().cli, "recall");
    }
}
