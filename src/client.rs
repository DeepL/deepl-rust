use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::AsyncWriteExt;

use crate::auth::AuthKey;
use crate::error::{map_status, Error};
use crate::retry::{execute_with_retry, RetryPolicy, Sleeper, TokioSleeper};
use crate::types::{
    CustomInstruction, DocStatus, DocumentHandle, DocumentStatus, Formality, Glossary,
    GlossaryDictionary, GlossaryDictionaryInfo, GlossaryEntriesResponse, GlossaryLanguagePair,
    GlossaryLanguagePairs, GlossaryList, Language, ModelType, RephraseResponse, SplitSentences,
    StyleRule, StyleRuleList, TagHandling, TagHandlingVersion, TextResult, Tone, TranslateResponse,
    TranslationMemory, TranslationMemoryList, Usage, WriteResult, WritingStyle,
};

/// Total wait budget for document polling before declaring a timeout (5 min).
const POLL_TIMEOUT_MS: u64 = 300_000;
/// Minimum (and default) inter-poll interval.
const POLL_MIN_MS: u64 = 5_000;
/// Maximum inter-poll interval (the `seconds_remaining` hint is clamped to this).
const POLL_MAX_MS: u64 = 30_000;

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
    ///
    /// Panics only if the underlying HTTP client cannot be constructed (e.g. the
    /// TLS backend fails to initialize) — mirroring [`reqwest::Client::new`]. For
    /// configurable, fallible construction use [`DeepL::builder`].
    pub fn new(auth_key: impl Into<String>) -> Self {
        Self::builder(auth_key)
            .build()
            .expect("default DeepL client construction cannot fail")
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

    /// Create a multilingual (v3) glossary from one or more dictionaries.
    ///
    /// Each [`GlossaryDictionary`] carries its entries inline; supply them as
    /// TSV or CSV via [`EntriesFormat`](crate::EntriesFormat).
    pub async fn create_glossary(
        &self,
        name: impl Into<String>,
        dictionaries: Vec<GlossaryDictionary>,
    ) -> Result<Glossary, Error> {
        let body = CreateGlossaryRequest {
            name: name.into(),
            dictionaries,
        };
        self.send_json(reqwest::Method::POST, "/v3/glossaries", &body)
            .await
    }

    /// List all glossaries and their metadata (without entries).
    pub async fn list_glossaries(&self) -> Result<Vec<Glossary>, Error> {
        let wrapper: GlossaryList = self.get_json("/v3/glossaries", &[]).await?;
        Ok(wrapper.glossaries)
    }

    /// Fetch a single glossary's metadata by ID.
    pub async fn get_glossary(&self, glossary_id: impl AsRef<str>) -> Result<Glossary, Error> {
        let path = format!("/v3/glossaries/{}", glossary_id.as_ref());
        self.get_json(&path, &[]).await
    }

    /// Delete a glossary by ID.
    pub async fn delete_glossary(&self, glossary_id: impl AsRef<str>) -> Result<(), Error> {
        let path = format!("/v3/glossaries/{}", glossary_id.as_ref());
        self.send_no_content(reqwest::Method::DELETE, &path, &[])
            .await
    }

    /// Rename a glossary (a `PATCH` of just its `name`).
    pub async fn rename_glossary(
        &self,
        glossary_id: impl AsRef<str>,
        name: impl Into<String>,
    ) -> Result<Glossary, Error> {
        let path = format!("/v3/glossaries/{}", glossary_id.as_ref());
        let body = NameBody { name: name.into() };
        self.send_json(reqwest::Method::PATCH, &path, &body).await
    }

    /// Fetch the entries of one glossary dictionary, identified by its language
    /// pair. The returned [`GlossaryDictionary`] carries the entries as a TSV
    /// string.
    pub async fn get_glossary_entries(
        &self,
        glossary_id: impl AsRef<str>,
        source_lang: impl AsRef<str>,
        target_lang: impl AsRef<str>,
    ) -> Result<GlossaryDictionary, Error> {
        let path = format!("/v3/glossaries/{}/entries", glossary_id.as_ref());
        let wrapper: GlossaryEntriesResponse = self
            .get_json(
                &path,
                &[
                    ("source_lang", source_lang.as_ref()),
                    ("target_lang", target_lang.as_ref()),
                ],
            )
            .await?;
        wrapper.dictionaries.into_iter().next().ok_or(Error::Api {
            status: 200,
            body: "glossary entries response contained no dictionary".to_string(),
        })
    }

    /// Create or replace the dictionary for one language pair in a glossary,
    /// returning its updated [`GlossaryDictionaryInfo`].
    pub async fn replace_glossary_dictionary(
        &self,
        glossary_id: impl AsRef<str>,
        dictionary: GlossaryDictionary,
    ) -> Result<GlossaryDictionaryInfo, Error> {
        let path = format!("/v3/glossaries/{}/dictionaries", glossary_id.as_ref());
        self.send_json(reqwest::Method::PUT, &path, &dictionary)
            .await
    }

    /// Delete the dictionary for one language pair from a glossary.
    pub async fn delete_glossary_dictionary(
        &self,
        glossary_id: impl AsRef<str>,
        source_lang: impl AsRef<str>,
        target_lang: impl AsRef<str>,
    ) -> Result<(), Error> {
        let path = format!("/v3/glossaries/{}/dictionaries", glossary_id.as_ref());
        self.send_no_content(
            reqwest::Method::DELETE,
            &path,
            &[
                ("source_lang", source_lang.as_ref()),
                ("target_lang", target_lang.as_ref()),
            ],
        )
        .await
    }

    /// Begin a rephrase ("write") request to improve `texts` in place. Chain
    /// optional setters ([`RephraseText::target_lang`], [`writing_style`],
    /// [`tone`]) and finish with [`RephraseText::send`].
    ///
    /// `writing_style` and `tone` are mutually exclusive; setting one clears the
    /// other.
    ///
    /// [`writing_style`]: RephraseText::writing_style
    /// [`tone`]: RephraseText::tone
    pub fn rephrase_text<I, S>(&self, texts: I) -> RephraseText<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        RephraseText {
            client: self,
            req: RephraseRequest {
                text: texts.into_iter().map(Into::into).collect(),
                target_lang: None,
                writing_style: None,
                tone: None,
            },
        }
    }

    /// Begin creating a style rule list for `language`. Chain optional setters
    /// ([`CreateStyleRule::configured_rules`],
    /// [`CreateStyleRule::custom_instructions`]) and finish with
    /// [`CreateStyleRule::send`]. New optional parameters are added as setters,
    /// keeping additions SemVer-compatible.
    pub fn create_style_rule(
        &self,
        name: impl Into<String>,
        language: impl Into<String>,
    ) -> CreateStyleRule<'_> {
        CreateStyleRule {
            client: self,
            req: CreateStyleRuleRequest {
                name: name.into(),
                language: language.into(),
                configured_rules: None,
                custom_instructions: Vec::new(),
            },
        }
    }

    /// List style rule lists. With `detailed`, each carries its configured rules
    /// and custom instructions; otherwise only metadata.
    pub async fn list_style_rules(&self, detailed: bool) -> Result<Vec<StyleRule>, Error> {
        let query: &[(&str, &str)] = if detailed {
            &[("detailed", "true")]
        } else {
            &[]
        };
        let wrapper: StyleRuleList = self.get_json("/v3/style_rules", query).await?;
        Ok(wrapper.style_rules)
    }

    /// Fetch a single style rule list (with full detail) by ID.
    pub async fn get_style_rule(&self, style_id: impl AsRef<str>) -> Result<StyleRule, Error> {
        let path = format!("/v3/style_rules/{}", style_id.as_ref());
        self.get_json(&path, &[]).await
    }

    /// Rename a style rule list (a `PATCH` of just its `name`).
    pub async fn rename_style_rule(
        &self,
        style_id: impl AsRef<str>,
        name: impl Into<String>,
    ) -> Result<StyleRule, Error> {
        let path = format!("/v3/style_rules/{}", style_id.as_ref());
        let body = NameBody { name: name.into() };
        self.send_json(reqwest::Method::PATCH, &path, &body).await
    }

    /// Delete a style rule list by ID.
    pub async fn delete_style_rule(&self, style_id: impl AsRef<str>) -> Result<(), Error> {
        let path = format!("/v3/style_rules/{}", style_id.as_ref());
        self.send_no_content(reqwest::Method::DELETE, &path, &[])
            .await
    }

    /// Replace all configured rules of a style rule list, returning the updated
    /// list.
    pub async fn replace_configured_rules(
        &self,
        style_id: impl AsRef<str>,
        configured_rules: serde_json::Value,
    ) -> Result<StyleRule, Error> {
        let path = format!("/v3/style_rules/{}/configured_rules", style_id.as_ref());
        let body = ConfiguredRulesRequest { configured_rules };
        self.send_json(reqwest::Method::PUT, &path, &body).await
    }

    /// Add a custom instruction to a style rule list, returning the updated list.
    pub async fn add_custom_instruction(
        &self,
        style_id: impl AsRef<str>,
        instruction: NewCustomInstruction,
    ) -> Result<StyleRule, Error> {
        let path = format!("/v3/style_rules/{}/custom_instructions", style_id.as_ref());
        self.send_json(reqwest::Method::POST, &path, &instruction)
            .await
    }

    /// Fetch a single custom instruction by its ID.
    pub async fn get_custom_instruction(
        &self,
        style_id: impl AsRef<str>,
        instruction_id: impl AsRef<str>,
    ) -> Result<CustomInstruction, Error> {
        let path = format!(
            "/v3/style_rules/{}/custom_instructions/{}",
            style_id.as_ref(),
            instruction_id.as_ref()
        );
        self.get_json(&path, &[]).await
    }

    /// Replace a custom instruction, returning the updated instruction.
    pub async fn replace_custom_instruction(
        &self,
        style_id: impl AsRef<str>,
        instruction_id: impl AsRef<str>,
        instruction: NewCustomInstruction,
    ) -> Result<CustomInstruction, Error> {
        let path = format!(
            "/v3/style_rules/{}/custom_instructions/{}",
            style_id.as_ref(),
            instruction_id.as_ref()
        );
        self.send_json(reqwest::Method::PUT, &path, &instruction)
            .await
    }

    /// Delete a custom instruction from a style rule list.
    pub async fn delete_custom_instruction(
        &self,
        style_id: impl AsRef<str>,
        instruction_id: impl AsRef<str>,
    ) -> Result<(), Error> {
        let path = format!(
            "/v3/style_rules/{}/custom_instructions/{}",
            style_id.as_ref(),
            instruction_id.as_ref()
        );
        self.send_no_content(reqwest::Method::DELETE, &path, &[])
            .await
    }

    /// List the translation memories on the account.
    pub async fn list_translation_memories(&self) -> Result<Vec<TranslationMemory>, Error> {
        let wrapper: TranslationMemoryList = self.get_json("/v3/translation_memories", &[]).await?;
        Ok(wrapper.translation_memories)
    }

    /// Upload a document for translation, returning the [`DocumentHandle`] used
    /// to poll and download.
    ///
    /// This is **not** retried: DeepL bills on acceptance, so a retried upload
    /// could double-bill.
    pub async fn upload_document(&self, upload: DocumentUpload) -> Result<DocumentHandle, Error> {
        let url = format!("{}/v2/document", self.base_url);

        let mut form = reqwest::multipart::Form::new().text("target_lang", upload.target_lang);
        if let Some(source) = upload.source_lang {
            form = form.text("source_lang", source);
        }
        if let Some(formality) = upload.formality {
            form = form.text("formality", formality_param(formality));
        }
        form = form.part(
            "file",
            reqwest::multipart::Part::bytes(upload.content).file_name(upload.filename),
        );

        let resp = self
            .http
            .post(&url)
            .header("Authorization", self.auth_key.header_value())
            .multipart(form)
            .send()
            .await
            .map_err(Error::network)?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(map_status(status.as_u16(), body));
        }
        resp.json().await.map_err(Error::network)
    }

    /// Fetch the current status of a document translation.
    pub async fn document_status(&self, handle: &DocumentHandle) -> Result<DocumentStatus, Error> {
        let url = format!("{}/v2/document/{}", self.base_url, handle.document_id);
        let auth = self.auth_key.header_value();
        let body = DocumentKeyBody {
            document_key: &handle.document_key,
        };
        let resp = execute_with_retry(self.sleeper.as_ref(), &self.policy, || {
            self.http
                .post(url.as_str())
                .header("Authorization", auth.as_str())
                .json(&body)
                .send()
        })
        .await?;
        resp.json().await.map_err(Error::network)
    }

    /// Stream a finished translation to `output`, one chunk at a time so even
    /// large files download with bounded memory.
    pub async fn download_document(
        &self,
        handle: &DocumentHandle,
        output: impl AsRef<Path>,
    ) -> Result<(), Error> {
        let url = format!(
            "{}/v2/document/{}/result",
            self.base_url, handle.document_id
        );
        let body = DocumentKeyBody {
            document_key: &handle.document_key,
        };
        let mut resp = self
            .http
            .post(&url)
            .header("Authorization", self.auth_key.header_value())
            .json(&body)
            .send()
            .await
            .map_err(Error::network)?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status(status.as_u16(), text));
        }

        let mut file = tokio::fs::File::create(output).await?;
        while let Some(chunk) = resp.chunk().await.map_err(Error::network)? {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }

    /// Read a file, upload it, poll to completion, and stream the result to
    /// `output`. On failure the returned [`Error::Document`] carries the handle,
    /// so a caller can re-poll/re-download without re-uploading (re-billing).
    pub async fn translate_document_from_path(
        &self,
        input: impl AsRef<Path>,
        output: impl AsRef<Path>,
        target_lang: impl Into<String>,
    ) -> Result<DocumentStatus, Error> {
        let input = input.as_ref();
        let content = tokio::fs::read(input).await?;
        let filename = input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document")
            .to_string();

        let handle = self
            .upload_document(DocumentUpload {
                filename,
                content,
                target_lang: target_lang.into(),
                source_lang: None,
                formality: None,
            })
            .await?;
        let status = self.poll_document(&handle).await?;
        self.download_document(&handle, output).await?;
        Ok(status)
    }

    /// Poll status until the translation is done or errors, waiting between
    /// polls. The interval honors `seconds_remaining`, clamped to
    /// [`POLL_MIN_MS`]–[`POLL_MAX_MS`] (5 s default, 30 s cap); gives up once the
    /// accumulated wait would exceed [`POLL_TIMEOUT_MS`] (5 minutes). The budget
    /// is measured from the (injected) sleep durations, so it is deterministic in
    /// tests rather than wall-clock-dependent.
    async fn poll_document(&self, handle: &DocumentHandle) -> Result<DocumentStatus, Error> {
        let mut waited_ms: u64 = 0;
        loop {
            let status = self.document_status(handle).await?;
            match status.status {
                DocStatus::Done => return Ok(status),
                DocStatus::Error => {
                    return Err(Error::Document {
                        handle: handle.clone(),
                        message: status
                            .error_message
                            .unwrap_or_else(|| "document translation failed".to_string()),
                    })
                }
                _ => {
                    let wait_ms = status
                        .seconds_remaining
                        .map_or(POLL_MIN_MS, |s| s.saturating_mul(1000))
                        .clamp(POLL_MIN_MS, POLL_MAX_MS);
                    if waited_ms + wait_ms > POLL_TIMEOUT_MS {
                        return Err(Error::Document {
                            handle: handle.clone(),
                            message: "document translation did not finish within 300 seconds"
                                .to_string(),
                        });
                    }
                    self.sleeper.sleep(Duration::from_millis(wait_ms)).await;
                    waited_ms += wait_ms;
                }
            }
        }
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

    /// Send an authenticated request with a JSON `body` through the retry core
    /// and deserialize the JSON response. The glossary mutations routed here are
    /// idempotent by ID, so retrying on 429/5xx is safe.
    async fn send_json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        let url = format!("{}{}", self.base_url, path);
        let auth = self.auth_key.header_value();
        let resp = execute_with_retry(self.sleeper.as_ref(), &self.policy, || {
            self.http
                .request(method.clone(), url.as_str())
                .header("Authorization", auth.as_str())
                .json(body)
                .send()
        })
        .await?;
        resp.json().await.map_err(Error::network)
    }

    /// Send an authenticated request that returns no body (a `204`), discarding
    /// the response. Routed through the retry core (the callers are idempotent).
    async fn send_no_content(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<(), Error> {
        let url = format!("{}{}", self.base_url, path);
        let auth = self.auth_key.header_value();
        execute_with_retry(self.sleeper.as_ref(), &self.policy, || {
            self.http
                .request(method.clone(), url.as_str())
                .header("Authorization", auth.as_str())
                .query(query)
                .send()
        })
        .await?;
        Ok(())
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
    /// set — DeepL rejects a glossary translation with an auto-detected source
    /// (surfaced as [`Error::Api`]); mutually exclusive with
    /// [`glossary_ids`](Self::glossary_ids).
    pub fn glossary_id(mut self, id: impl Into<String>) -> Self {
        self.req.glossary_id = Some(id.into());
        self
    }

    /// Use up to five glossaries. Requires [`source_lang`](Self::source_lang)
    /// (see [`glossary_id`](Self::glossary_id)); mutually exclusive with
    /// [`glossary_id`](Self::glossary_id).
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

/// A pending rephrase request. Add options with the chainable setters, then
/// call [`send`](RephraseText::send).
#[must_use = "a rephrase is only performed when you call .send().await"]
pub struct RephraseText<'a> {
    client: &'a DeepL,
    req: RephraseRequest,
}

impl RephraseText<'_> {
    /// Set the target language to rephrase into (otherwise the source language
    /// is kept).
    pub fn target_lang(mut self, lang: impl Into<String>) -> Self {
        self.req.target_lang = Some(lang.into());
        self
    }

    /// Set the writing style. Clears any [`tone`](Self::tone) (they are mutually
    /// exclusive).
    pub fn writing_style(mut self, style: WritingStyle) -> Self {
        self.req.writing_style = Some(style);
        self.req.tone = None;
        self
    }

    /// Set the tone. Clears any [`writing_style`](Self::writing_style) (they are
    /// mutually exclusive).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.req.tone = Some(tone);
        self.req.writing_style = None;
        self
    }

    /// Perform the rephrase.
    pub async fn send(self) -> Result<Vec<WriteResult>, Error> {
        let client = self.client;
        let url = format!("{}/v2/write/rephrase", client.base_url);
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

        let body: RephraseResponse = resp.json().await.map_err(Error::network)?;
        Ok(body.improvements)
    }
}

