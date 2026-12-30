//! The settings of the agent, from environment variables and files.

use std::{ffi::OsString, fs, io, path::PathBuf};

use axum::http::Uri;
use paigasus_helikon_runtime_axum::{BearerAuth, BearerAuthError};
use thiserror::Error;

/// The settings of the agent.
///
/// This type has no `Debug` implementation, because it holds the gateway key.
pub struct Config {
    /// The model name that the gateway knows.
    pub model: String,
    /// The base URL of the gateway. The provider adds `/v1/messages`.
    pub gateway_url: String,
    /// The API key for the gateway.
    pub gateway_api_key: String,
    /// The bearer check of the AG-UI path. With `None`, each caller can use the agent.
    pub bearer: Option<BearerAuth>,
}

/// A setting is not correct. No variant holds a key or a bearer value.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("the environment variable {0} is not set, is empty or is not valid UTF-8")]
    Missing(&'static str),
    #[error(
        "GATEWAY_URL must be an http or https URL with a host, and no user, query or fragment"
    )]
    GatewayUrl,
    #[error("cannot read the file in GATEWAY_API_KEY_FILE")]
    KeyFile(#[source] io::Error),
    #[error("the file in GATEWAY_API_KEY_FILE must hold one line of visible ASCII characters")]
    Key,
    #[error("AGENT_BEARER_FILE is set, but its value cannot be used")]
    Bearer(#[from] BearerAuthError),
}

impl Config {
    /// Read the settings from the environment of this process.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    /// Read the settings. `get` gives the value of an environment variable.
    pub fn from_lookup(get: impl Fn(&str) -> Option<OsString>) -> Result<Self, ConfigError> {
        let text = |name| {
            get(name)
                .and_then(|value| value.into_string().ok())
                .filter(|value| !value.trim().is_empty())
                .ok_or(ConfigError::Missing(name))
        };
        let model = text("MODEL")?;
        let gateway_url = text("GATEWAY_URL")?;
        check_url(&gateway_url)?;

        let key_file = get("GATEWAY_API_KEY_FILE")
            .filter(|path| !path.is_empty())
            .ok_or(ConfigError::Missing("GATEWAY_API_KEY_FILE"))?;
        let key = fs::read(PathBuf::from(key_file)).map_err(ConfigError::KeyFile)?;
        // A secret file often ends with a newline.
        let key = key.trim_ascii();
        if key.is_empty() || !key.iter().all(u8::is_ascii_graphic) {
            return Err(ConfigError::Key);
        }

        // A variable that is set but empty is an error. It must not turn the check off.
        let bearer = get("AGENT_BEARER_FILE")
            .map(|path| BearerAuth::from_file(PathBuf::from(path)))
            .transpose()?;

        Ok(Self {
            model,
            gateway_url,
            gateway_api_key: String::from_utf8_lossy(key).into_owned(),
            bearer,
        })
    }
}

/// The error does not show the URL, because a URL can hold a password.
fn check_url(url: &str) -> Result<(), ConfigError> {
    let uri: Uri = url.parse().map_err(|_| ConfigError::GatewayUrl)?;
    let scheme = matches!(uri.scheme_str(), Some("http" | "https"));
    let host = uri.host().is_some_and(|host| !host.is_empty());
    if scheme && host && !url.contains(['@', '?', '#']) {
        Ok(())
    } else {
        Err(ConfigError::GatewayUrl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that is removed at the end of the test.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, content: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "paigasus-example-agent-{}-{name}",
                std::process::id()
            ));
            fs::write(&path, content).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    /// Read a correct configuration in which `changes` replace or remove variables.
    fn read(key: &TempFile, changes: &[(&str, Option<&str>)]) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| {
            if let Some((_, value)) = changes.iter().find(|(changed, _)| *changed == name) {
                return value.map(OsString::from);
            }
            match name {
                "MODEL" => Some("some-model".into()),
                "GATEWAY_URL" => Some("http://gateway.example:8088".into()),
                "GATEWAY_API_KEY_FILE" => Some(key.0.clone().into()),
                _ => None,
            }
        })
    }

    fn error(result: Result<Config, ConfigError>) -> ConfigError {
        result.err().expect("the configuration must be refused")
    }

    #[test]
    fn a_correct_configuration_is_accepted_and_the_key_is_trimmed() {
        let key = TempFile::new("good", "test-key\n");
        let config = read(&key, &[]).ok().unwrap();
        assert_eq!(config.model, "some-model");
        assert_eq!(config.gateway_url, "http://gateway.example:8088");
        assert_eq!(config.gateway_api_key, "test-key");
        assert!(config.bearer.is_none());
    }

    #[test]
    fn a_missing_or_empty_variable_is_an_error() {
        let key = TempFile::new("missing", "test-key");
        for name in ["MODEL", "GATEWAY_URL", "GATEWAY_API_KEY_FILE"] {
            for value in [None, Some("")] {
                let error = error(read(&key, &[(name, value)]));
                assert!(matches!(error, ConfigError::Missing(n) if n == name));
            }
        }
    }

    #[test]
    fn a_wrong_url_is_an_error_that_does_not_show_the_url() {
        let key = TempFile::new("url", "test-key");
        for url in [
            "gateway.example",
            "/v1",
            "ftp://gateway.example",
            "http://",
            "http://user:hidden@gateway.example",
            "http://gateway.example/?hidden",
            "http://gateway.example/#hidden",
        ] {
            let error = error(read(&key, &[("GATEWAY_URL", Some(url))]));
            assert!(matches!(error, ConfigError::GatewayUrl), "{url}");
            assert!(!format!("{error:?} {error}").contains("hidden"));
        }
    }

    #[test]
    fn a_wrong_key_file_is_an_error_that_does_not_show_the_content() {
        let key = TempFile::new("no-file", "test-key");
        let missing = [("GATEWAY_API_KEY_FILE", Some("/does/not/exist"))];
        assert!(matches!(
            error(read(&key, &missing)),
            ConfigError::KeyFile(_)
        ));
        for (name, content) in [
            ("empty", " \n"),
            ("two", "hidden\nhidden"),
            ("utf8", "hidden-é"),
        ] {
            let error = error(read(&TempFile::new(name, content), &[]));
            assert!(matches!(error, ConfigError::Key), "{name}");
            assert!(!format!("{error:?} {error}").contains("hidden"));
        }
    }

    #[test]
    fn the_bearer_check_is_on_only_with_a_usable_file() {
        let key = TempFile::new("bearer-key", "test-key");
        let bearer = TempFile::new("bearer", "a-long-enough-test-value\n");
        let set = |path| [("AGENT_BEARER_FILE", Some(path))];
        let config = read(&key, &set(bearer.0.to_str().unwrap())).ok().unwrap();
        assert!(config.bearer.is_some());

        let empty = TempFile::new("bearer-empty", "\n");
        for path in ["", "/does/not/exist", empty.0.to_str().unwrap()] {
            let error = error(read(&key, &set(path)));
            assert!(matches!(error, ConfigError::Bearer(_)), "{path}");
        }
    }
}
