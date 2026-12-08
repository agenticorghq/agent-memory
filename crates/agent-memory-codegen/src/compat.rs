//! The compatibility gate (interfaces §2.4, I-4): a descriptor snapshot is committed per release,
//! and within a protocol major the current IDL may add fields, enum values and methods but may not
//! remove or renumber a field, change a field's type or cardinality, rename a field (JSON names
//! are part of the contract), remove an enum value or a method, change an enum value's number, or
//! reuse a `reserved` number or name.

use std::collections::BTreeMap;

use prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorSet};

#[derive(Default)]
struct Index<'a> {
    messages: BTreeMap<String, &'a DescriptorProto>,
    enums: BTreeMap<String, &'a EnumDescriptorProto>,
    methods: BTreeMap<String, (String, String, bool, bool)>,
}

fn add_message<'a>(ix: &mut Index<'a>, scope: &str, m: &'a DescriptorProto) {
    let full = format!("{scope}.{}", m.name());
    for n in &m.nested_type {
        add_message(ix, &full, n);
    }
    for e in &m.enum_type {
        ix.enums.insert(format!("{full}.{}", e.name()), e);
    }
    ix.messages.insert(full, m);
}

fn index(set: &FileDescriptorSet) -> Index<'_> {
    let mut ix = Index::default();
    for file in &set.file {
        let pkg = format!(".{}", file.package());
        for m in &file.message_type {
            add_message(&mut ix, &pkg, m);
        }
        for e in &file.enum_type {
            ix.enums.insert(format!("{pkg}.{}", e.name()), e);
        }
        for s in &file.service {
            for m in &s.method {
                ix.methods.insert(
                    format!("{pkg}.{}/{}", s.name(), m.name()),
                    (
                        m.input_type().to_string(),
                        m.output_type().to_string(),
                        m.client_streaming(),
                        m.server_streaming(),
                    ),
                );
            }
        }
    }
    ix
}

/// What the current descriptor set breaks, compared with a released snapshot. Empty: compatible.
pub fn check(snapshot: &FileDescriptorSet, current: &FileDescriptorSet) -> Vec<String> {
    let (old, new) = (index(snapshot), index(current));
    let mut bad = Vec::new();
    for (name, om) in &old.messages {
        let Some(nm) = new.messages.get(name) else {
            bad.push(format!("message {name} was removed"));
            continue;
        };
        for of in &om.field {
            match nm.field.iter().find(|f| f.number() == of.number()) {
                None => bad.push(format!("{name}.{} (field {}) was removed or renumbered", of.name(), of.number())),
                Some(nf) => {
                    if nf.name() != of.name() || nf.json_name() != of.json_name() {
                        bad.push(format!("{name}: field {} was renamed to {}", of.name(), nf.name()));
                    }
                    if nf.r#type() != of.r#type() || nf.type_name() != of.type_name() {
                        bad.push(format!("{name}.{}: the type changed", of.name()));
                    }
                    if nf.label() != of.label() || nf.proto3_optional() != of.proto3_optional() {
                        bad.push(format!("{name}.{}: the cardinality or presence changed", of.name()));
                    }
                }
            }
        }
        // A reserved number or name stays reserved and is never reused.
        for r in &om.reserved_range {
            for n in r.start()..r.end() {
                if nm
                    .field
                    .iter()
                    .any(|f| f.number() == n && !om.field.iter().any(|o| o.number() == n))
                {
                    bad.push(format!("{name}: reserved number {n} was reused"));
                }
            }
            if !nm.reserved_range.iter().any(|x| x.start() <= r.start() && x.end() >= r.end()) {
                bad.push(format!("{name}: the reservation of {}..{} was dropped", r.start(), r.end()));
            }
        }
        for r in &om.reserved_name {
            if nm.field.iter().any(|f| f.name() == r) {
                bad.push(format!("{name}: reserved name {r} was reused"));
            }
        }
    }
    for (name, oe) in &old.enums {
        let Some(ne) = new.enums.get(name) else {
            bad.push(format!("enum {name} was removed"));
            continue;
        };
        for v in &oe.value {
            match ne.value.iter().find(|x| x.name() == v.name()) {
                None => bad.push(format!("enum {name}: value {} was removed", v.name())),
                Some(x) if x.number() != v.number() => bad.push(format!("enum {name}: value {} was renumbered", v.name())),
                Some(_) => {}
            }
        }
    }
    for (name, sig) in &old.methods {
        match new.methods.get(name) {
            None => bad.push(format!("method {name} was removed")),
            Some(n) if n != sig => bad.push(format!("method {name}: its request, response or streaming changed")),
            Some(_) => {}
        }
    }
    bad
}
