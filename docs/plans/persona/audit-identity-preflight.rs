// Append to persona/audit/tests.rs in a throwaway preflight export only.
// Walk generated API inputs, including nested authors. Do not replay or
// print the history. Authoring errors should leave the questions sealed.
#[test]
fn audit_setup_identities_obey_the_entity_link_contract() {
    fn check(value: &serde_json::Value, found: &mut usize) {
        match value {
            serde_json::Value::Object(fields) => {
                for (field, child) in fields {
                    if field == "identity" && !child.is_null() {
                        let valid = child.as_str().is_some_and(|s| {
                            let s = s.trim();
                            agent_memory_core::text::is_identity(s)
                                && s.len() <= 161
                                && s.split_once(':').is_some_and(|(_, id)| id.len() <= 128)
                        });
                        assert!(valid, "invalid audit identity in generated request");
                        *found += 1;
                    } else {
                        check(child, found);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    check(item, found);
                }
            }
            _ => {}
        }
    }

    for persona in 0..SCENES.len() {
        let (history, _) = generate(42, persona, 0);
        let mut found = 0;
        for step in history.steps {
            check(&step.input, &mut found);
        }
        assert!(found > 0, "missing audit identity setup");
    }
}
