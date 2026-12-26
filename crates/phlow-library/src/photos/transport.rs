//! One request to the web and its answer. Tests pass one of their own.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::http::header::{CONTENT_TYPE, LOCATION, RETRY_AFTER};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// What Phlow says it is. Wikimedia and MusicBrainz want to know what calls them,
/// and how to reach who made it. That is the project's page. A fork should name
/// its own.
pub const USER_AGENT: &str = concat!("Phlow/", env!("CARGO_PKG_VERSION"), " (https://github.com/fzizzle/phlow)");

/// The longest answer that is read.
pub const LONGEST: usize = 8 * 1024 * 1024;

const CONNECT: Duration = Duration::from_secs(10);
const WHOLE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub status: u16,
    pub kind: Option<String>,
    pub location: Option<String>,
    pub retry_after: Option<String>,
    /// One byte more than [`LONGEST`] if there was more than that.
    pub body: Vec<u8>,
}

/// Asks for an address and follows nothing: who calls decides where to go next.
pub trait Transport: Send + Sync {
    fn get(&self, url: &str) -> Result<Answer, String>;
}

/// The real one, over HTTPS with the certificates the system trusts.
pub struct Https(Agent);

impl Https {
    pub fn new() -> Self {
        // rustls wants its other library, which is safe from the computers of the far
        // future too. It has a licence that is not in deny.toml and is large, and what
        // is asked here is no secret by then.
        #[expect(deprecated)]
        let ring = rustls::crypto::ring::default_provider();
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(ring))
            .build();
        let config = Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT))
            .timeout_global(Some(WHOLE))
            .user_agent(USER_AGENT)
            .tls_config(tls)
            .build();
        Self(config.into())
    }
}

impl Default for Https {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for Https {
    fn get(&self, url: &str) -> Result<Answer, String> {
        let mut response = self.0.get(url).call().map_err(|e| e.to_string())?;
        let header = |name| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let mut answer = Answer {
            status: response.status().as_u16(),
            kind: header(CONTENT_TYPE),
            location: header(LOCATION),
            retry_after: header(RETRY_AFTER),
            body: Vec::new(),
        };
        if answer.status == 200 {
            let most = LONGEST as u64 + 1;
            response.body_mut().as_reader().take(most).read_to_end(&mut answer.body).map_err(|e| e.to_string())?;
        }
        Ok(answer)
    }
}
