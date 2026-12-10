//! The TPM 2.0 backend through tss-esapi (libtss2-esys), from spike S-5's measured code.
//!
//! A key is a non-exportable ECDSA P-256 signing key (fixedTPM, fixedParent, sensitiveDataOrigin,
//! userWithAuth, sign; no authPolicy) under a storage primary that `CreatePrimary` re-derives from
//! the owner seed with a fixed template (template 1 of the key file), so no persistent handle has
//! to be provisioned on the machine. Every operation loads, uses and flushes: nothing stays in the
//! TPM between calls.

use std::convert::TryFrom;
use std::io::Read;
use std::path::Path;
use std::str::FromStr;

use agent_memory_platform::signer::{self, Wrapped, TEMPLATE_ECC_P256};
use tss_esapi::attributes::ObjectAttributesBuilder;
use tss_esapi::constants::tss::{TPM2_RH_NULL, TPM2_ST_HASHCHECK};
use tss_esapi::handles::{KeyHandle, ObjectHandle};
use tss_esapi::interface_types::algorithm::{HashingAlgorithm, PublicAlgorithm};
use tss_esapi::interface_types::ecc::EccCurve;
use tss_esapi::interface_types::resource_handles::Hierarchy;
use tss_esapi::interface_types::session_handles::AuthSession;
use tss_esapi::structures::{
    Digest, EccPoint, EccScheme, HashScheme, HashcheckTicket, KeyDerivationFunctionScheme, Private, Public, PublicBuilder,
    PublicEccParametersBuilder, Signature, SignatureScheme, SymmetricDefinitionObject,
};
use tss_esapi::traits::{Marshall, UnMarshall};
use tss_esapi::tss2_esys::TPMT_TK_HASHCHECK;
use tss_esapi::{Context, TctiNameConf};

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// The largest message `sign` takes (an enrollment or renewal proof is a few hundred bytes).
const MAX_MESSAGE: u64 = 64 * 1024;

fn context() -> R<Context> {
    let tcti = std::env::var("AGENT_MEMORY_TPM_TCTI").unwrap_or_else(|_| "device:/dev/tpmrm0".into());
    Ok(Context::new(TctiNameConf::from_str(&tcti)?)?)
}

/// The storage primary of `tpm2_createprimary -C o -G ecc256` (ECC P-256, AES-128-CFB): the same
/// owner seed always derives the same key from it.
fn primary_template() -> R<Public> {
    let attrs = ObjectAttributesBuilder::new()
        .with_fixed_tpm(true)
        .with_fixed_parent(true)
        .with_sensitive_data_origin(true)
        .with_user_with_auth(true)
        .with_restricted(true)
        .with_decrypt(true)
        .build()?;
    let ecc = PublicEccParametersBuilder::new()
        .with_symmetric(SymmetricDefinitionObject::AES_128_CFB)
        .with_ecc_scheme(EccScheme::Null)
        .with_curve(EccCurve::NistP256)
        .with_key_derivation_function_scheme(KeyDerivationFunctionScheme::Null)
        .with_is_decryption_key(true)
        .with_restricted(true)
        .build()?;
    Ok(PublicBuilder::new()
        .with_public_algorithm(PublicAlgorithm::Ecc)
        .with_name_hashing_algorithm(HashingAlgorithm::Sha256)
        .with_object_attributes(attrs)
        .with_ecc_parameters(ecc)
        .with_ecc_unique_identifier(EccPoint::default())
        .build()?)
}

fn signing_template() -> R<Public> {
    let attrs = ObjectAttributesBuilder::new()
        .with_fixed_tpm(true)
        .with_fixed_parent(true)
        .with_sensitive_data_origin(true)
        .with_user_with_auth(true)
        .with_sign_encrypt(true)
        .build()?;
    let ecc = PublicEccParametersBuilder::new()
        .with_symmetric(SymmetricDefinitionObject::Null)
        .with_ecc_scheme(EccScheme::EcDsa(HashScheme::new(HashingAlgorithm::Sha256)))
        .with_curve(EccCurve::NistP256)
        .with_key_derivation_function_scheme(KeyDerivationFunctionScheme::Null)
        .with_is_signing_key(true)
        .build()?;
    Ok(PublicBuilder::new()
        .with_public_algorithm(PublicAlgorithm::Ecc)
        .with_name_hashing_algorithm(HashingAlgorithm::Sha256)
        .with_object_attributes(attrs)
        .with_ecc_parameters(ecc)
        .with_ecc_unique_identifier(EccPoint::default())
        .build()?)
}

/// Empty-password authorization: no extra round trip, unlike an HMAC session.
fn pw(ctx: &mut Context) {
    ctx.set_sessions((Some(AuthSession::Password), None, None));
}

fn primary(ctx: &mut Context) -> R<KeyHandle> {
    pw(ctx);
    Ok(ctx
        .create_primary(Hierarchy::Owner, primary_template()?, None, None, None, None)?
        .key_handle)
}

/// A coordinate as exactly 32 bytes (the TPM drops leading zero bytes).
fn fixed32(v: &[u8]) -> R<[u8; 32]> {
    let v = match v.iter().position(|b| *b != 0) {
        Some(i) => &v[i..],
        None => &[],
    };
    if v.len() > 32 {
        return Err("a coordinate longer than 32 bytes".into());
    }
    let mut out = [0u8; 32];
    out[32 - v.len()..].copy_from_slice(v);
    Ok(out)
}

