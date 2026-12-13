use super::*;

#[test]
fn older_snapshots_cannot_reverse_person_erasure_even_under_overwrite() {
    for backend in [BackendChoice::Memory, BackendChoice::Sqlite] {
        let w = world(backend);
        let id = seed(&w, "writer");
        let (old, _) = export_to(&w, &id, "before.export");
        seed_identity(&w, &id);
        let (fresh, before) = export_to(&w, &id, "after.export");
        for policy in ["skip", "overwrite"] {
            let refused = w.cli(&[
                "agent",
                "import",
                "--path",
                old.to_str().unwrap(),
                "--as-agent",
                &id,
                "--policy",
                policy,
            ]);
            assert_eq!(refused.code, 1, "{}", refused.all());
            assert!(refused.err.contains("conflict"), "{}", refused.err);
        }
        let (_, after) = export_to(&w, &id, "refused.export");
        same_records(&before, &after, "a stale import must commit no records");
        let valid = w.cli(&[
            "agent",
            "import",
            "--path",
            fresh.to_str().unwrap(),
            "--as-agent",
            &id,
            "--policy",
            "skip",
        ]);
        assert_eq!(valid.code, 0, "{}", valid.all());
    }
}
