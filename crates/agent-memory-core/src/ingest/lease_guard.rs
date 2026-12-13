//! The durable privacy fence shared by all model worker leases.

use serde_json::Value;

use crate::error::ApiError;
use crate::model::forget::{privacy_epoch, PRIVACY_EPOCH_KEY};
use crate::ports::Uuid;
use crate::storage::{JobKind, JobOutcome, Lease, Millis, ReadTxn, WriteTxn};

pub(super) const FORGOTTEN: &str = "content was forgotten since the claim (privacy epoch changed)";
const MISSING: &str = "the local ids of this claim were not recorded";
const MALFORMED: &str = "the recorded local ids of this claim are malformed";

pub(super) fn record(txn: &mut dyn WriteTxn, lease: &Lease, refs: &str, epoch: Option<u64>) -> Result<(), ApiError> {
    let mut refs: serde_json::Map<String, Value> =
        serde_json::from_str(refs).map_err(|_| ApiError::internal("invalid worker claim mapping"))?;
    refs.insert(PRIVACY_EPOCH_KEY.into(), Value::from(epoch.unwrap_or_default()));
    if !txn.set_job_payload(lease.job, &lease.token, &Value::Object(refs).to_string())? {
        return Err(lost());
    }
    Ok(())
}

/// A pre-upgrade episode map carries its own explicit epoch as a string. Other legacy maps carry
/// no epoch and can only be used in a pristine store. Source validation remains separate.
pub(super) fn stale_reason(txn: &dyn ReadTxn, lease: &Lease, refs: Option<&str>) -> Result<Option<&'static str>, ApiError> {
    let current_epoch = privacy_epoch(txn)?;
    let Some(refs) = refs else { return Ok(Some(MISSING)) };
    let Ok(map) = serde_json::from_str::<serde_json::Map<String, Value>>(refs) else {
        return Ok(Some(MALFORMED));
    };
    if map.get("token").and_then(Value::as_str) != Some(lease.token.as_str()) {
        return Ok(Some("the recorded local ids belong to another claim"));
    }
    let recorded = match map.get(PRIVACY_EPOCH_KEY) {
        Some(epoch) => match epoch.as_u64() {
            Some(epoch) => Some(epoch),
            None => return Ok(Some(MALFORMED)),
        },
        None if lease.kind == JobKind::Extract => match map.get("epoch") {
            None => None,
            Some(Value::String(epoch)) if epoch.is_empty() => None,
            Some(Value::String(epoch)) if epoch.bytes().all(|b| b.is_ascii_digit()) => match epoch.parse() {
                Ok(epoch) => Some(epoch),
                Err(_) => return Ok(Some(MALFORMED)),
            },
            Some(_) => return Ok(Some(MALFORMED)),
        },
        None => None,
    };
    if let Some(recorded) = recorded {
        if recorded != current_epoch.unwrap_or_default() {
            return Ok(Some(FORGOTTEN));
        }
    } else if current_epoch.is_some() || !txn.forget_logs()?.is_empty() {
        return Ok(Some(FORGOTTEN));
    }

    let uuid = |v: &Value| v.as_str().and_then(Uuid::parse).is_some();
    let well_formed = if lease.kind == JobKind::Extract {
        let pairs = |key| map.get(key).and_then(Value::as_array);
        map.get("episode").and_then(Value::as_u64).is_some()
            && map.get("occurred_at").and_then(Value::as_i64).is_some()
            && map
                .get("messages")
                .and_then(Value::as_u64)
                .is_some_and(|count| u32::try_from(count).is_ok())
            && map.get("source_digest").and_then(Value::as_str).is_some()
            && pairs("current").is_some_and(|rows| {
                rows.iter().all(|row| matches!(row.as_array().map(Vec::as_slice), Some([local, id]) if local.is_string() && uuid(id)))
            })
            && pairs("entities").is_some_and(|rows| {
                rows.iter().all(|row| {
                    matches!(row.as_array().map(Vec::as_slice), Some([local, reference, id]) if local.is_string() && reference.is_string() && (uuid(id) || id.is_null()))
                })
            })
    } else {
        map.get("current")
            .and_then(Value::as_object)
            .is_some_and(|ids| ids.values().all(uuid))
    };
    Ok((!well_formed).then_some(MALFORMED))
}

pub(super) fn lost() -> ApiError {
    ApiError::conflict("the lease was lost").field("lease")
}

pub(super) fn retry(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis, why: &str) -> Result<(), ApiError> {
    let outcome = JobOutcome::Failed {
        error: format!("stale_refs: {why}"),
        retry_at: Some(now),
    };
    if !txn.finish(lease.job, &lease.token, &outcome)? {
        return Err(lost());
    }
    Ok(())
}
