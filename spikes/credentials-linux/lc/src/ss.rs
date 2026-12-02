//! Secret Service (org.freedesktop.secrets) device-key storage (access §6.2, "Linux desktop" row):
//! the P-256 PKCS#8 document is the item's secret; the CLI fetches it and signs with ring.
//!
//! Commands:
//!   ss-put KEYID          generate a P-256 key and store it (replace); print the public key
//!   ss-sign KEYID [CHAL]  search, fetch, parse, sign: the per-renewal hot path
//!   ss-status             is the default collection locked; how many items match
//!
//! Exit codes: 0 ok, 1 error, 3 no item, 4 collection locked (the CLI must not prompt), 5 no
//! Secret Service on the bus (fallback to the file keystore).
//!
//! Backends (one per build): `ss-zbus` (secret-service crate, zbus), `ss-dbus` (dbus-secret-service,
//! libdbus), `ss-raw` (dbus_raw.rs, std only). All use the "plain" session algorithm: the secret
//! crosses the session bus unencrypted, which only same-user processes can read, and any of them
//! can fetch the item anyway while the collection is unlocked.

use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

pub const APP: &str = "agent-memory";

pub enum Fetch {
    Found(Vec<u8>),
    Locked,
    Missing,
}

pub enum Err {
    NoService(String),
    Other(String),
}

/// A D-Bus failure means "no Secret Service here" (fall back to the file keystore) only when the
/// bus or the service is missing; Secret Service errors such as IsLocked are not.
pub fn classify(m: String) -> Err {
    const MISSING: [&str; 6] = ["ServiceUnknown", "NameHasNoOwner", "not provided by any", "autolaunch", "failed to connect", "No such file"];
    if MISSING.iter().any(|k| m.contains(k)) {
        Err::NoService(m)
    } else {
        Err::Other(m)
    }
}

impl std::fmt::Display for Err {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Err::NoService(s) => write!(f, "no Secret Service: {s}"),
            Err::Other(s) => write!(f, "{s}"),
        }
    }
}

#[cfg(all(feature = "ss-zbus", not(feature = "ss-dbus"), not(feature = "ss-raw")))]
mod imp {
    use super::{Err, Fetch, APP};
    use secret_service::blocking::SecretService;
    use secret_service::EncryptionType;
    use std::collections::HashMap;

    fn enc() -> EncryptionType {
        if std::env::var_os("SS_DH").is_some() {
            return EncryptionType::Dh;
        }
        EncryptionType::Plain
    }
    fn e(x: secret_service::Error) -> Err {
        match x {
            secret_service::Error::Zbus(z) => super::classify(z.to_string()),
            o => Err::Other(o.to_string()),
        }
    }
    pub fn connect() -> Result<SecretService<'static>, Err> {
        SecretService::connect(enc()).map_err(e)
    }
    pub fn store(id: &str, secret: &[u8]) -> Result<(), Err> {
        let ss = connect()?;
        let c = ss.get_default_collection().map_err(e)?;
        let attrs = HashMap::from([("application", APP), ("key", id)]);
        c.create_item(&format!("agent-memory device key {id}"), attrs, secret, true, "application/octet-stream").map_err(e)?;
        Ok(())
    }
    pub fn fetch(id: &str, t: &mut crate::Trace) -> Result<Fetch, Err> {
        let ss = connect()?;
        t.mark("connect");
        let r = ss.search_items(HashMap::from([("application", APP), ("key", id)])).map_err(e)?;
        t.mark("search");
        if let Some(item) = r.unlocked.first() {
            let s = item.get_secret().map_err(e)?;
            t.mark("get");
            return Ok(Fetch::Found(s));
        }
        Ok(if r.locked.is_empty() { Fetch::Missing } else { Fetch::Locked })
    }
    pub fn status(id: &str) -> Result<String, Err> {
        let ss = connect()?;
        let c = ss.get_default_collection().map_err(e)?;
        let locked = c.is_locked().map_err(e)?;
        let r = ss.search_items(HashMap::from([("application", APP), ("key", id)])).map_err(e)?;
        Ok(format!("default collection locked={locked} unlocked_items={} locked_items={}", r.unlocked.len(), r.locked.len()))
    }
}

#[cfg(all(feature = "ss-dbus", not(feature = "ss-raw")))]
mod imp {
    use super::{Err, Fetch, APP};
    use dbus_secret_service::{EncryptionType, SecretService};
    use std::collections::HashMap;

