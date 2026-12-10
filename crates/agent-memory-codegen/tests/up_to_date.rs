//! I-1 (generated code is up to date: regenerate and diff) and I-14 (IDL self-consistency: the
//! proto files are the blocks of interfaces §14, §14 compiles, the catalogue of §7 equals the
//! service methods, every operation has `XInput` and `XOutput`, one `Outcome` enum).
#![forbid(unsafe_code)]

use agent_memory_codegen as cg;

#[test]
fn proto_files_equal_interfaces_section_14() {
    let root = cg::workspace_root();
    let outputs = cg::extract_protos(&root).expect("extract");
    assert_eq!(outputs.len(), 10, "ten hand-written proto files in §14");
    let bad = cg::diff(&root, &outputs);
    assert!(
        bad.is_empty(),
        "proto/ differs from docs §14 (run agent-memory-codegen extract): {bad:?}"
    );
}

#[test]
fn generated_code_is_up_to_date() {
    let root = cg::workspace_root();
    let outputs = cg::generate(&root).expect("generate");
    let bad = cg::diff(&root, &outputs);
    assert!(
        bad.is_empty(),
        "generated files are stale (run agent-memory-codegen generate): {bad:?}"
    );
    // No stale part left behind.
    let gen = root.join(cg::GEN_DIR);
    for entry in std::fs::read_dir(gen).unwrap().flatten() {
        let rel = std::path::Path::new(cg::GEN_DIR).join(entry.file_name());
        assert!(outputs.contains_key(&rel), "stale generated file {}", rel.display());
    }
}

#[test]
fn catalogue_of_section_7_equals_the_service_methods() {
    let root = cg::workspace_root();
    let doc = std::fs::read_to_string(root.join(cg::INTERFACES_DOC)).unwrap();
    let mut documented = cg::docs::catalogue_cli_words(&doc).unwrap();
    let service = std::fs::read_to_string(root.join(cg::PROTO_DIR).join("service.proto")).unwrap();
    let mut idl: Vec<String> = service
        .lines()
        .filter_map(|l| l.split("cli: \"").nth(1))
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect();
    assert_eq!(idl.len(), 80, "80 methods (§14.8)");
    idl.sort();
    documented.sort();
    let missing: Vec<_> = idl.iter().filter(|w| !documented.contains(w)).collect();
    let extra: Vec<_> = documented.iter().filter(|w| !idl.contains(w)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "§7 vs service.proto: missing from §7 {missing:?}, not in the IDL {extra:?}"
    );
}

#[test]
fn every_operation_has_input_and_output_and_one_outcome_enum() {
    let root = cg::workspace_root();
    let dir = root.join(cg::PROTO_DIR);
    let all: String = cg::compile::FILES
        .iter()
        .filter(|f| **f != "envelopes")
        .map(|f| std::fs::read_to_string(dir.join(format!("{f}.proto"))).unwrap())
        .collect();
    let service = std::fs::read_to_string(dir.join("service.proto")).unwrap();
    for rpc in cg::envelopes::rpcs(&service).unwrap() {
        assert!(all.contains(&format!("message {}Input ", rpc.name)), "{}Input missing", rpc.name);
        if !rpc.streaming {
            assert!(all.contains(&format!("message {}Output ", rpc.name)), "{}Output missing", rpc.name);
        }
    }
    assert_eq!(all.matches("enum Outcome ").count(), 1, "one Outcome enum (§2.2)");
    // No other enum spells outcome words of its own (one vocabulary).
    let others = all.matches("_SUCCESS = ").count();
    assert_eq!(others, 1, "only Outcome has a SUCCESS value");
}
