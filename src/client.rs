use serde::Serialize;

use crate::error::{map_status, Error};
use crate::types::{Formality, TextResult, TranslateResponse};

const FREE_API_URL: &str = "https://api-free.deepl.com";
const PRO_API_URL: &str = "https://api.deepl.com";

/// Async DeepL API client. Cheap to clone (shares the underlying connection
/// pool).
#[derive(Clone)]
pub struct DeepL {
    http: reqwest::Client,
    base_url: String,
    auth_key: String,
}

impl DeepL {
    /// Construct a client, auto-detecting the free vs pro endpoint from the
    /// auth key (a `:fx` suffix denotes a free-tier key).
    pub fn new(auth_key: impl Into<String>) -> Self {
        Self::builder(auth_key).build()
    }

    /// Start a [`DeepLBuilder`] for finer control (e.g. overriding the base
    /// URL against a mock server).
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

        let resp = self
            .http
            .post(format!("{}/v2/translate", self.base_url))
            .header("Authorization", format!("DeepL-Auth-Key {}", self.auth_key))
            .json(&req)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(map_status(status.as_u16(), body));
        }

        let body: TranslateResponse = resp.json().await?;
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
}

impl DeepLBuilder {
    fn new(auth_key: impl Into<String>) -> Self {
        Self {
            auth_key: auth_key.into(),
            base_url: None,
        }
    }

    /// Override the API base URL — used to point tests at a mock server.
    pub fn server_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into());
        self
    }

    /// Finalize the client, resolving the base URL if one was not set.
    pub fn build(self) -> DeepL {
        let base_url = self.base_url.unwrap_or_else(|| {
            if is_free_key(&self.auth_key) {
                FREE_API_URL
            } else {
                PRO_API_URL
            }
            .to_string()
        });

        DeepL {
            http: reqwest::Client::new(),
            base_url,
            auth_key: self.auth_key,
        }
    }
}

/// DeepL free API keys carry a `:fx` suffix.
fn is_free_key(key: &str) -> bool {
    key.trim_end().ends_with(":fx")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_keys_resolve_to_the_free_endpoint() {
        assert!(is_free_key("abc-123:fx"));
        assert!(!is_free_key("abc-123"));
    }
}
