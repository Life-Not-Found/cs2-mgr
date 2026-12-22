//! One HTTP agent for every request the manager makes. It trusts the system's root certificates and Mozilla's
//! (webpki-roots): a fresh Windows adds roots to its store only when something asks Windows to check a chain, so the
//! store alone was missing GitHub's ("invalid peer certificate: UnknownIssuer", fresh Windows 11 VM, 2026-12-22), while
//! the system's own keep TLS-scanning antivirus and company proxies working.

use std::sync::{Arc, OnceLock};

pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Ok(system) = rustls_native_certs::load_native_certs() {
            roots.add_parsable_certificates(system);
        }
        // ring, as ureq 2 uses (aws-lc-rs would need cmake + nasm for the Windows build); deprecated only for lacking
        // post-quantum key exchange
        #[allow(deprecated)]
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("rustls protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        ureq::AgentBuilder::new().tls_config(Arc::new(tls)).build()
    })
}

pub fn get(url: &str) -> ureq::Request {
    agent().get(url)
}

pub fn post(url: &str) -> ureq::Request {
    agent().post(url)
}