    fn enc() -> EncryptionType {
        #[cfg(feature = "ss-dbus-dh")]
        if std::env::var_os("SS_DH").is_some() {
            return EncryptionType::Dh;
        }
        EncryptionType::Plain
    }
    fn e(x: dbus_secret_service::Error) -> Err {
        match x {
            dbus_secret_service::Error::Dbus(d) => super::classify(d.to_string()),
            o => Err::Other(o.to_string()),
        }
    }
    pub fn store(id: &str, secret: &[u8]) -> Result<(), Err> {
        let ss = SecretService::connect(enc()).map_err(e)?;
        let c = ss.get_default_collection().map_err(e)?;
        let attrs = HashMap::from([("application", APP), ("key", id)]);
        c.create_item(&format!("agent-memory device key {id}"), attrs, secret, true, "application/octet-stream").map_err(e)?;
        Ok(())
    }
    pub fn fetch(id: &str, t: &mut crate::Trace) -> Result<Fetch, Err> {
        let ss = SecretService::connect(enc()).map_err(e)?;
        t.mark("connect");
        let r = ss.search_items(HashMap::from([("application", APP), ("key", id)])).map_err(e)?;
        t.mark("search");
        if let Some(item) = r.unlocked.first() {
            let s = item.get_secret().map_err(e)?;
            t.mark("get");
            return Ok(Fetch::Found(s));
        }
        Ok(if r.locked.is_empty() { Fetch::Missing } else { Fetch::Locked })
    }
    pub fn status(id: &str) -> Result<String, Err> {
        let ss = SecretService::connect(enc()).map_err(e)?;
        let c = ss.get_default_collection().map_err(e)?;
        let locked = c.is_locked().map_err(e)?;
        let r = ss.search_items(HashMap::from([("application", APP), ("key", id)])).map_err(e)?;
        Ok(format!("default collection locked={locked} unlocked_items={} locked_items={}", r.unlocked.len(), r.locked.len()))
    }
}

#[cfg(feature = "ss-raw")]
mod imp {
    use super::{Err, Fetch, APP};
    use crate::dbus_raw::{Conn, R, W};

    const DEST: &str = "org.freedesktop.secrets";
    const SVC: &str = "/org/freedesktop/secrets";
    const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";

