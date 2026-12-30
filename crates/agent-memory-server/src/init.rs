//! `agent-memoryd init` (server and CLI §8, access §6.5): the data root, the server id, the TLS key
//! pairs and their pins, the settings, and the owner's admin key; `init --service-admin <path>`
//! and the offline `agent-memoryd admin key add` add more keys.
//!
//! Admin is whoever holds an admin credential: the owner's key, a `0600` key file in the user's
//! configuration directory created here, or a host's service admin key. There is no presence
//! mechanism; every admin action is audited with its credential id and kind. The keys' public
//! halves live in `registry.db`; init and the offline commands open it directly (direct access to
//! the data root is admin, server and CLI §2), so they run with the server stopped.

use std::path::{Path, PathBuf};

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
    /// Create the owner's admin key (the `agent-memoryd init` default).
    pub owner_admin_key: bool,
    /// Where the admin key file goes (default: the user's configuration directory).
    pub config_dir: Option<PathBuf>,
    /// A service admin key for a host, written to this file (`--service-admin <path>`).
    pub service_admin: Option<PathBuf>,
}

impl InitOptions {
    pub fn new(layout: Layout, settings: Settings) -> InitOptions {
        InitOptions {
            layout,
            settings,
            owner_admin_key: true,
            config_dir: None,
            service_admin: None,
        }
    }
}

#[derive(Debug)]
pub struct InitReport {
    pub server_id: String,
    pub pins: Vec<String>,
    pub root: PathBuf,
    pub socket: PathBuf,
    pub tls_listen: String,
    /// The owner admin credential and the key file it signs with.
    pub admin: Option<(String, PathBuf)>,
    /// The service admin credential and its key file (`--service-admin`).
    pub service: Option<(String, PathBuf)>,
    pub notes: Vec<String>,
}

/// The credential service over the data root's `registry.db`, opened directly.
#[cfg(feature = "sqlite")]
pub fn open_auth(layout: &Layout, server_id: &str) -> Result<Auth, String> {
    let cfg = agent_memory_store_sqlite::SqliteConfig::new(layout.root.clone());
    let backend = agent_memory_store_sqlite::SqliteBackend::open(cfg).map_err(|e| format!("registry.db: {e}"))?;
    let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SystemClock);
    Auth::open(
        std::sync::Arc::new(backend),
        Some(&layout.server_dir()),
        clock,
        server_id.to_string(),
    )
}

#[cfg(not(feature = "sqlite"))]
pub fn open_auth(_layout: &Layout, _server_id: &str) -> Result<Auth, String> {
    Err("this build has no SQLite backend, so no registry.db to hold admin keys".into())
}

/// Creates a key file at `path` (refusing to replace one) and registers its public half as an
/// admin key of `kind`. Returns the credential id.
pub fn add_key_file(auth: &Auth, path: &Path, id: &str, kind: AdminKeyKind, name: &str, by: &str) -> Result<(), String> {
    let point = keystore::create(path).map_err(|e| format!("admin key {}: {e}", path.display()))?;
    if let Err(e) = auth.add_admin_key_with_id(id, kind as i32, name, point, by) {
        // Never leave a key file the server does not know.
        let _ = keystore::delete(path);
        return Err(e.message());
    }
    Ok(())
}

/// The key file of an owner admin key: `<config>/keys/<server id>/<adm id>.key`.
pub fn owner_key_path(config_dir: &Path, server_id: &str, id: &str) -> PathBuf {
    config_dir.join("keys").join(server_id).join(format!("{id}.key"))
}