#[derive(Serialize)]
struct RephraseRequest {
    text: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    writing_style: Option<WritingStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<Tone>,
}

/// A custom instruction to add to or replace in a style rule list.
#[derive(Serialize)]
pub struct NewCustomInstruction {
    /// A short human-readable label.
    pub label: String,
    /// The instruction text applied during translation.
    pub prompt: String,
    /// The source language the instruction applies to, if scoped to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_language: Option<String>,
}

/// A pending style-rule-list creation. Add options with the chainable setters,
/// then call [`send`](CreateStyleRule::send).
#[must_use = "a style rule list is only created when you call .send().await"]
pub struct CreateStyleRule<'a> {
    client: &'a DeepL,
    req: CreateStyleRuleRequest,
}

impl CreateStyleRule<'_> {
    /// Seed the list with an opaque `configured_rules` object.
    pub fn configured_rules(mut self, rules: serde_json::Value) -> Self {
        self.req.configured_rules = Some(rules);
        self
    }

    /// Seed the list with custom instructions.
    pub fn custom_instructions<I>(mut self, instructions: I) -> Self
    where
        I: IntoIterator<Item = NewCustomInstruction>,
    {
        self.req.custom_instructions = instructions.into_iter().collect();
        self
    }

    /// Create the style rule list.
    pub async fn send(self) -> Result<StyleRule, Error> {
        self.client
            .send_json(reqwest::Method::POST, "/v3/style_rules", &self.req)
            .await
    }
}

