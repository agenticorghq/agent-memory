//! Light CLI core for spike S-1: IDL types, the AMP frame codec, the CLI surface and the
//! transports. Each `am-*` binary is a thin `main` over this crate.

pub mod pb {
    #![allow(clippy::all)]
    include!(concat!(env!("OUT_DIR"), "/agentmemory.v1.rs"));
}

pub mod cli;
pub mod config;
pub mod frame;

#[cfg(any(feature = "rustls", feature = "rustls-awslc"))]
pub mod tls_rustls;

#[cfg(feature = "openssl")]
pub mod tls_ossl;
