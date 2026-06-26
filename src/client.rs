use std::fmt;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::auth::AuthKey;
use crate::error::Error;
use crate::retry::{execute_with_retry, RetryPolicy, Sleeper, TokioSleeper};
use crate::types::{
    Formality, GlossaryLanguagePair, GlossaryLanguagePairs, Language, ModelType, SplitSentences,
    TagHandling, TagHandlingVersion, TextResult, TranslateResponse, Usage,
};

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

    /// Begin a translation request. `texts` and `target_lang` are required;
    /// chain optional setters (e.g. [`TranslateText::formality`]) and finish
    /// with [`TranslateText::send`].
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepL) -> Result<(), deepl::Error> {
    /// let out = client.translate_text(["Hello"], "DE").send().await?;
    /// # let _ = out; Ok(())
    /// # }
    /// ```
    pub fn translate_text<I, S>(
        &self,
        texts: I,
        target_lang: impl Into<String>,
    ) -> TranslateText<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        TranslateText {
            client: self,
            req: TranslateRequest {
                text: texts.into_iter().map(Into::into).collect(),
                target_lang: target_lang.into(),
                source_lang: None,
                context: None,
                formality: None,
                model_type: None,
                split_sentences: None,
                preserve_formatting: None,
                outline_detection: None,
                glossary_id: None,
                glossary_ids: Vec::new(),
                style_id: None,
                tag_handling: None,
                tag_handling_version: None,
                splitting_tags: Vec::new(),
                non_splitting_tags: Vec::new(),
                ignore_tags: Vec::new(),
                translation_memory_id: None,
                translation_memory_threshold: None,
                custom_instructions: Vec::new(),
                show_billed_characters: None,
            },
        }
    }

    /// The source languages the API can translate from.
    ///
    /// `supports_formality` is always `false` on source languages.
    pub async fn get_source_languages(&self) -> Result<Vec<Language>, Error> {
        self.get_json("/v2/languages", &[("type", "source")]).await
    }

    /// The target languages the API can translate into, including which support
    /// the `formality` option.
    pub async fn get_target_languages(&self) -> Result<Vec<Language>, Error> {
        self.get_json("/v2/languages", &[("type", "target")]).await
    }

    /// Account usage and limits for the current billing period.
    pub async fn get_usage(&self) -> Result<Usage, Error> {
        self.get_json("/v2/usage", &[]).await
    }

    /// The source/target language pairs supported for glossaries.
    pub async fn get_glossary_language_pairs(&self) -> Result<Vec<GlossaryLanguagePair>, Error> {
        let wrapper: GlossaryLanguagePairs =
            self.get_json("/v2/glossary-language-pairs", &[]).await?;
        Ok(wrapper.supported_languages)
    }

    /// Issue an authenticated `GET` through the retry core and deserialize the
    /// JSON body. Shared by the parameterless read endpoints.
    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, Error> {
        let url = format!("{}{}", self.base_url, path);
        let auth = self.auth_key.header_value();
        let resp = execute_with_retry(self.sleeper.as_ref(), &self.policy, || {
            self.http
                .get(url.as_str())
                .header("Authorization", auth.as_str())
                .query(query)
                .send()
        })
        .await?;
        resp.json().await.map_err(Error::network)
    }
}

/// A pending text-translation request. Add options with the chainable setters,
/// then call [`send`](TranslateText::send).
///
/// New optional parameters are added as methods, keeping additions
/// SemVer-compatible.
#[must_use = "a translation is only performed when you call .send().await"]
pub struct TranslateText<'a> {
    client: &'a DeepL,
    req: TranslateRequest,
}

