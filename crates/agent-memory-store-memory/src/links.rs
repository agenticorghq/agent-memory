//! Entity links in the memory backend (P1b B5): aliases, external identities and display names.

use agent_memory_core::storage::*;
use agent_memory_core::text::name_key;

use crate::txn::Txn;

fn unknown_node() -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, "unknown node")
}

impl Txn<'_> {
    pub(crate) fn put_aliases_impl(&mut self, a: &[AliasWrite]) -> Result<(), StoreError> {
        for w in a {
            let mut n = self.st().nodes.get(&w.node).cloned().ok_or_else(unknown_node)?;
            let key = name_key(&w.alias);
            if key == n.name_key || n.aliases.iter().any(|x| name_key(x) == key) {
                continue;
            }
            n.aliases.push(w.alias.clone());
            self.log(|st| st.set_node(w.node, Some(n)));
        }
        Ok(())
    }

    pub(crate) fn put_identities_impl(&mut self, i: &[IdentityLink]) -> Result<(), StoreError> {
        for w in i {
            let holder = self
                .st()
                .nodes
                .values()
                .find(|n| n.identities.iter().any(|x| x == &w.identity))
                .map(|n| n.rid);
            match holder {
                Some(r) if r == w.node => continue,
                Some(_) => return Err(StoreError::new(StoreErrorKind::Conflict, "another entity holds this identity")),
                None => {}
            }
            let mut n = self.st().nodes.get(&w.node).cloned().ok_or_else(unknown_node)?;
            n.identities.push(w.identity.clone());
            self.log(|st| st.set_node(w.node, Some(n)));
        }
        Ok(())
    }

    pub(crate) fn set_node_name_impl(&mut self, node: NodeRid, name: &str, key: &str, at: Millis) -> Result<(), StoreError> {
        let mut n = self.st().nodes.get(&node).cloned().ok_or_else(unknown_node)?;
        if n.name != name {
            self.record_node_rename(node, &n.name);
        }
        n.name = name.to_string();
        n.name_key = key.to_string();
        n.updated_at = at;
        self.log(|st| st.set_node(node, Some(n)));
        Ok(())
    }
}
