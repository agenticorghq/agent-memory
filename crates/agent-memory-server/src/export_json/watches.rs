//! Portable watchpoint records. A distinct type makes earlier readers reject a scheduled watch.

use agent_memory_core::model::{export::WatchRec, notes::WatchSchedule};
use serde_json::Value;

use super::{id, os, ot, put, t, trust, In, Obj, R};

pub(super) fn encode(o: &mut Obj, w: &WatchRec) {
    put(o, "id", id(&w.id));
    put(o, "on_entity", w.on_entity.as_ref().map_or(Value::Null, id));
    put(o, "on_file_glob", os(&w.on_file_glob));
    put(o, "on_tool", os(&w.on_tool));
    put(o, "text", w.text.as_str());
    put(o, "one_shot", w.one_shot);
    put(o, "trust", w.trust.word());
    put(o, "created_at", t(w.created_at));
    put(o, "created_by", w.created_by.as_str());
    put(o, "done_at", ot(w.done_at));
    if let Some(schedule) = &w.schedule {
        let mut s = Obj::new();
        put(&mut s, "due_at", t(schedule.due_at));
        put(&mut s, "revision", schedule.revision);
        put(&mut s, "acknowledged_at", ot(schedule.acknowledged_at));
        put(&mut s, "cancelled", schedule.cancelled);
        put(o, "schedule", Value::Object(s));
    }
}

pub(super) fn decode(o: &In, scheduled: bool) -> R<WatchRec> {
    let schedule = match o.obj("schedule")? {
        None => None,
        Some(s) => Some(WatchSchedule {
            due_at: s.time("due_at")?,
            revision: s.u64("revision")?,
            acknowledged_at: s.opt_time("acknowledged_at")?,
            cancelled: s.bool("cancelled")?,
        }),
    };
    if scheduled != schedule.is_some() {
        return Err("the watchpoint record type does not match its schedule".into());
    }
    let watch = WatchRec {
        id: o.uuid("id")?,
        on_entity: o.opt_uuid("on_entity")?,
        on_file_glob: o.opt_str("on_file_glob")?,
        on_tool: o.opt_str("on_tool")?,
        text: o.str("text")?,
        one_shot: o.bool("one_shot")?,
        trust: trust(o, "trust")?,
        created_at: o.time("created_at")?,
        created_by: o.str("created_by")?,
        done_at: o.opt_time("done_at")?,
        schedule,
    };
    watch.validate_schedule().map_err(str::to_string)?;
    Ok(watch)
}

#[cfg(test)]
mod tests {
    use crate::export_json::{decode, encode};
    use agent_memory_core::model::export::ExportRecord;
    use agent_memory_core::model::notes::WatchSchedule;
    use agent_memory_core::ports::Uuid;
    use serde_json::{json, Value};

    const LEGACY: &str = concat!(
        r#"{"type":"watchpoint","created_at":"1970-01-01T00:00:00.000Z","created_by":"dev","done_at":null,"#,
        r#""id":"0193a879-c293-7000-8000-000000000001","on_entity":null,"on_file_glob":null,"on_tool":"deploy","#,
        r#""one_shot":true,"text":"Confirm deployment","trust":"agent"}"#,
    );

    #[test]
    fn legacy_watch_shape_is_unchanged() {
        let record = decode(LEGACY).unwrap();
        assert!(matches!(&record, ExportRecord::Watchpoint(w) if w.schedule.is_none()));
        assert_eq!(encode(&record), LEGACY);
    }

    #[test]
    fn scheduled_watch_round_trips_and_rejects_invalid_schedule() {
        let ExportRecord::Watchpoint(mut watch) = decode(LEGACY).unwrap() else {
            unreachable!()
        };
        watch.on_tool = None;
        watch.on_entity = Uuid::parse("0193a879-c293-7000-8000-000000000002");
        watch.done_at = Some(2_000);
        watch.schedule = Some(WatchSchedule {
            due_at: 1_000,
            revision: u64::MAX,
            acknowledged_at: Some(1_200),
            cancelled: true,
        });
        let record = ExportRecord::Watchpoint(watch);
        let line = encode(&record);
        assert!(line.starts_with(r#"{"type":"scheduled_watchpoint","#));
        assert_eq!(decode(&line).unwrap(), record);
        let valid: Value = serde_json::from_str(&line).unwrap();
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("schedule");
        assert!(decode(&missing.to_string()).is_err());
        let mut wrong_type = valid.clone();
        wrong_type["type"] = json!("watchpoint");
        assert!(decode(&wrong_type.to_string()).is_err());
        for (field, value) in [
            ("due_at", Value::Null),
            ("revision", json!(0)),
            ("acknowledged_at", json!("1970-01-01T00:00:00.000Z")),
            ("cancelled", json!("true")),
        ] {
            let mut invalid = valid.clone();
            invalid["schedule"][field] = value;
            assert!(decode(&invalid.to_string()).is_err(), "{field}");
        }
        for (field, value) in [("on_entity", Value::Null), ("on_tool", json!("deploy")), ("done_at", Value::Null)] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(decode(&invalid.to_string()).is_err(), "{field}");
        }
    }
}
