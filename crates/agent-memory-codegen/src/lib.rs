//! agent-memory-codegen: the workspace tool that turns the IDL into committed code
//! (interfaces §2.3). It never ships.
//!
//! Pipeline (all in memory, so the up-to-date test can diff without touching the tree):
//! 1. [`docs::extract`] reads the `proto` blocks of interfaces §14 (one per `### 14.N <file>.proto`).
//! 2. [`envelopes::render`] writes `envelopes.proto` by the rule of interfaces §2.2.
//! 3. [`compile::compile`] compiles every file with protox (pure Rust, no `protoc`), then writes the
//!    prost types (split into parts under the file-size cap), the encoded descriptor set (custom
//!    options preserved) and the operation catalogue.
#![forbid(unsafe_code)]

pub mod catalogue;
pub mod cli_tables;
pub mod compat;
pub mod compile;
pub mod docs;
pub mod envelopes;
pub mod split;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Relative paths (from the workspace root) of the files the generator owns.
pub const PROTO_DIR: &str = "proto/agentmemory/v1";
pub const GEN_DIR: &str = "crates/agent-memory-proto/src/gen";
pub const INTERFACES_DOC: &str = "docs/agent-memory-interfaces.md";
/// The light CLI's generated command tables.
pub const CLI_TABLES: &str = "crates/agent-memory-cli/src/gen/tables.rs";

/// Every generated file, keyed by its path relative to the workspace root.
pub type Outputs = BTreeMap<PathBuf, Vec<u8>>;

/// The workspace root, from this crate's manifest directory.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Step 1: the hand-written protos, extracted from the interfaces document.
pub fn extract_protos(root: &Path) -> Result<Outputs, String> {
    let doc = std::fs::read_to_string(root.join(INTERFACES_DOC)).map_err(|e| format!("reading {INTERFACES_DOC}: {e}"))?;
    let mut out = Outputs::new();
    for (name, text) in docs::extract(&doc)? {
        out.insert(Path::new(PROTO_DIR).join(name), text.into_bytes());
    }
    Ok(out)
}

/// Steps 2 and 3: everything generated from the protos on disk under `root`.
pub fn generate(root: &Path) -> Result<Outputs, String> {
    let proto_dir = root.join(PROTO_DIR);
    let service = std::fs::read_to_string(proto_dir.join("service.proto")).map_err(|e| format!("reading service.proto: {e}"))?;
    let envelopes = envelopes::render(&service)?;
    let mut out = Outputs::new();
    out.insert(Path::new(PROTO_DIR).join("envelopes.proto"), envelopes.clone().into_bytes());
    let compiled = compile::compile(&proto_dir, &envelopes)?;
    let descriptors = compiled.get("descriptor.bin").ok_or("no descriptor set")?;
    let pool = prost_reflect::DescriptorPool::decode(descriptors.as_slice()).map_err(|e| format!("descriptor set: {e}"))?;
    out.insert(Path::new(CLI_TABLES).to_path_buf(), cli_tables::render(&pool)?.into_bytes());
    for (name, bytes) in compiled {
        out.insert(Path::new(GEN_DIR).join(name), bytes);
    }
    Ok(out)
}

/// Writes outputs under `root`, creating directories; removes stale generated parts.
pub fn write(root: &Path, outputs: &Outputs) -> Result<(), String> {
    for (rel, bytes) in outputs {
        let path = root.join(rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let gen = root.join(GEN_DIR);
    let owns_gen = outputs.keys().any(|p| p.starts_with(GEN_DIR));
    if let (true, Ok(entries)) = (owns_gen, std::fs::read_dir(&gen)) {
        for entry in entries.flatten() {
            let rel = Path::new(GEN_DIR).join(entry.file_name());
            if !outputs.contains_key(&rel) {
                std::fs::remove_file(entry.path()).map_err(|e| format!("{}: {e}", rel.display()))?;
            }
        }
    }
    Ok(())
}

/// Compares outputs with the files under `root`: the list of differing paths (empty = up to date).
pub fn diff(root: &Path, outputs: &Outputs) -> Vec<String> {
    let mut bad = Vec::new();
    for (rel, bytes) in outputs {
        match std::fs::read(root.join(rel)) {
            Ok(on_disk) if &on_disk == bytes => {}
            Ok(_) => bad.push(format!("{} differs", rel.display())),
            Err(_) => bad.push(format!("{} missing", rel.display())),
        }
    }
    bad
}