pub fn run(opts: InitOptions) -> Result<InitReport, String> {
    let now = SystemClock.now_ms();
    let identity = ServerIdentity::create(&opts.layout, now)?;
    fs::ensure_private_dir(&opts.layout.run_dir()).map_err(|e| format!("run directory: {e}"))?;
    opts.settings.save(&opts.layout)?;
    let mut notes = Vec::new();
    let mut admin = None;
    let mut service = None;
    if opts.owner_admin_key || opts.service_admin.is_some() {
        let auth = open_auth(&opts.layout, &identity.server_id)?;
        if opts.owner_admin_key {
            let config = opts.config_dir.clone().unwrap_or_else(agent_memory_platform::dirs::config_dir);
            let id = util::new_id("adm", now);
            let path = owner_key_path(&config, &identity.server_id, &id);
            add_key_file(&auth, &path, &id, AdminKeyKind::Owner, "owner", &id)?;
            notes.push(
                "the admin key is a 0600 file: whoever can read it can administer this server; every admin action is audited with its id"
                    .into(),
            );
            admin = Some((id, path));
        }
        if let Some(path) = &opts.service_admin {
            let id = util::new_id("adm", now);
            add_key_file(&auth, path, &id, AdminKeyKind::Service, "service", &id)?;
            // The id is not secret; the host needs it with the file.
            let sidecar = id_sidecar(path);
            fs::write_private_atomic(&sidecar, format!("{id}\n").as_bytes(), true).map_err(|e| format!("{}: {e}", sidecar.display()))?;
            notes.push(format!(
                "service admin key {id}: keep {} in the host's private directory, hidden from its agents",
                path.display()
            ));
            service = Some((id, path.clone()));
        }
    }
    Ok(InitReport {
        server_id: identity.server_id.clone(),
        pins: identity.pins(),
        root: opts.layout.root.clone(),
        socket: opts.settings.socket_path(),
        tls_listen: opts.settings.tls_listen.clone(),
        admin,
        service,
        notes,
    })
}

/// `<key file>.id`: the credential id next to a key file whose name is not its id.
pub fn id_sidecar(key_file: &Path) -> PathBuf {
    let mut s = key_file.as_os_str().to_os_string();
    s.push(".id");
    PathBuf::from(s)
}

/// `agent-memoryd admin key add`, the server stopped: a new admin key straight into the registry.
/// An owner key's file goes where `init` puts it (or under `config_dir`), a service key's to
/// `out`. Returns the credential id and the key file.
pub fn add_admin_key_offline(
    layout: &Layout,
    kind: AdminKeyKind,
    name: Option<&str>,
    config_dir: Option<&Path>,
    out: Option<&Path>,
) -> Result<(String, PathBuf), String> {
    use agent_memory_platform::lock::{InstanceLock, LockError};
    if !ServerIdentity::exists(layout) {
        return Err(format!("{} is not initialized", layout.root.display()));
    }
    // Holding the instance lock proves no server is running on this data root.
    let _lock = InstanceLock::acquire(&layout.lock_path()).map_err(|e| match e {
        LockError::Held(_) => "the server is running: stop it first (this command works on the data root directly)".to_string(),
        LockError::Io(e) => format!("serve.lock: {e}"),
    })?;
    let identity = ServerIdentity::load(layout)?;
    let now = SystemClock.now_ms();
    let id = util::new_id("adm", now);
    let (path, default_name) = match kind {
        AdminKeyKind::Owner => {
            let config = config_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(agent_memory_platform::dirs::config_dir);
            (owner_key_path(&config, &identity.server_id, &id), "owner")
        }
        AdminKeyKind::Service => (
            out.ok_or("a service key needs --out <file>: where the host keeps it")?
                .to_path_buf(),
            "service",
        ),
        _ => return Err("only owner and service keys can be added".into()),
    };
    let auth = open_auth(layout, &identity.server_id)?;
    add_key_file(&auth, &path, &id, kind, name.unwrap_or(default_name), "offline")?;
    if kind == AdminKeyKind::Service {
        let sidecar = id_sidecar(&path);
        fs::write_private_atomic(&sidecar, format!("{id}\n").as_bytes(), true).map_err(|e| format!("{}: {e}", sidecar.display()))?;
    }
    Ok((id, path))
}
