//! `agentmemoryd init` (server and CLI §8, access §6.5): the data root, the server id, the TLS
//! key pairs and their pins, the settings, and the first admin credential.
//!
//! P0 has no admin presence mechanism (the polkit check and FIDO2 arrive with P1a and P2), so an
//! admin credential is created only with the explicit opt-in, `--admin-presence none`: an
//! unprotected admin key, a `0600` key file in the user's configuration directory, every admin
//! change audited as unprotected. Without the opt-in, init succeeds without one and says so;
//! the CLI's agent verbs (init, remember, recall, ...) need no admin credential on a single-user
//! machine.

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
    /// The explicit opt-in: create an unprotected admin key.
    pub admin_unprotected: bool,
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
    if opts.admin_unprotected {
        let config = opts.config_dir.clone().unwrap_or_else(agent_memory_platform::dirs::config_dir);
        let id = util::new_id("adm", now);
        let path = config.join("keys").join(&identity.server_id).join(format!("{id}.key"));
        let point = keystore::create(&path).map_err(|e| format!("admin key: {e}"))?;
        let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SystemClock);
        let auth = Auth::open(&opts.layout.server_dir(), clock, identity.server_id.clone())?;
        auth.add_admin_key_with_id(&id, AdminKeyKind::Unprotected as i32, "owner (unprotected)", point);
        auth.audit("admin_key_created", &id, "unprotected: admin_presence = none");
        notes.push(
            "admin operations run WITHOUT user presence (admin_presence = none): any process of this OS user that can read the key file can administer the server".into(),
        );
        admin = Some((id, path));
    } else {
        notes.push("no admin credential was created: admin presence arrives with the polkit check (P1a) and FIDO2 keys (P2); to opt in now, run init with --admin-presence none".into());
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
