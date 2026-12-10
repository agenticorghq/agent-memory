//! C4b through the engine on both backends ([plan](../../../docs/plans/p2.md)): rules from an
//! `admin` document are adopted or proposed per the source's rule policy, only with a verbatim
//! quote of hash-verified text; re-reading is idempotent and retracts a rule whose quote is gone;
//! `rule confirm` activates a suggestion; `rule add --source` anchors a rule; `source changed`
//! fans the stale marks out to every store that read the document (ingestion §9.2, §9.4).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const OTHER: &str = "agt2";
const URI: &str = "https://wiki.example/docs/engineering-handbook.md";
const DEPLOY: &str = "Billing is never deployed on Fridays. Every billing deploy runs a 30-minute canary.";
const FRIDAY: &str = "Billing is never deployed on Fridays.";
const CANARY: &str = "Every billing deploy runs a 30-minute canary.";

fn h(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

struct Fx {
    engine: Arc<Engine>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock, Arc::new(SeqIds::new(9)));
    let f = Fx {
        engine: Arc::new(engine),
        _dir: inst.dir,
    };
    for a in [AGENT, OTHER] {
        f.admin("AgentCreate", json!({}), json!({"agent_id": a, "display_name": "A"}));
    }
    f
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

fn friday_rule() -> Value {
    json!({"text": "Never deploy billing on a Friday", "polarity": "forbid", "target": "Billing", "quote": FRIDAY})
}

fn canary_rule() -> Value {
    json!({"text": "Run the 30-minute canary for every billing deploy", "polarity": "require", "target": "Billing", "quote": CANARY})
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn admin(&self, method: &str, meta: Value, input: Value) -> Value {
        let r = self.call(&Caller::admin("adm"), method, json!({"meta": meta, "input": input}));
        assert!(r["error"].is_null(), "{method}: {r}");
        r["data"].clone()
    }

    fn read(&self, agent: &str, text: &str, authority: &str, policy: &str) -> Value {
        self.admin(
            "SourceRead",
            json!({"agent": agent}),
            json!({"uri": URI, "content_hash": h(text), "kind": "document", "authority": authority,
                   "rule_policy": policy, "chunks": [{"anchor": "#deploy", "hash": h(text)}]}),
        )
    }

    /// Claims the agent's `#deploy` job and submits `rules` with `text` as the chunk.
    fn project(&self, text: &str, rules: Value) -> Value {
        self.project_raw(text, json!({"memories": [], "rules": rules}))
    }

    /// Claims the jobs and submits `payload` for `#deploy` with `text` as the chunk.
    fn project_raw(&self, text: &str, payload: Value) -> Value {
        let d = self.admin(
            "ExtractClaim",
            json!({}),
            json!({"worker": "w1", "kinds": ["projection"], "max": 8}),
        );
        let jobs = d["jobs"].as_array().unwrap().clone();
        let mut out = Value::Null;
        for j in &jobs {
            let input: Value = serde_json::from_str(j["input_json"].as_str().unwrap()).unwrap();
            let anchor = input["chunks"][0]["anchor"].as_str().unwrap().to_string();
            let (payload, chunk) = if anchor == "#deploy" {
                (payload.clone(), text)
            } else {
                (json!({"memories": []}), "whole")
            };
            let r = self.admin(
                "ExtractSubmit",
                json!({}),
                json!({"job": j["job"], "lease": j["lease"], "payload_json": payload.to_string(),
                       "extractor": {"model": "m", "version": "1"}, "chunks": [{"anchor": anchor, "text": chunk}]}),
            );
            if anchor == "#deploy" {
                out = r;
            }
        }
        out
    }

    /// The agent's rules, proposed ones included: (text, status).
    fn rules(&self, agent: &str) -> Vec<(String, String, String)> {
        let r = self.call(
            &Caller::agent(agent, "dev"),
            "RuleList",
            json!({"meta": {"agent": agent}, "input": {"include_proposed": true}}),
        );
        let mut v: Vec<(String, String, String)> = r["data"]["rules"]
            .as_array()
            .unwrap_or_else(|| panic!("{r}"))
            .iter()
            .map(|m| {
                (
                    m["text"].as_str().unwrap().to_string(),
                    m["status"].as_str().unwrap().to_string(),
                    m["ref"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        v.sort();
        v
    }

    fn stale(&self, agent: &str) -> Vec<bool> {
        let store = self.engine.store(agent).unwrap().unwrap();
        let txn = store.read().unwrap();
        let s = txn.source_by_uri(URI).unwrap().unwrap();
        let mut q = agent_memory_core::model::query::MemoryQuery::new(agent_memory_core::model::query::MemoryFilter::current(T0));
        q.source = Some(s.rid);
        q.limit = 100;
        txn.query(&q).unwrap().items.iter().map(|m| m.stale).collect()
    }
}

/// `adopt` stores an active admin rule; `propose` a suggestion that `rule confirm` activates.
#[test]
fn admin_documents_adopt_or_propose_rules() {
    both(|k| {
        let f = fx(k);
        f.read(AGENT, DEPLOY, "admin", "adopt");
        let r = f.project(DEPLOY, json!([friday_rule()]));
        assert_eq!(r["proposals"], 0, "{k:?}: adopted, not proposed: {r}");
        let rules = f.rules(AGENT);
        assert_eq!(rules.len(), 1, "{k:?}: {rules:?}");
        assert_eq!(
            (rules[0].0.as_str(), rules[0].1.as_str()),
            ("Never deploy billing on a Friday", "active"),
            "{k:?}"
        );

        f.read(OTHER, DEPLOY, "admin", "propose");
        let r = f.project(DEPLOY, json!([friday_rule()]));
        assert_eq!(r["proposals"], 1, "{k:?}: {r}");
        let rules = f.rules(OTHER);
        assert_eq!(rules[0].1, "proposed", "{k:?}: {rules:?}");
        let c = f.admin("RuleConfirm", json!({"agent": OTHER}), json!({"ref": rules[0].2}));
        assert_eq!(c["rule"]["status"], "active", "{k:?}: {c}");
        assert_eq!(f.rules(OTHER)[0].1, "active", "{k:?}");
        let again = f.call(
            &Caller::admin("adm"),
            "RuleConfirm",
            json!({"meta": {"agent": OTHER}, "input": {"ref": rules[0].2}}),
        );
        assert_eq!(again["error"]["code"], "conflict", "{k:?}: only a suggestion: {again}");
    });
}

/// A non-admin source, policy `ignore`, or a quote the verified text does not hold yields nothing.
#[test]
fn rules_need_an_admin_source_and_a_verified_quote() {
    both(|k| {
        let f = fx(k);
        f.read(AGENT, DEPLOY, "system", "adopt");
        let r = f.project(DEPLOY, json!([friday_rule()]));
        assert_eq!(
            (r["proposals"].clone(), r["rejected"][0]["path"].clone()),
            (json!(0), json!("rules[0]")),
            "{k:?}: {r}"
        );
        f.read(OTHER, DEPLOY, "admin", "ignore");
        let r = f.project(DEPLOY, json!([friday_rule()]));
        assert_eq!(r["proposals"], 0, "{k:?}: {r}");
        // Raising the policy re-projects the section and `#`, but the worker's text does not match the
        // registered hash, so the quote verifies nothing.
        let out = f.read(AGENT, DEPLOY, "admin", "adopt");
        assert_eq!(out["diff"]["jobs"], 2, "{k:?}: {out}");
        let r = f.project("Billing is never deployed on Fridays. Changed.", json!([friday_rule()]));
        assert_eq!(r["proposals"], 0, "{k:?}: {r}");
        // The same policy again queues nothing.
        let out = f.read(AGENT, DEPLOY, "admin", "adopt");
        assert_eq!(out["diff"]["jobs"], 0, "{k:?}: {out}");
        assert!(f.rules(AGENT).is_empty() && f.rules(OTHER).is_empty(), "{k:?}");
    });
}

/// A re-read that yields the same rule leaves it; one whose quote is gone retracts it.
#[test]
fn rereading_is_idempotent_and_retracts_gone_quotes() {
    both(|k| {
        let f = fx(k);
        f.read(AGENT, DEPLOY, "admin", "adopt");
        f.project(DEPLOY, json!([friday_rule(), canary_rule()]));
        assert_eq!(f.rules(AGENT).len(), 2, "{k:?}");
        // The same text again (a changed whole-document hash queues only `#`): queue it by hand.
        let changed = format!("{CANARY} Hotfixes skip it.");
        f.read(AGENT, &changed, "admin", "adopt");
        let r = f.project(&changed, json!([canary_rule()]));
        assert_eq!(r["proposals"], 0, "{k:?}: the canary rule is already held: {r}");
        let rules = f.rules(AGENT);
        assert_eq!(rules.len(), 1, "{k:?}: the Friday quote is gone: {rules:?}");
        assert!(rules[0].0.contains("canary"), "{k:?}");
    });
}

/// `rule add --source` anchors the rule; the source shows up in `about`.
#[test]
fn rule_add_takes_a_source() {
    both(|k| {
        let f = fx(k);
        let r = f.admin(
            "RuleAdd",
            json!({"agent": AGENT}),
            json!({"rule": {"text": "Never deploy billing on a Friday", "polarity": "forbid", "target": "Billing",
                            "source": {"uri": URI, "anchor": "deploy"}}}),
        );
        let store = f.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let s = txn.source_by_uri(URI).unwrap().expect("the source is registered");
        let rules = txn.rules(None).unwrap();
        let m = rules.iter().find(|m| m.r#ref == r["rule"]["ref"].as_str().unwrap()).unwrap();
        let src = m.source.as_ref().unwrap();
        assert_eq!((src.source, src.anchor.as_str()), (s.rid, "#deploy"), "{k:?}");
    });
}

/// `source changed` marks every reader's memories stale; `reread` queues the projection again,
/// otherwise the next `source read` does.
#[test]
fn source_changed_fans_out() {
    both(|k| {
        let f = fx(k);
        for a in [AGENT, OTHER] {
            f.read(a, DEPLOY, "none", "ignore");
            let d = f.admin(
                "ExtractClaim",
                json!({}),
                json!({"worker": "w1", "kinds": ["projection"], "max": 8}),
            );
            for j in d["jobs"].as_array().unwrap() {
                let input: Value = serde_json::from_str(j["input_json"].as_str().unwrap()).unwrap();
                let anchor = input["chunks"][0]["anchor"].as_str().unwrap().to_string();
                let (payload, text) = if anchor == "#deploy" {
                    (json!({"memories": [{"text": "Billing deploys need a 30-minute canary."}]}), DEPLOY)
                } else {
                    (json!({"memories": []}), "whole")
                };
                f.admin(
                    "ExtractSubmit",
                    json!({}),
                    json!({"job": j["job"], "lease": j["lease"], "payload_json": payload.to_string(),
                           "extractor": {"model": "m", "version": "1"}, "chunks": [{"anchor": anchor, "text": text}]}),
                );
            }
        }
        let changed = "Billing deploys run a 45-minute canary.";
        let out = f.admin(
            "SourceChanged",
            json!({}),
            json!({"uri": URI, "content_hash": h(changed), "chunks": [{"anchor": "#deploy", "hash": h(changed)}]}),
        );
        assert_eq!(out["agents"].as_array().unwrap().len(), 2, "{k:?}: {out}");
        assert_eq!(out["stale_memories"], 2, "{k:?}: {out}");
        assert_eq!(f.stale(AGENT), vec![true], "{k:?}");
        let d = f.admin(
            "ExtractClaim",
            json!({}),
            json!({"worker": "w1", "kinds": ["projection"], "max": 8}),
        );
        assert!(d["jobs"].as_array().unwrap().is_empty(), "{k:?}: no reread asked: {d}");
        // The agent's next read projects the changed section and the whole document.
        let out = f.read(AGENT, changed, "none", "ignore");
        assert_eq!(
            (out["diff"]["changed"].clone(), out["diff"]["jobs"].clone()),
            (json!(["#deploy"]), json!(2)),
            "{k:?}: {out}"
        );
        // With reread the other store queues its jobs at once.
        let again = "Billing deploys run a 60-minute canary.";
        let out = f.admin(
            "SourceChanged",
            json!({}),
            json!({"uri": URI, "content_hash": h(again), "chunks": [{"anchor": "#deploy", "hash": h(again)}], "reread": true}),
        );
        assert_eq!(out["agents"][0]["effect"], "reread", "{k:?}: {out}");
        let d = f.admin(
            "ExtractClaim",
            json!({}),
            json!({"worker": "w2", "kinds": ["projection"], "max": 8}),
        );
        assert!(d["jobs"].as_array().unwrap().len() >= 2, "{k:?}: {d}");
    });
}

/// Review fixes: a policy raised to `adopt` activates the suggestions; a payload without `rules`
/// or a re-projection of the same text retracts nothing; a quote without its full stop keeps the
/// rule; an admin's retraction sticks; a removed section or a lowered policy ends the rules.
#[test]
fn rule_lifecycle_follows_the_source_and_the_admin() {
    both(|k| {
        let f = fx(k);
        f.read(AGENT, DEPLOY, "admin", "propose");
        f.project(DEPLOY, json!([friday_rule(), canary_rule()]));
        let rules = f.rules(AGENT);
        assert!(rules.iter().all(|r| r.1 == "proposed") && rules.len() == 2, "{k:?}: {rules:?}");
        // Raised to adopt with the same text: the sections and `#` are projected again.
        let out = f.read(AGENT, DEPLOY, "admin", "adopt");
        assert_eq!(out["diff"]["jobs"], 2, "{k:?}: {out}");
        let mut friday = friday_rule();
        friday["quote"] = json!("Billing is never deployed on Fridays");
        f.project(DEPLOY, json!([friday]));
        let rules = f.rules(AGENT);
        assert_eq!(rules.len(), 2, "{k:?}: the same text keeps the canary rule: {rules:?}");
        let friday_row = rules.iter().find(|r| r.0.contains("Friday")).unwrap().clone();
        assert_eq!(friday_row.1, "active", "{k:?}: adopt activates the suggestion");
        // A changed section whose payload lists no rules retracts nothing.
        let changed = format!("{DEPLOY} Hotfixes too.");
        f.read(AGENT, &changed, "admin", "adopt");
        f.project_raw(&changed, json!({"memories": []}));
        assert_eq!(f.rules(AGENT).len(), 2, "{k:?}");
        // An admin retracts the Friday rule; the next projection does not bring it back.
        f.admin("RuleRetract", json!({"agent": AGENT}), json!({"ref": friday_row.2}));
        let again = format!("{changed} And again.");
        f.read(AGENT, &again, "admin", "adopt");
        f.project(&again, json!([friday_rule(), canary_rule()]));
        let rules = f.rules(AGENT);
        assert_eq!(rules.len(), 1, "{k:?}: {rules:?}");
        assert!(rules[0].0.contains("canary"), "{k:?}");
        // Lowered to ignore: the document's rules end.
        f.read(AGENT, &again, "admin", "ignore");
        assert!(f.rules(AGENT).is_empty(), "{k:?}");
        // A removed section takes its suggestions with it.
        f.read(OTHER, DEPLOY, "admin", "propose");
        f.project(DEPLOY, json!([friday_rule()]));
        assert_eq!(f.rules(OTHER).len(), 1, "{k:?}");
        f.admin(
            "SourceRead",
            json!({"agent": OTHER}),
            json!({"uri": URI, "content_hash": h("other"), "kind": "document", "authority": "admin",
                   "rule_policy": "propose", "chunks": [{"anchor": "#review", "hash": h("other")}]}),
        );
        assert!(f.rules(OTHER).is_empty(), "{k:?}");
    });
}
