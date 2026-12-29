//! Route a call to its operation's handler. Operations not built in this milestone answer
//! `unsupported` (after authorization, so roles and agent binding hold for every method).

use super::{not_built, Ctx, Output};
use crate::error::ApiError;
use crate::{identity, read, write};

pub fn route(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    match ctx.spec.name {
        "Remember" => write::remember::handle(ctx, input),
        "Forget" => write::forget::handle(ctx, input),
        "Capture" => write::capture::handle(ctx, input),
        "Reconcile" => write::reconcile_call::handle(ctx, input),
        "Feedback" => write::feedback::handle(ctx, input),
        // Round 22: reflect in record mode (the prompt mode is P2).
        "Reflect" => write::reflect::handle(ctx, input),
        #[cfg(feature = "extraction")]
        "Schema" => crate::ingest::worker::schema_op(ctx, input),
        #[cfg(feature = "extraction")]
        "ExtractClaim" => crate::ingest::worker::claim(ctx, input),
        #[cfg(feature = "extraction")]
        "ExtractRenew" => crate::ingest::worker::renew(ctx, input),
        #[cfg(feature = "extraction")]
        "ExtractSubmit" => crate::ingest::worker::submit(ctx, input),
        #[cfg(feature = "extraction")]
        "ExtractFail" => crate::ingest::worker::fail(ctx, input),
        "Revise" => write::revise::handle(ctx, input),
        // C2
        "TrajectoryResolve" => write::trajectory::resolve_handle(ctx, input),
        // C3
        "EpochBump" => write::epochs::bump_handle(ctx, input),
        // C4a2
        "SourceRead" => write::source_read::handle(ctx, input),
        "SourceChanged" => write::source_changed::handle(ctx, input),
        "RuleAdd" => write::rules::add(ctx, input),
        "RuleRetract" => write::rules::retract(ctx, input),
        // C4b
        "RuleConfirm" => write::rules::confirm(ctx, input),
        "RuleList" => read::rules::list(ctx, input),
        "Review" => read::review::handle(ctx, input),
        "Get" => read::get::handle(ctx, input),
        "List" => read::list::handle(ctx, input),
        "Check" => read::check::handle(ctx, input),
        "Recall" => read::recall::handle(ctx, input),
        "About" => read::about::handle(ctx, input),
        "Relations" => read::relations::handle(ctx, input),
        "Context" => read::context::handle(ctx, input),
        // P1a-A9
        "NoteGet" => write::notes::get(ctx, input),
        "NoteSet" => write::notes::set(ctx, input),
        "NoteAppend" => write::notes::append(ctx, input),
        "NoteClear" => write::notes::clear(ctx, input),
        "NoteCommit" => write::notes::commit(ctx, input),
        "WatchAdd" => write::watch::add(ctx, input),
        "WatchList" => write::watch::list(ctx, input),
        "WatchDone" => write::watch::done(ctx, input),
        // P1a-A10
        "Maintain" => write::maintain::handle(ctx, input),
        "Status" => read::status::handle(ctx, input),
        "AgentCreate" => write::agents::create(ctx, input),
        "AgentList" => write::agents::list(ctx, input),
        "AgentShow" => write::agents::show(ctx, input),
        // P1b-B5
        "RuleApply" => write::rule_keys::apply(ctx, input),
        "EntityLink" => write::entities::link(ctx, input),
        "EntityMerge" => write::merges::merge_handle(ctx, input),
        "EntityUnmerge" => write::merges::unmerge_handle(ctx, input),
        // P1b-B6
        "IdentityShow" => identity::ops::show(ctx, input),
        "IdentityExplain" => identity::ops::explain(ctx, input),
        "IdentityChanges" => identity::ops::changes(ctx, input),
        "IdentityEdit" => identity::edit::edit(ctx, input),
        "IdentityRevert" => identity::edit::revert(ctx, input),
        _ => Err(not_built(ctx.spec)),
    }
}
