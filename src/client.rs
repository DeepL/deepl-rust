use std::fmt;
use std::sync::Arc;

use serde::Serialize;

use crate::auth::AuthKey;
use crate::error::Error;
use crate::retry::{execute_with_retry, RetryPolicy, Sleeper, TokioSleeper};
use crate::types::{Formality, TextResult, TranslateResponse};

const FREE_API_URL: &str = "https://api-free.deepl.com";
const PRO_API_URL: &str = "https://api.deepl.com";

/// Async DeepL API client. Cheap to clone (shares the underlying connection
/// pool).
#[derive(Clone)]
pub struct DeepL {
    http: reqwest::Client,
    base_url: String,
    auth_key: AuthKey,
    sleeper: Arc<dyn Sleeper>,
    policy: RetryPolicy,
}

impl fmt::Debug for DeepL {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeepL")
            .field("base_url", &self.base_url)
            .field("auth_key", &self.auth_key)
            .finish_non_exhaustive()
    }
}

impl DeepL {
    /// Construct a client, auto-detecting the free vs pro endpoint from the
    /// auth key (a `:fx` suffix denotes a free-tier key).
    pub fn new(auth_key: impl Into<String>) -> Self {
        Self::builder(auth_key).build()
    }

    /// Start a [`DeepLBuilder`] for finer control (base URL override, custom
    /// [`Sleeper`]).
    pub fn builder(auth_key: impl Into<String>) -> DeepLBuilder {
        DeepLBuilder::new(auth_key)
    }

    /// Translate one or more texts into `target_lang` (e.g. `"DE"`).
    ///
    /// Currently exposes only the target language; the full option set (source
    /// language, formality, glossary, context, model type, tag handling) is
    /// planned.
    pub async fn translate_text<I, S>(
        &self,
        texts: I,
        target_lang: &str,
    ) -> Result<Vec<TextResult>, Error>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let req = TranslateRequest {
            text: texts.into_iter().map(Into::into).collect(),
            target_lang: target_lang.to_string(),
            source_lang: None,
            formality: None,
        };

        let url = format!("{}/v2/translate", self.base_url);
        let auth = self.auth_key.header_value();

        let resp = execute_with_retry(self.sleeper.as_ref(), &self.policy, || {
            self.http
                .post(url.as_str())
                .header("Authorization", auth.as_str())
                .json(&req)
                .send()
        })
        .await?;

        let body: TranslateResponse = resp.json().await.map_err(Error::network)?;
        Ok(body.translations)
    }
}

#[derive(Serialize)]
struct TranslateRequest {
    text: Vec<String>,
    target_lang: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    formality: Option<Formality>,
}

/// Builder for [`DeepL`].
pub struct DeepLBuilder {
    auth_key: String,
    base_url: Option<String>,
    sleeper: Option<Arc<dyn Sleeper>>,
}

impl DeepLBuilder {
    fn new(auth_key: impl Into<String>) -> Self {
        Self {
            auth_key: auth_key.into(),
            base_url: None,
            sleeper: None,
        }
    }

    /// Override the API base URL — used to point tests at a mock server.
    pub fn server_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into());
        self
    }

    /// Inject a custom [`Sleeper`] for retry backoff (default: [`TokioSleeper`]).
    /// Tests use this to assert backoff deterministically.
    pub fn sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = Some(sleeper);
        self
    }

    /// Finalize the client, resolving the base URL if one was not set.
    pub fn build(self) -> DeepL {
        let auth_key = AuthKey::new(self.auth_key);
        let base_url = self.base_url.unwrap_or_else(|| {
            if auth_key.is_free() {
                FREE_API_URL
            } else {
                PRO_API_URL
            }
            .to_string()
        });

        DeepL {
            http: reqwest::Client::new(),
            base_url,
            auth_key,
            sleeper: self.sleeper.unwrap_or_else(|| Arc::new(TokioSleeper)),
            policy: RetryPolicy::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_the_auth_key() {
        let client = DeepL::builder("super-secret:fx")
            .server_url("http://localhost")
            .build();
        let dbg = format!("{client:?}");
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains("super-secret"));
    }
}
