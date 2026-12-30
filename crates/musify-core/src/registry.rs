//! The server adapters and finding out which of them an address belongs to.
//!
//! The adapters are handed in, so this module (and the session) does not depend on them.

use std::sync::Arc;

use crate::http::normalize_server_url;
use crate::model::ServerKind;
use crate::provider::{ErrorKind, ProviderError, ProviderFactory, Result, ServerProbe};

/// One factory per kind of server.
#[derive(Clone)]
pub struct Factories {
    pub subsonic: Arc<dyn ProviderFactory>,
    pub jellyfin: Arc<dyn ProviderFactory>,
}

impl Factories {
    pub fn get(&self, kind: ServerKind) -> &Arc<dyn ProviderFactory> {
        match kind {
            ServerKind::Subsonic => &self.subsonic,
            ServerKind::Jellyfin => &self.jellyfin,
        }
    }

    /// Detects which kind of server answers at the given address. Tries https first when the user
    /// typed no scheme, then http (common for servers in the home network). Blocks.
    pub fn detect_server(&self, input: &str) -> Result<ServerProbe> {
        let input = input.trim();
        let lower = input.to_ascii_lowercase();
        let candidates = if lower.starts_with("http://") || lower.starts_with("https://") {
            vec![normalize_server_url(input)?]
        } else {
            vec![
                normalize_server_url(&format!("https://{input}"))?,
                normalize_server_url(&format!("http://{input}"))?,
            ]
        };

        let mut last_error = None;
        for url in &candidates {
            // Probe order matters: the first match wins.
            for factory in [&self.subsonic, &self.jellyfin] {
                match factory.probe(url) {
                    Ok(Some(probe)) => return Ok(probe),
                    Ok(None) => {}
                    Err(error) => last_error = Some(error),
                }
            }
        }
        Err(last_error
            .filter(|e| e.kind != ErrorKind::NotFound)
            .unwrap_or_else(|| {
                ProviderError::new(
                    ErrorKind::NotFound,
                    "No supported music server found at this address",
                )
            }))
    }
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;

    use super::*;
    use crate::model::ServerConfig;
    use crate::provider::{LoginInput, LoginResult, MusicProvider};

    type Calls = Arc<Mutex<Vec<String>>>;

    /// Answers the probe of one address; everything else is "not this kind of server".
    struct Prober {
        kind: ServerKind,
        at: &'static str,
        answer: Result<bool>,
        calls: Calls,
    }

    impl ProviderFactory for Prober {
        fn probe(&self, url: &str) -> Result<Option<ServerProbe>> {
            self.calls.lock().push(format!("{:?} {url}", self.kind));
            if url != self.at {
                return Ok(None);
            }
            Ok(self.answer.clone()?.then(|| ServerProbe {
                kind: self.kind,
                server_type: None,
                server_version: None,
                url: url.to_owned(),
            }))
        }

        fn login(&self, _: &LoginInput, _: &ServerProbe) -> Result<LoginResult> {
            Err(ProviderError::unsupported("login"))
        }

        fn connect(&self, _: &ServerConfig, _: &str) -> Result<Arc<dyn MusicProvider>> {
            Err(ProviderError::unsupported("connect"))
        }
    }

    fn factories(
        subsonic: (&'static str, Result<bool>),
        jellyfin: (&'static str, Result<bool>),
    ) -> (Factories, Calls) {
        let calls = Calls::default();
        let prober = |kind, (at, answer)| {
            Arc::new(Prober {
                kind,
                at,
                answer,
                calls: calls.clone(),
            })
        };
        let factories = Factories {
            subsonic: prober(ServerKind::Subsonic, subsonic),
            jellyfin: prober(ServerKind::Jellyfin, jellyfin),
        };
        (factories, calls)
    }

    #[test]
    fn tries_https_first_and_the_adapters_in_order() {
        let (factories, calls) = factories(("", Ok(false)), ("http://music.test", Ok(true)));
        let probe = factories.detect_server(" music.test/ ").unwrap();
        assert_eq!(probe.kind, ServerKind::Jellyfin);
        assert_eq!(probe.url, "http://music.test");
        assert_eq!(
            *calls.lock(),
            [
                "Subsonic https://music.test",
                "Jellyfin https://music.test",
                "Subsonic http://music.test",
                "Jellyfin http://music.test",
            ]
        );
    }

    #[test]
    fn keeps_a_typed_scheme() {
        let (factories, calls) = factories(("http://music.test", Ok(true)), ("", Ok(false)));
        let probe = factories.detect_server("HTTP://music.test").unwrap();
        assert_eq!(probe.kind, ServerKind::Subsonic);
        assert_eq!(calls.lock().len(), 1);
    }

    #[test]
    fn reports_why_nothing_was_found() {
        let down = || Err(ProviderError::new(ErrorKind::Timeout, "slow"));
        let (unreachable, _) = factories(("https://a.test", down()), ("", Ok(false)));
        let error = unreachable.detect_server("a.test").unwrap_err();
        assert_eq!(error.kind, ErrorKind::Timeout);

        let missing = || Err(ProviderError::new(ErrorKind::NotFound, "404"));
        let (other, _) = factories(("https://a.test", missing()), ("", Ok(false)));
        let error = other.detect_server("https://a.test").unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert_eq!(
            error.message,
            "No supported music server found at this address"
        );
    }
}
