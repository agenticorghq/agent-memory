//! T1 (round 27): a session record's thread fields in the JSON export, written only when set so
//! exports without threads are unchanged.

use serde_json::Value;

use agent_memory_core::model::thread::{ForkOf, SessionKind, ThreadMeta};

use super::{put, In, Obj, R};

pub(super) fn put_thread(o: &mut Obj, th: &ThreadMeta) {
    if let Some(k) = th.kind {
        put(o, "kind", k.word());
    }
    if let Some(x) = &th.title {
        put(o, "title", x.as_str());
    }
    if let Some(x) = &th.link {
        put(o, "link", x.as_str());
    }
    if let Some(f) = &th.fork_of {
        put(
            o,
            "fork_of",
            serde_json::json!({"session": f.session, "episode": f.episode, "seq": f.seq}),
        );
    }
}

/// T1: a session record's thread fields (absent in exports made before threads).
pub(super) fn session_thread(o: &In) -> R<ThreadMeta> {
    let kind = match o.opt_str("kind")? {
        None => None,
        Some(k) => Some(SessionKind::from_word(&k).ok_or_else(|| format!("unknown session kind {k:?}"))?),
    };
    let fork_of = match o.0.get("fork_of") {
        None | Some(Value::Null) => None,
        Some(Value::Object(f)) => {
            let f = In(f);
            Some(ForkOf {
                session: f.str("session")?,
                episode: f.opt_str("episode")?,
                seq: f.opt_u64("seq")?.map(|s| s as u32),
            })
        }
        Some(_) => return Err("\"fork_of\" is not an object".into()),
    };
    Ok(ThreadMeta {
        kind,
        title: o.opt_str("title")?,
        link: o.opt_str("link")?,
        fork_of,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_fields_round_trip_and_are_absent_when_unset() {
        let th = ThreadMeta {
            kind: Some(SessionKind::Thread),
            title: Some("Billing retry".into()),
            link: Some("agentic-org://conv/c1/thread/m4".into()),
            fork_of: Some(ForkOf {
                session: "main".into(),
                episode: Some("e-0123456789".into()),
                seq: Some(7),
            }),
        };
        let mut o = Obj::new();
        put_thread(&mut o, &th);
        assert_eq!(session_thread(&In(&o)).unwrap(), th);
        let mut empty = Obj::new();
        put_thread(&mut empty, &ThreadMeta::default());
        assert!(empty.is_empty());
        assert_eq!(session_thread(&In(&empty)).unwrap(), ThreadMeta::default());
    }
}