fn point(public: &Public) -> R<Vec<u8>> {
    match public {
        Public::Ecc { unique, .. } => {
            let mut v = vec![4u8];
            v.extend_from_slice(&fixed32(unique.x().value())?);
            v.extend_from_slice(&fixed32(unique.y().value())?);
            Ok(v)
        }
        _ => Err("not an ECC key".into()),
    }
}

/// Loads the key under a fresh primary; returns (key, primary).
fn load(ctx: &mut Context, w: &Wrapped) -> R<(KeyHandle, KeyHandle)> {
    if w.template != TEMPLATE_ECC_P256 {
        return Err("unknown parent template".into());
    }
    let parent = primary(ctx)?;
    let loaded = (|| -> R<KeyHandle> {
        pw(ctx);
        Ok(ctx.load(parent, Private::try_from(w.private.clone())?, Public::unmarshall(&w.public)?)?)
    })();
    match loaded {
        Ok(key) => Ok((key, parent)),
        Err(e) => {
            // Without a resource manager (a direct TCTI) a leaked primary stays in the TPM.
            let _ = flush(ctx, &[parent]);
            Err(e)
        }
    }
}

fn flush(ctx: &mut Context, handles: &[KeyHandle]) -> R<()> {
    ctx.clear_sessions();
    for h in handles {
        ctx.flush_context(ObjectHandle::from(*h))?;
    }
    Ok(())
}

fn create(path: &Path) -> R<Vec<u8>> {
    if path.exists() {
        return Err("a key already exists at this path".into());
    }
    let mut ctx = context()?;
    let parent = primary(&mut ctx)?;
    pw(&mut ctx);
    let made = signing_template().and_then(|t| Ok(ctx.create(parent, t, None, None, None, None)?));
    flush(&mut ctx, &[parent])?;
    let k = made?;
    let w = Wrapped {
        template: TEMPLATE_ECC_P256,
        public: k.out_public.marshall()?,
        private: k.out_private.value().to_vec(),
        point: point(&k.out_public)?,
    };
    signer::write(path, &w)?;
    Ok(w.point)
}

fn sign(path: &Path, message: &[u8]) -> R<Vec<u8>> {
    let w = signer::read(path)?;
    let mut ctx = context()?;
    let (key, parent) = load(&mut ctx, &w)?;
    let digest = ring::digest::digest(&ring::digest::SHA256, message);
    let ticket = HashcheckTicket::try_from(TPMT_TK_HASHCHECK {
        tag: TPM2_ST_HASHCHECK,
        hierarchy: TPM2_RH_NULL,
        digest: Default::default(),
    })?;
    pw(&mut ctx);
    let sig = ctx.sign(
        key,
        Digest::try_from(digest.as_ref().to_vec())?,
        SignatureScheme::EcDsa {
            hash_scheme: HashScheme::new(HashingAlgorithm::Sha256),
        },
        ticket,
    );
    flush(&mut ctx, &[key, parent])?;
    match sig? {
        Signature::EcDsa(s) => {
            let mut v = fixed32(s.signature_r().value())?.to_vec();
            v.extend_from_slice(&fixed32(s.signature_s().value())?);
            Ok(v)
        }
        _ => Err("unexpected signature type".into()),
    }
}

/// `Duplicate` to no new parent, and the attributes the TPM reports for the loaded key: the key is
/// refused export when `Duplicate` fails and the TPM holds it fixedTPM and fixedParent (a key with
/// either clear and a duplication policy could be exported; this one has neither).
fn duplicate(path: &Path) -> R<Option<String>> {
    let w = signer::read(path)?;
    let mut ctx = context()?;
    let (key, parent) = load(&mut ctx, &w)?;
    ctx.clear_sessions();
    let public = ctx.read_public(key).map(|(p, _, _)| p);
    pw(&mut ctx);
    let r = ctx.duplicate(ObjectHandle::from(key), ObjectHandle::Null, None, SymmetricDefinitionObject::Null);
    flush(&mut ctx, &[key, parent])?;
    let a = public?.object_attributes();
    match r {
        Err(e) if a.fixed_tpm() && a.fixed_parent() => Ok(Some(format!("{e}; the TPM holds the key fixedTPM and fixedParent"))),
        Err(_) => Ok(None),
        Ok(_) => Ok(None),
    }
}

/// Runs one command; the process's exit code.
pub fn command(args: &[String]) -> R<i32> {
    let path = || -> R<&Path> { Ok(Path::new(args.get(1).ok_or("a key file path is required")?)) };
    match args.first().map(String::as_str) {
        Some("probe") => {
            // What `create` needs: the owner hierarchy derives the primary with no password.
            let mut ctx = context()?;
            let p = primary(&mut ctx)?;
            flush(&mut ctx, &[p])?;
        }
        Some("create") => println!("{}", crate::hex(&create(path()?)?)),
        Some("sign") => {
            let mut message = Vec::new();
            std::io::stdin().take(MAX_MESSAGE + 1).read_to_end(&mut message)?;
            if message.len() as u64 > MAX_MESSAGE {
                return Err("the message is too long".into());
            }
            println!("{}", crate::hex(&sign(path()?, &message)?));
        }
        Some("public") => println!("{}", crate::hex(&signer::read(path()?)?.point)),
        Some("duplicate") => match duplicate(path()?)? {
            Some(why) => println!("refused: {why}"),
            None => {
                println!("exported");
                return Ok(3);
            }
        },
        _ => return Err("usage: agent-memory-keys probe | create <path> | sign <path> | public <path> | duplicate <path>".into()),
    }
    Ok(0)
}
