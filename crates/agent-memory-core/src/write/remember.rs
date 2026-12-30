//! `remember` (interfaces §8.1): acknowledged at intake, durable and lexically searchable; the
//! pipeline encodes, appraises, links and consolidates in the background.

use agent_memory_proto::v1::{RememberInput, RememberOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::memory::Origin;
use crate::runtime::lanes::Priority;

use super::intake;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RememberInput = decode_input(input)?;
    ctx.set_input(&input);
    crate::runtime::backpressure::admit(ctx, crate::runtime::backpressure::WriteClass::Remember)?;
    let prepared = intake::prepare(ctx, &input, Origin::Remember, None, "")?;
    let redactions = prepared.redactions;
    let now = ctx.now;
    let said = format!("{}\n{}", input.text, input.detail.as_deref().unwrap_or_default());
    let written_ref = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let written_ref_in = written_ref.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| {
        let id = prepared.memory.memory.id.hyphenated();
        let (written, superseded, _) = intake::apply(txn, prepared, now)?;
        if let Ok(mut slot) = written_ref_in.lock() {
            *slot = Some(written.r#ref.clone());
        }
        let out = RememberOutput {
            written: vec![written],
            superseded,
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![id],
        })
    })?;
    let mut out = applied.output(revision);
    let text = match written_ref.lock().ok().and_then(|mut s| s.take()) {
        Some(r) => {
            if !ctx.meta.dry_run {
                ctx.engine.recently_deleted.saved(ctx.agent()?, now, &said);
            }
            format!("ok {r}\n")
        }
        None => {
            let written = RememberOutput::decode(out.data.as_slice()).unwrap_or_default();
            format!(
                "ok {}\n",
                written.written.iter().map(|w| w.r#ref.as_str()).collect::<Vec<_>>().join(" ")
            )
        }
    };
    out.text = Some(text);
    out.note_redactions(redactions);
    Ok(out)
}
