//! Route a call to its operation's handler. Operations not built in this milestone answer
//! `unsupported` (after authorization, so roles and agent binding hold for every method).

use super::{not_built, Ctx, Output};
use crate::error::ApiError;
use crate::{read, write};

pub fn route(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    match ctx.spec.name {
        "Remember" => write::remember::handle(ctx, input),
        "Forget" => write::forget::handle(ctx, input),
        "Revise" => write::revise::handle(ctx, input),
        "RuleAdd" => write::rules::add(ctx, input),
        "RuleRetract" => write::rules::retract(ctx, input),
        "RuleList" => read::rules::list(ctx, input),
        "Get" => read::get::handle(ctx, input),
        "List" => read::list::handle(ctx, input),
        "AgentCreate" => write::agents::create(ctx, input),
        "AgentList" => write::agents::list(ctx, input),
        "AgentShow" => write::agents::show(ctx, input),
        _ => Err(not_built(ctx.spec)),
    }
}
