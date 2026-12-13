use super::{items, Caller, ErrorCode, Mode, Observation, Replay, Reply, Step, AGENT};
use serde_json::{json, Value};
use std::time::Instant;

struct Claim {
    job: String,
    lease: String,
}

impl Replay<'_> {
    pub(super) fn erasure_race(&self, step: &Step, out: &mut Observation) -> Result<(), String> {
        // Earlier corpus episodes are intentionally worker-free. Only this store enrolls episodes
        // for extraction, so every claim is attributable to a capture in this race.
        let mut race = Self::create(self.options, self.mode, step.at_ms, true)?;
        race.run_erasure(&step.input, out)
    }

    fn run_erasure(&mut self, input: &Value, out: &mut Observation) -> Result<(), String> {
        let person = &input["person"];
        let identity = nonempty(&person["identity"], "erasure race requires a person identity")?;
        let name = nonempty(&person["name"], "erasure race requires a person name")?;
        let alias = nonempty(&person["aliases"][0], "erasure race requires a person alias")?;
        let private = nonempty(&input["private_message"], "erasure race requires a private message")?;
        let phrase = nonempty(&input["phrase"], "erasure race requires a private phrase")?;
        let fact = nonempty(&input["independent_fact"], "erasure race requires an independent fact")?;
        let other = nonempty(&input["independent_message"], "erasure race requires an independent message")?;

        let admin = Caller::admin("adm_persona");
        let agent = Caller::agent(AGENT, "dev_persona");
        self.erasure_data(&admin, "EntityLink", person.clone())?;
        let remembered = self.erasure_data(&agent, "Remember", json!({"kind": "fact", "text": fact}))?;
        let fact_ref = nonempty(&remembered["written"][0]["ref"], "Remember omitted the independent fact ref")?;

        let captured = self.erasure_data(
            &agent,
            "Capture",
            episode(json!({"role": "user", "text": private, "author": {"identity": identity, "name": name, "kind": "person"}})),
        )?;
        let private_ref = nonempty(&captured["accepted"][0]["episode"], "Capture omitted the private episode ref")?;
        let alias_query = json!({"entity": alias, "sections": ["profile"]});
        let resolved = self.erasure_data(&agent, "About", alias_query.clone())?;
        if resolved["entity"]["name"] != name || resolved["resolved_by"] != "alias" {
            return Err("About did not resolve the alias to the person before erasure".into());
        }
        let before = self.erasure_data(&agent, "Recall", recall(phrase))?;
        if !items(before.get("evidence")).any(|row| row["episode"] == private_ref && row["seq"].as_u64().unwrap_or(0) == 0) {
            return Err("Recall did not retrieve the captured private evidence before erasure".into());
        }
        let stale_claim = self.claim_episode(&admin, private)?;

        // Leave an independent episode queued across the forget. It will be claimed only after
        // the forget completes, while the private job still has its original outstanding lease.
        self.erasure_data(&agent, "Capture", episode(json!({"role": "user", "text": other})))?;
        let forgotten = self.erasure_data(
            &admin,
            "Forget",
            json!({"person": {"person": identity}, "reason": "The volunteer requested removal of their personal information."}),
        )?;
        let person = &forgotten["people"][0];
        if person["agent_id"] != AGENT || !person["error"].is_null() || !matches!(person["state"].as_str(), Some("queued" | "completed")) {
            return Err("Forget did not acknowledge the person erasure".into());
        }
        let placeholder = nonempty(&person["placeholder"], "Forget omitted the erasure placeholder")?;
        self.settle()?;
        if self.mode == Mode::Reopened {
            self.reopen()?;
        }
        // About by this reference is available only after the erasure finishes.
        let completed = self.erasure_data(&agent, "About", json!({"entity": placeholder, "sections": ["profile"]}))?;
        if completed["entity"]["ref"] != placeholder {
            return Err("About did not confirm the completed erasure".into());
        }

        let fresh_claim = self.claim_episode(&admin, other)?;
        if fresh_claim.job == stale_claim.job {
            return Err("the control episode does not have an independent job".into());
        }
        let started = Instant::now();
        let stale = self.submit_episode(&admin, &stale_claim, private);
        out.elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let refused = stale_refs(&stale);
        record(out, "stale extraction refused", refused);
        if !refused {
            let code = stale.code.map_or("OK", |code| code.as_str_name());
            out.diagnostics.push(format!("unexpected stale submit result {code}"));
        }
        let fresh = self.submit_episode(&admin, &fresh_claim, other);
        let fresh_envelope = fresh.to_amp_json().to_value();
        let fresh_data = &fresh_envelope["data"];
        let applied = fresh.ok() && fresh_data["memories"].as_u64() == Some(1) && items(fresh_data.get("rejected")).next().is_none();

        if self.mode != Mode::Immediate {
            self.settle()?;
        }
        let absent_alias = self.erasure_call(&agent, "About", alias_query);
        let alias_gone = absent_alias.code == Some(ErrorCode::NotFound)
            && absent_alias.raw().error.is_some_and(|e| e.field.as_deref() == Some("entity"));
        record(out, "alias no longer resolves", alias_gone);

        let needles = [alias.to_lowercase(), phrase.to_lowercase(), name.to_lowercase()];
        let mut absent = true;
        for query in [alias, phrase] {
            let read = self.erasure_call(&agent, "Recall", recall(query));
            let data = checked_data("Recall", &read)?;
            absent &= !read.raw().meta.is_some_and(|meta| meta.truncated)
                && !items(data.get("evidence")).any(|row| row["episode"] == private_ref)
                && !contains_private(&data, &needles)
                && !read.rendered.as_deref().is_some_and(|text| contains_phrase(text, &needles));
        }
        record(out, "private evidence absent", absent);

        let after = self.erasure_data(&agent, "Get", json!({"refs": [fact_ref]}))?;
        let survived = items(after.get("memories")).any(|row| row["ref"] == fact_ref && row["text"] == fact && row["status"] == "active");
        record(out, "independent fact retained", survived);
        let control = self.erasure_data(&agent, "Recall", recall(other))?;
        let retrieved = items(control.get("memories")).any(|row| row["text"] == other);
        record(out, "independent extraction applied", applied && retrieved);
        Ok(())
    }

    fn erasure_call(&self, caller: &Caller, method: &str, input: Value) -> Reply {
        let request = json!({"meta": {"agent": AGENT, "session": {"id": "session-1"}, "render": "text"}, "input": input});
        self.call(caller, method, &request.to_string())
    }

    fn erasure_data(&self, caller: &Caller, method: &str, input: Value) -> Result<Value, String> {
        checked_data(method, &self.erasure_call(caller, method, input))
    }

    fn claim_episode(&self, caller: &Caller, source: &str) -> Result<Claim, String> {
        let data = self.erasure_data(
            caller,
            "ExtractClaim",
            json!({"worker": "persona-worker", "kinds": ["episode"], "agents": [AGENT], "max": 1, "lease_ms": 60000}),
        )?;
        let Some([job]) = data["jobs"].as_array().map(Vec::as_slice) else {
            return Err("ExtractClaim did not return exactly one episode job".into());
        };
        let prompt = job["input_json"]
            .as_str()
            .and_then(|input| serde_json::from_str::<Value>(input).ok())
            .ok_or("ExtractClaim did not return a job input")?;
        if job["agent_id"] != AGENT
            || job["kind"] != "episode"
            || job["schema"] != "episode-extraction/1"
            || !matches!(prompt["messages"].as_array().map(Vec::as_slice), Some([message]) if message["text"] == source && message["i"] == 0)
        {
            return Err("ExtractClaim did not lease the captured source".into());
        }
        Ok(Claim {
            job: nonempty(&job["job"], "ExtractClaim omitted the job ID")?.into(),
            lease: nonempty(&job["lease"], "ExtractClaim omitted the lease token")?.into(),
        })
    }

    fn submit_episode(&self, caller: &Caller, claim: &Claim, text: &str) -> Reply {
        let payload = json!({
            "entities": [], "rule_proposals": [], "feedback": [], "opinion_updates": [], "watchpoints": [],
            "memories": [{"text": text, "kind": "fact", "about": [], "subject": null, "predicate": null,
                          "object": null, "confidence": 0.95, "valid_from": null, "valid_to": null,
                          "time_bounded": false, "stack": null, "evidence": [0], "supersedes": []}],
        });
        self.erasure_call(
            caller,
            "ExtractSubmit",
            json!({"job": claim.job, "lease": claim.lease, "payload_json": payload.to_string(),
                   "extractor": {"model": "persona-fixture", "version": "1"}}),
        )
    }
}

