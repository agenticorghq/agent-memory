//! Request-metadata limits (interfaces §3.1); operation limits live with each operation.

use agent_memory_proto::v1::RequestMeta;

use crate::error::ApiError;

pub const MAX_IDEMPOTENCY_KEY: usize = 128;
pub const MAX_AGENT_ID: usize = 128;
pub const MAX_SESSION_FIELD: usize = 128;
pub const MAX_TRAJECTORY: usize = 128;
pub const MAX_WORKSPACE: usize = 1024;

fn max(field: &str, value: &str, n: usize) -> Result<(), ApiError> {
    if value.len() > n {
        return Err(ApiError::invalid(field, format!("{field} is over {n} bytes")));
    }
    Ok(())
}

/// Checks the metadata every call carries.
pub fn check_meta(meta: &RequestMeta) -> Result<(), ApiError> {
    max("meta.idempotency_key", &meta.idempotency_key, MAX_IDEMPOTENCY_KEY)?;
    max("meta.agent", &meta.agent, MAX_AGENT_ID)?;
    if let Some(s) = &meta.session {
        if s.id.is_empty() {
            return Err(ApiError::invalid("meta.session.id", "a session needs an id"));
        }
        max("meta.session.id", &s.id, MAX_SESSION_FIELD)?;
        for (f, v) in [
            ("meta.session.parent", &s.parent),
            ("meta.session.label", &s.label),
            ("meta.session.model", &s.model),
        ] {
            if let Some(v) = v {
                max(f, v, MAX_SESSION_FIELD)?;
            }
        }
    }
    if let Some(t) = &meta.trajectory {
        max("meta.trajectory", t, MAX_TRAJECTORY)?;
    }
    if let Some(w) = &meta.workspace {
        max("meta.workspace", w, MAX_WORKSPACE)?;
    }
    if let Some(a) = &meta.attribution {
        max("meta.attribution.via", &a.via, MAX_SESSION_FIELD)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_memory_proto::v1::Session;

    #[test]
    fn refuses_oversized_metadata() {
        let ok = RequestMeta {
            idempotency_key: "k".repeat(128),
            ..Default::default()
        };
        assert!(check_meta(&ok).is_ok());
        let bad = RequestMeta {
            idempotency_key: "k".repeat(129),
            ..Default::default()
        };
        assert_eq!(check_meta(&bad).unwrap_err().field.as_deref(), Some("meta.idempotency_key"));
        let bad = RequestMeta {
            session: Some(Session::default()),
            ..Default::default()
        };
        assert_eq!(check_meta(&bad).unwrap_err().field.as_deref(), Some("meta.session.id"));
    }
}
