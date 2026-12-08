//! `agentmemoryd init` (server and CLI §8, access §6.5): the data root, the server id, the TLS key
//! pairs and their pins, the settings, and the owner's admin key.
//!
//! Admin is whoever holds an admin credential: the owner's key, a `0600` key file in the user's
//! configuration directory created here, or a host's service admin key. There is no presence
//! mechanism; every admin action is audited with its credential id.

use std::path::PathBuf;

use agent_memory_core::ports::{Clock, SystemClock};
use agent_memory_platform::{fs, keystore};
use agent_memory_proto::v1::AdminKeyKind;

use crate::auth::Auth;
use crate::identity::ServerIdentity;
use crate::layout::{Layout, Settings};
use crate::util;

pub struct InitOptions {
    pub layout: Layout,
    pub settings: Settings,
    /// Create the owner's admin key (the `agentmemoryd init` default).
    pub owner_admin_key: bool,
    /// Where the admin key file goes (default: the user's configuration directory).
    pub config_dir: Option<PathBuf>,
}

#[derive(Debug)]
pub struct InitReport {
    pub server_id: String,
    pub pins: Vec<String>,
    pub root: PathBuf,
    pub socket: PathBuf,
    pub tls_listen: String,
    /// The admin credential and the key file it signs with, when the opt-in was given.
    pub admin: Option<(String, PathBuf)>,
    pub notes: Vec<String>,
}

pub fn run(opts: InitOptions) -> Result<InitReport, String> {
    let now = SystemClock.now_ms();
    let identity = ServerIdentity::create(&opts.layout, now)?;
    fs::ensure_private_dir(&opts.layout.run_dir()).map_err(|e| format!("run directory: {e}"))?;
    opts.settings.save(&opts.layout)?;
    let mut notes = Vec::new();
    let mut admin = None;
    if opts.owner_admin_key {
        let config = opts.config_dir.clone().unwrap_or_else(agent_memory_platform::dirs::config_dir);
        let id = util::new_id("adm", now);
        let path = config.join("keys").join(&identity.server_id).join(format!("{id}.key"));
        let point = keystore::create(&path).map_err(|e| format!("admin key: {e}"))?;
        let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SystemClock);
        let auth = Auth::open(&opts.layout.server_dir(), clock, identity.server_id.clone())?;
        auth.add_admin_key_with_id(&id, AdminKeyKind::Service as i32, "owner", point);
        auth.audit("admin_key_created", &id, "owner admin key");
        notes.push(
            "the admin key is a 0600 file: whoever can read it can administer this server; every admin action is audited with its id"
                .into(),
        );
        admin = Some((id, path));
    }
    if opts.settings.single_user {
        notes.push("single_user: agents on this machine enroll automatically over the Unix socket".into());
    }
    Ok(InitReport {
        server_id: identity.server_id.clone(),
        pins: identity.pins(),
        root: opts.layout.root.clone(),
        socket: opts.settings.socket_path(),
        tls_listen: opts.settings.tls_listen.clone(),
        admin,
        notes,
    })
}