    fn e(x: std::io::Error) -> Err {
        Err::Other(x.to_string())
    }
    /// Connect and open a "plain" session. A missing bus, or a bus where nothing provides (or can
    /// activate) org.freedesktop.secrets, is NoService.
    fn open() -> Result<(Conn, String), Err> {
        let mut c = Conn::session().map_err(|x| Err::NoService(x.to_string()))?;
        let mut w = W::default();
        w.s("plain");
        w.g("s");
        w.s("");
        let r = c.call(DEST, SVC, "org.freedesktop.Secret.Service", "OpenSession", "sv", &w.b).map_err(|x| super::classify(x.to_string()))?;
        let mut rd = R::new(&r.body);
        let vs = rd.g().map_err(e)?;
        rd.skip_basic(&vs).map_err(e)?;
        let session = rd.s().map_err(e)?;
        Ok((c, session))
    }
    fn search(c: &mut Conn, id: &str) -> Result<(Vec<String>, Vec<String>), Err> {
        let mut w = W::default();
        w.dict_ss(&[("application", APP), ("key", id)]);
        let r = c.call(DEST, SVC, "org.freedesktop.Secret.Service", "SearchItems", "a{ss}", &w.b).map_err(e)?;
        let mut rd = R::new(&r.body);
        Ok((rd.ao().map_err(e)?, rd.ao().map_err(e)?))
    }
    pub fn store(id: &str, secret: &[u8]) -> Result<(), Err> {
        let (mut c, session) = open()?;
        let mut w = W::default();
        let label = format!("agent-memory device key {id}");
        w.a(8, |w| {
            w.pad(8);
            w.s("org.freedesktop.Secret.Item.Label");
            w.g("s");
            w.s(&label);
            w.pad(8);
            w.s("org.freedesktop.Secret.Item.Attributes");
            w.g("a{ss}");
            w.dict_ss(&[("application", APP), ("key", id)]);
        });
        w.pad(8);
        w.s(&session);
        w.ay(&[]);
        w.ay(secret);
        w.s("application/octet-stream");
        w.u(1); // replace
        let r = c.call(DEST, DEFAULT, "org.freedesktop.Secret.Collection", "CreateItem", "a{sv}(oayays)b", &w.b).map_err(e)?;
        let mut rd = R::new(&r.body);
        let (_item, prompt) = (rd.s().map_err(e)?, rd.s().map_err(e)?);
        close(&mut c, &session);
        if prompt != "/" {
            return Err(Err::Other(format!("CreateItem needs a prompt ({prompt}): collection locked")));
        }
        Ok(())
    }
    /// Close the session before exiting. Without it, gnome-keyring 46.1 aborted after ~80 fresh
    /// clients (GLib-ERROR in g_variant_new, results/ss-gnome-keyring-crash.txt); zbus, libdbus
    /// and libsecret close their sessions and never crashed it.
    fn close(c: &mut Conn, session: &str) {
        let _ = c.call(DEST, session, "org.freedesktop.Secret.Session", "Close", "", &[]);
    }
    pub fn fetch(id: &str, t: &mut crate::Trace) -> Result<Fetch, Err> {
        let (mut c, session) = open()?;
        t.mark("connect");
        let (unlocked, locked) = search(&mut c, id)?;
        t.mark("search");
        if let Some(item) = unlocked.first() {
            let mut w = W::default();
            w.s(&session);
            let r = c.call(DEST, item, "org.freedesktop.Secret.Item", "GetSecret", "o", &w.b).map_err(e)?;
            let mut rd = R::new(&r.body);
            rd.align(8);
            let _session = rd.s().map_err(e)?;
            let _params = rd.ay().map_err(e)?;
            let value = rd.ay().map_err(e)?;
            t.mark("get");
            close(&mut c, &session);
            t.mark("close");
            return Ok(Fetch::Found(value));
        }
        close(&mut c, &session);
        Ok(if locked.is_empty() { Fetch::Missing } else { Fetch::Locked })
    }
    pub fn status(id: &str) -> Result<String, Err> {
        let (mut c, _session) = open()?;
        let mut w = W::default();
        w.s("org.freedesktop.Secret.Collection");
        w.s("Locked");
        let r = c.call(DEST, DEFAULT, "org.freedesktop.DBus.Properties", "Get", "ss", &w.b).map_err(e)?;
        let mut rd = R::new(&r.body);
        let _vs = rd.g().map_err(e)?;
        let locked = rd.u().map_err(e)? != 0;
        let (u, l) = search(&mut c, id)?;
        close(&mut c, &_session);
        Ok(format!("default collection locked={locked} unlocked_items={} locked_items={}", u.len(), l.len()))
    }
}

fn fail(cmd: &str, x: Err) -> i32 {
    let code = if matches!(x, Err::NoService(_)) { 5 } else { 1 };
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("agent-memory: {cmd}: {x}\n").as_bytes());
    code
}

pub fn cli(cmd: &str, args: &[String], t: &mut crate::Trace) -> i32 {
    let id = args.first().map(String::as_str).unwrap_or("default");
    match cmd {
        "ss-put" => {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap_or_else(|e| crate::die(cmd, e));
            let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap_or_else(|e| crate::die(cmd, e));
            match imp::store(id, pkcs8.as_ref()) {
                Ok(()) => {
                    crate::out(&crate::hex(kp.public_key().as_ref()));
                    0
                }
                Err(x) => fail(cmd, x),
            }
        }
        "ss-sign" => {
            let chal = crate::challenge(args.get(1));
            match imp::fetch(id, t) {
                Ok(Fetch::Found(pkcs8)) => {
                    let rng = SystemRandom::new();
                    let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &pkcs8, &rng).unwrap_or_else(|e| crate::die(cmd, e));
                    t.mark("parse");
                    let sig = kp.sign(&rng, &chal).unwrap_or_else(|e| crate::die(cmd, e));
                    t.mark("sign");
                    crate::out(&crate::hex(sig.as_ref()));
                    0
                }
                Ok(Fetch::Locked) => {
                    eprintln!("agent-memory: {cmd}: keystore locked (Secret Service collection); unlock it in the desktop session");
                    4
                }
                Ok(Fetch::Missing) => {
                    eprintln!("agent-memory: {cmd}: no key {id} in the Secret Service");
                    3
                }
                Err(x) => fail(cmd, x),
            }
        }
        "ss-status" => match imp::status(id) {
            Ok(s) => {
                crate::out(&s);
                0
            }
            Err(x) => fail(cmd, x),
        },
        _ => crate::die(cmd, "unknown Secret Service command"),
    }
}