impl TranslateText<'_> {
    /// Set the source language (otherwise DeepL auto-detects).
    pub fn source_lang(mut self, lang: impl Into<String>) -> Self {
        self.req.source_lang = Some(lang.into());
        self
    }

    /// Set the target-language formality.
    pub fn formality(mut self, formality: Formality) -> Self {
        self.req.formality = Some(formality);
        self
    }

    /// Provide context that influences the translation but is not itself
    /// translated or billed.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.req.context = Some(context.into());
        self
    }

    /// Select the translation model.
    pub fn model_type(mut self, model_type: ModelType) -> Self {
        self.req.model_type = Some(model_type);
        self
    }

    /// Control how the input is split into sentences.
    pub fn split_sentences(mut self, split: SplitSentences) -> Self {
        self.req.split_sentences = Some(split);
        self
    }

    /// Preserve the source formatting instead of letting the engine correct it.
    pub fn preserve_formatting(mut self, preserve: bool) -> Self {
        self.req.preserve_formatting = Some(preserve);
        self
    }

    /// Toggle automatic XML outline detection (only meaningful with
    /// `tag_handling = xml`; defaults to `true` server-side).
    pub fn outline_detection(mut self, detect: bool) -> Self {
        self.req.outline_detection = Some(detect);
        self
    }

    /// Use a single glossary. Requires [`source_lang`](Self::source_lang) to be
    /// set; mutually exclusive with [`glossary_ids`](Self::glossary_ids).
    pub fn glossary_id(mut self, id: impl Into<String>) -> Self {
        self.req.glossary_id = Some(id.into());
        self
    }

    /// Use up to five glossaries. Requires [`source_lang`](Self::source_lang);
    /// mutually exclusive with [`glossary_id`](Self::glossary_id).
    pub fn glossary_ids<I, S>(mut self, ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.glossary_ids = ids.into_iter().map(Into::into).collect();
        self
    }

    /// Apply a style rule list (the `style_id` parameter).
    pub fn style_id(mut self, id: impl Into<String>) -> Self {
        self.req.style_id = Some(id.into());
        self
    }

    /// Enable tag handling for XML or HTML input.
    pub fn tag_handling(mut self, tag_handling: TagHandling) -> Self {
        self.req.tag_handling = Some(tag_handling);
        self
    }

    /// Select the tag-handling algorithm version.
    pub fn tag_handling_version(mut self, version: TagHandlingVersion) -> Self {
        self.req.tag_handling_version = Some(version);
        self
    }

    /// Use a translation memory by ID.
    pub fn translation_memory_id(mut self, id: impl Into<String>) -> Self {
        self.req.translation_memory_id = Some(id.into());
        self
    }

    /// Minimum match percentage (0–100) for a translation-memory segment to
    /// apply.
    pub fn translation_memory_threshold(mut self, threshold: u8) -> Self {
        self.req.translation_memory_threshold = Some(threshold);
        self
    }

    /// Up to ten natural-language instructions that customize the translation
    /// (next-gen models only).
    pub fn custom_instructions<I, S>(mut self, instructions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.custom_instructions = instructions.into_iter().map(Into::into).collect();
        self
    }

    /// XML tags that should always cause sentence splits.
    pub fn splitting_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.splitting_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// XML tags that should never cause sentence splits.
    pub fn non_splitting_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.non_splitting_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// XML tags marking text that should not be translated.
    pub fn ignore_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.ignore_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Request `billed_characters` in each [`TextResult`].
    pub fn show_billed_characters(mut self, show: bool) -> Self {
        self.req.show_billed_characters = Some(show);
        self
    }

    /// Perform the translation.
    pub async fn send(self) -> Result<Vec<TextResult>, Error> {
        let client = self.client;
        let url = format!("{}/v2/translate", client.base_url);
        let auth = client.auth_key.header_value();
        let req = &self.req;

        let resp = execute_with_retry(client.sleeper.as_ref(), &client.policy, || {
            client
                .http
                .post(url.as_str())
                .header("Authorization", auth.as_str())
                .json(req)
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
    context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    formality: Option<Formality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_type: Option<ModelType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    split_sentences: Option<SplitSentences>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preserve_formatting: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline_detection: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    glossary_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    glossary_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag_handling: Option<TagHandling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag_handling_version: Option<TagHandlingVersion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    splitting_tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    non_splitting_tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ignore_tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_memory_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_memory_threshold: Option<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    custom_instructions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    show_billed_characters: Option<bool>,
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
