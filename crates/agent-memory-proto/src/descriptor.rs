//! The committed descriptor set (`src/gen/descriptor.bin`) and an index over it, for the
//! descriptor-driven AMP-JSON codec and schema output.

use std::collections::HashMap;
use std::sync::OnceLock;

use prost::Message;
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorSet};

/// The encoded `FileDescriptorSet` of every file of the IDL, imports included.
pub const DESCRIPTOR_SET: &[u8] = include_bytes!("gen/descriptor.bin");

/// The protobuf type of a field, resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Double,
    Float,
    Int64,
    Uint64,
    Int32,
    Uint32,
    Sint32,
    Sint64,
    Fixed32,
    Fixed64,
    Sfixed32,
    Sfixed64,
    Bool,
    String,
    Bytes,
    /// Full name of the enum, without the leading dot.
    Enum(String),
    /// Full name of the message, without the leading dot.
    Message(String),
}

/// One field of a message, in declaration order.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub number: u32,
    pub kind: Kind,
    pub repeated: bool,
    /// `map<K, V>`: the entry message's full name (its fields 1 and 2).
    pub map_entry: Option<String>,
    /// Explicit presence: `optional`, message fields and real oneof members.
    pub presence: bool,
    /// The real oneof this field belongs to (not the synthetic one of `optional`).
    pub oneof: Option<i32>,
}

/// A message: its fields in declaration order and its real oneofs.
#[derive(Debug, Clone)]
pub struct Msg {
    pub full_name: String,
    pub fields: Vec<Field>,
    pub oneofs: Vec<String>,
}

/// An enum: `(number, AMP-JSON word)` pairs; the word is lower case without the enum prefix.
#[derive(Debug, Clone)]
pub struct Enum {
    pub full_name: String,
    pub values: Vec<(i32, String)>,
}

impl Enum {
    pub fn word(&self, number: i32) -> Option<&str> {
        self.values.iter().find(|(n, _)| *n == number).map(|(_, w)| w.as_str())
    }
    pub fn number(&self, word: &str) -> Option<i32> {
        self.values.iter().find(|(_, w)| w == word).map(|(n, _)| *n)
    }
}

/// Messages and enums by full name.
#[derive(Debug, Default)]
pub struct Index {
    pub messages: HashMap<String, Msg>,
    pub enums: HashMap<String, Enum>,
}

impl Index {
    pub fn message(&self, name: &str) -> Option<&Msg> {
        self.messages.get(name)
    }
    pub fn enumeration(&self, name: &str) -> Option<&Enum> {
        self.enums.get(name)
    }
}

/// The index of the committed descriptor set (built once).
pub fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let set = FileDescriptorSet::decode(DESCRIPTOR_SET).expect("the committed descriptor set decodes");
        let mut index = Index::default();
        for file in &set.file {
            let pkg = file.package();
            for m in &file.message_type {
                add_message(&mut index, pkg, m);
            }
            for e in &file.enum_type {
                add_enum(&mut index, pkg, e);
            }
        }
        index
    })
}

fn add_enum(index: &mut Index, scope: &str, e: &EnumDescriptorProto) {
    let full_name = format!("{scope}.{}", e.name());
    let prefix = format!("{}_", upper_snake(e.name()));
    let values = e
        .value
        .iter()
        .map(|v| {
            let name = v.name();
            let word = name.strip_prefix(&prefix).unwrap_or(name).to_ascii_lowercase();
            (v.number(), word)
        })
        .collect();
    index.enums.insert(full_name.clone(), Enum { full_name, values });
}

fn add_message(index: &mut Index, scope: &str, m: &DescriptorProto) {
    let full_name = format!("{scope}.{}", m.name());
    for nested in &m.nested_type {
        add_message(index, &full_name, nested);
    }
    for e in &m.enum_type {
        add_enum(index, &full_name, e);
    }
    let map_entries: Vec<String> = m
        .nested_type
        .iter()
        .filter(|n| n.options.as_ref().and_then(|o| o.map_entry).unwrap_or(false))
        .map(|n| format!("{full_name}.{}", n.name()))
        .collect();
    let fields = m
        .field
        .iter()
        .map(|f| {
            let type_name = f.type_name().trim_start_matches('.').to_string();
            let kind = match f.r#type() {
                Type::Double => Kind::Double,
                Type::Float => Kind::Float,
                Type::Int64 => Kind::Int64,
                Type::Uint64 => Kind::Uint64,
                Type::Int32 => Kind::Int32,
                Type::Fixed64 => Kind::Fixed64,
                Type::Fixed32 => Kind::Fixed32,
                Type::Bool => Kind::Bool,
                Type::String => Kind::String,
                Type::Bytes => Kind::Bytes,
                Type::Uint32 => Kind::Uint32,
                Type::Sfixed32 => Kind::Sfixed32,
                Type::Sfixed64 => Kind::Sfixed64,
                Type::Sint32 => Kind::Sint32,
                Type::Sint64 => Kind::Sint64,
                Type::Enum => Kind::Enum(type_name.clone()),
                Type::Message | Type::Group => Kind::Message(type_name.clone()),
            };
            let repeated = f.label() == Label::Repeated;
            let map_entry = map_entries.iter().find(|e| **e == type_name).cloned().filter(|_| repeated);
            let synthetic = f.proto3_optional.unwrap_or(false);
            let oneof = if synthetic { None } else { f.oneof_index };
            let presence = !repeated && (synthetic || oneof.is_some() || matches!(kind, Kind::Message(_)));
            Field {
                name: f.name().to_string(),
                number: f.number() as u32,
                kind,
                repeated,
                map_entry,
                presence,
                oneof,
            }
        })
        .collect();
    let real_oneofs = m
        .oneof_decl
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            m.field
                .iter()
                .any(|f| f.oneof_index == Some(*i as i32) && !f.proto3_optional.unwrap_or(false))
        })
        .map(|(_, o)| o.name().to_string())
        .collect();
    index.messages.insert(
        full_name.clone(),
        Msg {
            full_name,
            fields,
            oneofs: real_oneofs,
        },
    );
}

/// `ResponseStatus` → `RESPONSE_STATUS` (the prefix of its values).
pub fn upper_snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_has_the_idl() {
        let ix = index();
        let trust = ix.enumeration("agentmemory.v1.Trust").unwrap();
        assert_eq!(trust.word(3), Some("agent"));
        assert_eq!(trust.number("person"), Some(5));
        assert_eq!(ix.enumeration("agentmemory.v1.ActAs").unwrap().word(2), Some("agent"));
        let mem = ix.message("agentmemory.v1.Memory").unwrap();
        assert_eq!(mem.fields[0].name, "id");
        let input = ix.message("agentmemory.v1.RememberInput").unwrap();
        let kinds = input.fields.iter().find(|f| f.name == "entity_kinds").unwrap();
        assert!(kinds.map_entry.is_some());
        let forget = ix.message("agentmemory.v1.ForgetInput").unwrap();
        assert_eq!(forget.oneofs, vec!["target".to_string()]);
        assert!(forget.fields.iter().find(|f| f.name == "agent_wide").unwrap().presence);
    }
}