/// Body of `POST /v3/style_rules`.
#[derive(Serialize)]
struct CreateStyleRuleRequest {
    name: String,
    language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    configured_rules: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    custom_instructions: Vec<NewCustomInstruction>,
}

/// Body of `PUT /v3/style_rules/{id}/configured_rules`.
#[derive(Serialize)]
struct ConfiguredRulesRequest {
    configured_rules: serde_json::Value,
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

/// Body of `POST /v3/glossaries`.
#[derive(Serialize)]
struct CreateGlossaryRequest {
    name: String,
    dictionaries: Vec<GlossaryDictionary>,
}

/// Body of the name-only updates: the glossary and style-rule rename `PATCH`es.
#[derive(Serialize)]
struct NameBody {
    name: String,
}

/// A document to translate, for [`DeepL::upload_document`].
pub struct DocumentUpload {
    /// The filename sent in the multipart `file` part (DeepL infers the format
    /// from its extension).
    pub filename: String,
    /// The raw document bytes.
    pub content: Vec<u8>,
    /// The target language (e.g. `"DE"`).
    pub target_lang: String,
    /// Optional source language (otherwise auto-detected).
    pub source_lang: Option<String>,
    /// Optional formality.
    pub formality: Option<Formality>,
}

/// The multipart form value for a formality (the document API takes form
/// fields, not JSON).
fn formality_param(formality: Formality) -> &'static str {
    match formality {
        Formality::Default => "default",
        Formality::More => "more",
        Formality::Less => "less",
        Formality::PreferMore => "prefer_more",
        Formality::PreferLess => "prefer_less",
    }
}

