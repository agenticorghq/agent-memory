//! TPM 2.0 device keys (access §6.2, "Linux with TPM 2.0" row) through tss-esapi (libtss2-esys).
//!
//! The key is a non-exportable ECDSA P-256 signing key (fixedTPM | fixedParent |
//! sensitiveDataOrigin | userWithAuth | sign) created under the storage primary key; only its
//! wrapped blob (TPM2B_PUBLIC + TPM2B_PRIVATE, encrypted by the parent) is stored on disk.
//!
//! Commands (DIR holds `key.pub` and `key.priv`):
//!   tpm-create DIR            create the key under the persistent primary 0x81000001
//!   tpm-pub DIR               print the public point (04 || x || y)
//!   tpm-sign DIR [CHAL]       load under 0x81000001, sign SHA-256(CHAL), flush: the hot path
//!   tpm-sign-cp DIR [CHAL]    the same, but re-derive the primary with CreatePrimary (no
//!                             persistent primary provisioned on the machine)
//!   tpm-export DIR            try to duplicate the key out of the TPM (expected to fail)
//!
//! TCTI: `TCTI` environment variable (e.g. `swtpm:host=127.0.0.1,port=2321`), else `device:/dev/tpmrm0`.

use std::convert::TryFrom;
use std::str::FromStr;
use std::path::Path;
use tss_esapi::attributes::ObjectAttributesBuilder;
use tss_esapi::constants::tss::{TPM2_RH_NULL, TPM2_ST_HASHCHECK};
use tss_esapi::handles::{KeyHandle, ObjectHandle, PersistentTpmHandle, TpmHandle};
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

pub const PRIMARY: u32 = 0x8100_0001;

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn context() -> R<Context> {
    let tcti = match std::env::var("TCTI") {
        Ok(s) => TctiNameConf::from_str(&s)?,
        Err(_) => TctiNameConf::from_str("device:/dev/tpmrm0")?,
    };
    Ok(Context::new(tcti)?)
}

/// The storage primary template of `tpm2_createprimary -C o -G ecc256` (ECC P-256, AES-128-CFB,
/// attributes 0x30072: no noDA; the TCG SRK template differs and would derive another key). ECC
/// P-256, AES-128-CFB): CreatePrimary with it re-derives the same key from the owner seed.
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

fn persistent_primary(ctx: &mut Context) -> R<KeyHandle> {
    // ReadPublic takes no authorization: no session may be set for it.
    let h = ctx.execute_without_session(|c| c.tr_from_tpm_public(TpmHandle::Persistent(PersistentTpmHandle::new(PRIMARY)?)))?;
    Ok(KeyHandle::from(h))
}

/// Empty-password authorization for the parent and the key: no extra TPM round trip, unlike an
/// HMAC session.
fn pw(ctx: &mut Context) {
    ctx.set_sessions((Some(AuthSession::Password), None, None));
}

fn transient_primary(ctx: &mut Context) -> R<KeyHandle> {
    Ok(ctx.create_primary(Hierarchy::Owner, primary_template()?, None, None, None, None)?.key_handle)
}

fn read_blobs(dir: &Path) -> R<(Public, Private)> {
    let public = Public::unmarshall(&std::fs::read(dir.join("key.pub"))?)?;
    let private = Private::try_from(std::fs::read(dir.join("key.priv"))?)?;
    Ok((public, private))
}

fn point(public: &Public) -> R<Vec<u8>> {
    match public {
        Public::Ecc { unique, .. } => {
            let mut v = vec![4u8];
            v.extend_from_slice(unique.x().value());
            v.extend_from_slice(unique.y().value());
            Ok(v)
        }
        _ => Err("not an ECC key".into()),
    }
}

