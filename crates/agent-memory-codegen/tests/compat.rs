//! I-4: the compatibility gate. The current IDL is compatible with the released snapshot
//! (`proto/snapshots/agentmemory-v1.0.descriptor.bin`), and the gate rejects a removed,
//! renumbered, retyped or renamed field, a removed enum value or method, a changed cardinality
//! and a reused `reserved` number, while additions pass.
#![forbid(unsafe_code)]

use agent_memory_codegen::compat::check;
use prost::Message;
use prost_types::field_descriptor_proto::Type;
use prost_types::{DescriptorProto, FileDescriptorSet};

fn load(rel: &str) -> FileDescriptorSet {
    let path = agent_memory_codegen::workspace_root().join(rel);
    FileDescriptorSet::decode(std::fs::read(path).unwrap().as_slice()).unwrap()
}

fn snapshot() -> FileDescriptorSet {
    load("proto/snapshots/agentmemory-v1.0.descriptor.bin")
}

type Mutation = Box<dyn Fn(&mut FileDescriptorSet)>;

fn message<'a>(set: &'a mut FileDescriptorSet, name: &str) -> &'a mut DescriptorProto {
    set.file
        .iter_mut()
        .flat_map(|f| f.message_type.iter_mut())
        .find(|m| m.name() == name)
        .unwrap_or_else(|| panic!("no message {name}"))
}

#[test]
fn the_current_idl_is_compatible_with_the_snapshot() {
    let bad = check(&snapshot(), &load("crates/agent-memory-proto/src/gen/descriptor.bin"));
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn the_gate_rejects_breaking_changes() {
    let snap = snapshot();
    let breaks: Vec<(&str, Mutation, &str)> = vec![
        (
            "a removed field",
            Box::new(|s| message(s, "RememberInput").field.retain(|f| f.name() != "detail")),
            "removed or renumbered",
        ),
        (
            "a renumbered field",
            Box::new(|s| {
                message(s, "RememberInput")
                    .field
                    .iter_mut()
                    .find(|f| f.name() == "detail")
                    .unwrap()
                    .number = Some(99)
            }),
            "removed or renumbered",
        ),
        (
            "a retyped field",
            Box::new(|s| {
                message(s, "RememberInput")
                    .field
                    .iter_mut()
                    .find(|f| f.name() == "text")
                    .unwrap()
                    .r#type = Some(Type::Bytes as i32)
            }),
            "the type changed",
        ),
        (
            "a renamed field",
            Box::new(|s| {
                let f = message(s, "RememberInput").field.iter_mut().find(|f| f.name() == "text").unwrap();
                f.name = Some("body".into());
                f.json_name = Some("body".into());
            }),
            "was renamed",
        ),
        (
            "a changed cardinality",
            Box::new(|s| {
                message(s, "RememberInput")
                    .field
                    .iter_mut()
                    .find(|f| f.name() == "about")
                    .unwrap()
                    .label = Some(prost_types::field_descriptor_proto::Label::Optional as i32)
            }),
            "cardinality",
        ),
        (
            "a removed enum value",
            Box::new(|s| {
                for f in &mut s.file {
                    for e in f.enum_type.iter_mut().filter(|e| e.name() == "Trust") {
                        e.value.retain(|v| v.name() != "TRUST_EXTERNAL");
                    }
                }
            }),
            "was removed",
        ),
        (
            "a removed method",
            Box::new(|s| {
                for f in &mut s.file {
                    for svc in &mut f.service {
                        svc.method.retain(|m| m.name() != "Remember");
                    }
                }
            }),
            "method",
        ),
        (
            "a removed message",
            Box::new(|s| s.file.iter_mut().for_each(|f| f.message_type.retain(|m| m.name() != "Triple"))),
            "was removed",
        ),
        (
            "a reused reserved number",
            Box::new(|s| {
                let call = message(s, "Call");
                call.field.push(prost_types::FieldDescriptorProto {
                    name: Some("deadline".into()),
                    number: Some(4),
                    r#type: Some(Type::Uint32 as i32),
                    label: Some(prost_types::field_descriptor_proto::Label::Optional as i32),
                    ..Default::default()
                });
            }),
            "reserved number 4",
        ),
    ];
    for (what, mutate, needle) in breaks {
        let mut current = snap.clone();
        mutate(&mut current);
        let bad = check(&snap, &current);
        assert!(bad.iter().any(|b| b.contains(needle)), "{what}: {bad:?}");
    }
}

#[test]
fn additions_are_allowed() {
    let snap = snapshot();
    let mut current = snap.clone();
    message(&mut current, "RememberInput")
        .field
        .push(prost_types::FieldDescriptorProto {
            name: Some("extra".into()),
            json_name: Some("extra".into()),
            number: Some(900),
            r#type: Some(Type::String as i32),
            label: Some(prost_types::field_descriptor_proto::Label::Optional as i32),
            ..Default::default()
        });
    for f in &mut current.file {
        for e in f.enum_type.iter_mut().filter(|e| e.name() == "Trust") {
            e.value.push(prost_types::EnumValueDescriptorProto {
                name: Some("TRUST_NEW".into()),
                number: Some(99),
                ..Default::default()
            });
        }
        for svc in &mut f.service {
            let mut m = svc.method[0].clone();
            m.name = Some("BrandNew".into());
            svc.method.push(m);
        }
    }
    assert!(check(&snap, &current).is_empty());
}