fn episode(message: Value) -> Value {
    json!({"events": [{"episode": {"messages": [message]}}]})
}

fn recall(query: &str) -> Value {
    json!({"query": query, "k": 10, "max_tokens": 2400, "include": {"episodes": true, "memories": true}})
}

fn nonempty<'a>(value: &'a Value, error: &str) -> Result<&'a str, String> {
    value.as_str().filter(|s| !s.is_empty()).ok_or_else(|| error.into())
}

fn checked_data(method: &str, reply: &Reply) -> Result<Value, String> {
    if let Some(code) = reply.code {
        // Errors can include source text, the submitted request, or opaque credentials.
        return Err(format!("{method} failed with {}", code.as_str_name()));
    }
    let data = reply.to_amp_json().to_value()["data"].clone();
    if !data.is_object() {
        return Err(format!("{method} omitted its response data"));
    }
    Ok(data)
}

fn stale_refs(reply: &Reply) -> bool {
    reply.code == Some(ErrorCode::Conflict)
        && reply
            .raw()
            .error
            .is_some_and(|e| e.field.as_deref() == Some("job") && e.message.starts_with("stale_refs: "))
}

fn contains_private(value: &Value, needles: &[String]) -> bool {
    match value {
        Value::Object(object) => object.values().any(|value| contains_private(value, needles)),
        Value::Array(values) => values.iter().any(|value| contains_private(value, needles)),
        Value::String(text) => contains_phrase(text, needles),
        _ => false,
    }
}

fn contains_phrase(text: &str, needles: &[String]) -> bool {
    let text = text.to_lowercase();
    needles.iter().any(|needle| text.contains(needle))
}

fn record(out: &mut Observation, check: &str, observed: bool) {
    if observed {
        out.surfaces.push(("erasure race".into(), check.into()));
    }
}