/// Body of the status and result endpoints: just the document key.
#[derive(Serialize)]
struct DocumentKeyBody<'a> {
    document_key: &'a str,
}

/// The bare library token of the `User-Agent` (`deepl-rust/<version>`).
const USER_AGENT_BASE: &str = concat!("deepl-rust/", env!("CARGO_PKG_VERSION"));

/// The platform-info suffix appended to the default `User-Agent` (e.g.
/// `(macos; aarch64)`), unless disabled via
/// [`DeepLBuilder::send_platform_info`].
fn platform_info() -> String {
    format!("({}; {})", std::env::consts::OS, std::env::consts::ARCH)
}

/// Builder for [`DeepL`].
///
/// The HTTP client pools connections by default (and is shared across clones of
/// the resulting [`DeepL`]).
pub struct DeepLBuilder {
    auth_key: String,
    base_url: Option<String>,
    sleeper: Option<Arc<dyn Sleeper>>,
    timeout: Option<Duration>,
    proxy: Option<String>,
    accept_invalid_certs: bool,
    user_agent: Option<String>,
    send_platform_info: bool,
}

impl DeepLBuilder {
    fn new(auth_key: impl Into<String>) -> Self {
        Self {
            auth_key: auth_key.into(),
            base_url: None,
            sleeper: None,
            timeout: None,
            proxy: None,
            accept_invalid_certs: false,
            user_agent: None,
            send_platform_info: true,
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

    /// Set a total per-request timeout (applies to each attempt).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Route requests through an HTTP/HTTPS proxy. The URL is validated when the
    /// client is built (an invalid URL surfaces as [`Error::Config`]).
    pub fn proxy(mut self, url: impl Into<String>) -> Self {
        self.proxy = Some(url.into());
        self
    }

    /// Disable TLS certificate verification. **Dangerous** — only for testing
    /// against a server with a self-signed certificate; never in production.
    pub fn danger_accept_invalid_certs(mut self, accept: bool) -> Self {
        self.accept_invalid_certs = accept;
        self
    }

    /// Override the `User-Agent` header entirely (suppresses the default token
    /// and platform info).
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }

    /// Whether the default `User-Agent` appends platform info (OS and
    /// architecture, e.g. `deepl-rust/<version> (macos; aarch64)`). Defaults to
    /// `true`; set `false` to send only `deepl-rust/<version>`. Ignored when a
    /// full [`user_agent`](Self::user_agent) override is set.
    pub fn send_platform_info(mut self, send: bool) -> Self {
        self.send_platform_info = send;
        self
    }

    /// Finalize the client, resolving the base URL if one was not set.
    ///
    /// Returns [`Error::Config`] if a configured option (e.g. an invalid proxy
    /// URL) cannot be applied.
    pub fn build(self) -> Result<DeepL, Error> {
        let auth_key = AuthKey::new(self.auth_key);
        let base_url = self.base_url.unwrap_or_else(|| {
            if auth_key.is_free() {
                FREE_API_URL
            } else {
                PRO_API_URL
            }
            .to_string()
        });

        let user_agent = self.user_agent.unwrap_or_else(|| {
            if self.send_platform_info {
                format!("{USER_AGENT_BASE} {}", platform_info())
            } else {
                USER_AGENT_BASE.to_string()
            }
        });
        let mut http = reqwest::Client::builder().user_agent(user_agent);
        if let Some(timeout) = self.timeout {
            http = http.timeout(timeout);
        }
        if let Some(url) = self.proxy {
            http = http.proxy(reqwest::Proxy::all(url).map_err(Error::config)?);
        }
        if self.accept_invalid_certs {
            http = http.danger_accept_invalid_certs(true);
        }
        let http = http.build().map_err(Error::config)?;

        Ok(DeepL {
            http,
            base_url,
            auth_key,
            sleeper: self.sleeper.unwrap_or_else(|| Arc::new(TokioSleeper)),
            policy: RetryPolicy::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_the_auth_key() {
        let client = DeepL::builder("super-secret:fx")
            .server_url("http://localhost")
            .build()
            .unwrap();
        let dbg = format!("{client:?}");
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains("super-secret"));
    }

    #[test]
    fn invalid_proxy_url_is_a_config_error() {
        let result = DeepL::builder("k:fx").proxy("not a url").build();
        assert!(matches!(result, Err(Error::Config(_))));
    }
}