fn sign(dir: &Path, chal: &[u8; 32], recreate_primary: bool, t: &mut crate::Trace) -> R<Vec<u8>> {
    let (public, private) = read_blobs(dir)?;
    t.mark("read");
    let mut ctx = context()?;
    t.mark("context");
    let parent = if recreate_primary {
        pw(&mut ctx);
        transient_primary(&mut ctx)?
    } else {
        persistent_primary(&mut ctx)?
    };
    pw(&mut ctx);
    t.mark("primary");
    let key = ctx.load(parent, private, public)?;
    t.mark("load");
    let digest = Digest::try_from(ring_free_sha256(chal).to_vec())?;
    let ticket = HashcheckTicket::try_from(TPMT_TK_HASHCHECK { tag: TPM2_ST_HASHCHECK, hierarchy: TPM2_RH_NULL, digest: Default::default() })?;
    let sig = ctx.sign(key, digest, SignatureScheme::EcDsa { hash_scheme: HashScheme::new(HashingAlgorithm::Sha256) }, ticket)?;
    t.mark("sign");
    ctx.clear_sessions();
    ctx.flush_context(ObjectHandle::from(key))?;
    if recreate_primary {
        ctx.flush_context(ObjectHandle::from(parent))?;
    }
    t.mark("flush");
    match sig {
        Signature::EcDsa(s) => {
            let mut v = s.signature_r().value().to_vec();
            v.extend_from_slice(s.signature_s().value());
            Ok(v)
        }
        _ => Err("unexpected signature type".into()),
    }
}

/// SHA-256 without pulling ring into the TPM helper: tss-esapi can hash in the TPM, but that is a
/// round trip; a 32-byte message is cheap to hash here. (FIPS 180-4, straightforward.)
fn ring_free_sha256(msg: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
        0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
        0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
        0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
        0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = msg.to_vec();
    let bits = (msg.len() as u64) * 8;
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0)
    }
    m.extend_from_slice(&bits.to_be_bytes());
    for block in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut o = [0u8; 32];
    for i in 0..8 {
        o[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    o
}

pub fn cli(cmd: &str, args: &[String], t: &mut crate::Trace) -> i32 {
    let dir = Path::new(args.first().map(String::as_str).unwrap_or_else(|| crate::die(cmd, "need a key directory")));
    let r: R<()> = (|| {
        match cmd {
            "tpm-create" => {
                let mut ctx = context()?;
                let parent = persistent_primary(&mut ctx)?;
                pw(&mut ctx);
                let k = ctx.create(parent, signing_template()?, None, None, None, None)?;
                std::fs::create_dir_all(dir)?;
                std::fs::write(dir.join("key.pub"), k.out_public.marshall()?)?;
                std::fs::write(dir.join("key.priv"), k.out_private.value())?;
                crate::out(&crate::hex(&point(&k.out_public)?));
            }
            "tpm-pub" => crate::out(&crate::hex(&point(&read_blobs(dir)?.0)?)),
            "tpm-sign" | "tpm-sign-cp" => {
                let chal = crate::challenge(args.get(1));
                let sig = sign(dir, &chal, cmd == "tpm-sign-cp", t)?;
                crate::out(&crate::hex(&sig));
            }
            "tpm-export" => {
                // Duplicate needs a duplication policy and fixedParent clear; with fixedTPM and
                // fixedParent set the TPM refuses (TPM_RC_ATTRIBUTES). ObjectChangeAuth / ReadPublic
                // never return the private part. Here: ask for duplication to a NULL new parent.
                let (public, private) = read_blobs(dir)?;
                let mut ctx = context()?;
                let parent = persistent_primary(&mut ctx)?;
                pw(&mut ctx);
                let key = ctx.load(parent, private, public)?;
                let r = ctx.duplicate(ObjectHandle::from(key), ObjectHandle::Null, None, SymmetricDefinitionObject::Null);
                match r {
                    Ok(_) => crate::out("EXPORTED (unexpected)"),
                    Err(e) => crate::out(&format!("duplicate refused: {e}")),
                }
                ctx.clear_sessions();
                ctx.flush_context(ObjectHandle::from(key))?;
            }
            _ => return Err("unknown TPM command".into()),
        }
        Ok(())
    })();
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("agent-memory: {cmd}: {e}");
            1
        }
    }
}
