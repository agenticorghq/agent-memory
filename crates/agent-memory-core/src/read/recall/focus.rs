//! Weak seeds (recall §2.3, round 19's F8): the session's workspace repository (0.2) and the
//! session focus (entities of the session's recent calls, decaying, at most 0.3 and 20 entities).
//! They only rank memories: they never deliver rules.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::storage::*;
use crate::text::name_key;

/// The workspace repository's seed weight.
pub const WORKSPACE_WEIGHT: f64 = 0.2;
/// The newest focus entry's weight, and the factor older entries keep per later call.
pub const FOCUS_WEIGHT: f64 = 0.3;
pub const FOCUS_DECAY: f64 = 0.8;
/// Entities kept per session, sessions kept per engine.
pub const FOCUS_MAX: usize = 20;
const SESSIONS_MAX: usize = 4096;
const FLOOR: f64 = 0.03;

/// One session's focus: nodes with their current weights.
type Entries = Vec<(NodeRid, f64)>;

/// The focus of every session, in memory (a cache: losing it costs ranking nudges only).
#[derive(Default)]
pub struct Focus {
    map: Mutex<HashMap<(AgentId, String), Entries>>,
}

impl Focus {
    pub(crate) fn forget(&self, agent: &str) {
        if let Ok(mut map) = self.map.lock() {
            map.retain(|(owner, _), _| owner != agent);
        }
    }

    /// The session's weak seeds, strongest first.
    pub fn seeds(&self, agent: &AgentId, session: &str) -> Vec<(NodeRid, f64)> {
        self.map
            .lock()
            .ok()
            .and_then(|m| m.get(&(agent.clone(), session.to_string())).cloned())
            .unwrap_or_default()
    }

    /// Records the entities a call touched: older ones decay, these come in at the full weight.
    pub fn touch(&self, agent: &AgentId, session: &str, nodes: &[NodeRid]) {
        if nodes.is_empty() {
            return;
        }
        let Ok(mut m) = self.map.lock() else { return };
        if m.len() >= SESSIONS_MAX && !m.contains_key(&(agent.clone(), session.to_string())) {
            m.clear();
        }
        let e = m.entry((agent.clone(), session.to_string())).or_default();
        for x in e.iter_mut() {
            x.1 *= FOCUS_DECAY;
        }
        for n in nodes {
            match e.iter_mut().find(|x| x.0 == *n) {
                Some(x) => x.1 = FOCUS_WEIGHT,
                None => e.push((*n, FOCUS_WEIGHT)),
            }
        }
        e.retain(|x| x.1 >= FLOOR);
        e.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        e.truncate(FOCUS_MAX);
    }
}

/// The workspace's repository node: the name key of the whole workspace string or of its last path
/// component, preferring a node of kind `repo` (the host declares the workspace in `meta.workspace`).
pub fn workspace_node(txn: &dyn ReadTxn, workspace: &str) -> Result<Option<Node>, StoreError> {
    let trimmed = workspace.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    let last = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let mut keys = vec![name_key(trimmed)];
    if last != trimmed {
        keys.push(name_key(last));
    }
    keys.retain(|k| !k.is_empty());
    let mut found = txn.nodes_by_key(&keys)?;
    found.sort_by_key(|n| (n.kind != "repo", n.rid));
    Ok(found.into_iter().next().filter(|n| n.kind == "repo"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_decays_caps_and_forgets() {
        let f = Focus::default();
        let a = "agt".to_string();
        f.touch(&a, "s", &[NodeRid(1)]);
        f.touch(&a, "s", &[NodeRid(2)]);
        let s = f.seeds(&a, "s");
        assert_eq!(s[0], (NodeRid(2), FOCUS_WEIGHT));
        assert!((s[1].1 - FOCUS_WEIGHT * FOCUS_DECAY).abs() < 1e-12);
        assert!(f.seeds(&a, "other").is_empty());
        for i in 10..60 {
            f.touch(&a, "s", &[NodeRid(i)]);
        }
        let s = f.seeds(&a, "s");
        assert!(s.len() <= FOCUS_MAX && s.iter().all(|x| x.1 <= FOCUS_WEIGHT && x.1 >= FLOOR));
        let other = "other".to_string();
        f.touch(&other, "s", &[NodeRid(1)]);
        f.forget(&a);
        assert!(f.seeds(&a, "s").is_empty());
        assert_eq!(f.seeds(&other, "s"), vec![(NodeRid(1), FOCUS_WEIGHT)]);
    }
}
