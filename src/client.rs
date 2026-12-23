use std::fmt;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::auth::AuthKey;
use crate::error::Error;
use crate::retry::{self, Body, RetryClass, RetrySettings, Sleeper, TokioSleeper};
use crate::types::{
    check_term, ConfiguredRules, CustomInstruction, CustomInstructionRef, DictionaryEntriesList,
    DocumentHandle, DocumentStatus, ExampleDocumentImport, ExampleDocumentImportRef,
    ExampleDocumentInfo, ExampleDocumentJob, ExampleDocumentJobRef, ExampleDocumentList,
    ExampleDocumentRef, Formality, GlossaryEntries, GlossaryLanguagePair, Language,
    LanguageInclude, LanguageResource, LanguageResourceName, LanguageSupport, ModelType,
    MultilingualGlossaryDictionaryEntries, MultilingualGlossaryDictionaryInfo,
    MultilingualGlossaryInfo, MultilingualGlossaryList, MultilingualGlossaryRef,
    SentenceSplittingMode, SpokenTerms, SpokenTermsCollectionList, SpokenTermsEntries,
    SpokenTermsEntriesWire, SpokenTermsList, SpokenTermsRef, StyleProfile, StyleProfileList,
    StyleProfileRef, StyleRuleInfo, StyleRuleList, StyleRuleRef, TagHandlingMode,
    TagHandlingVersion, TextResult, TranslateResponse, TranslationCustomizations,
    TranslationMemoryExport, TranslationMemoryExportWire, TranslationMemoryImport,
    TranslationMemoryImportRef, TranslationMemoryInfo, TranslationMemoryJob,
    TranslationMemoryJobRef, TranslationMemoryList, TranslationMemoryRef,
    TranslationMemorySegments, Usage, WriteResponse, WriteResult, WritingStyle, WritingTone,
};

pub use admin::{
    CreateDeveloperKey, DeactivateDeveloperKey, DeepLAdminClient, DeepLAdminClientBuilder,
    GetCustomTagUsageAnalytics, GetLanguagePairUsageAnalytics, GetUsageAnalytics,
    RenameDeveloperKey, SetDeveloperKeyUsageLimits,
};

/// Wait between document and translation memory job status requests.
const POLL_INTERVAL: Duration = Duration::from_secs(5);

const FREE_API_URL: &str = "https://api-free.deepl.com";
const PRO_API_URL: &str = "https://api.deepl.com";

/// Default per-attempt timeout.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default number of retries after the first attempt.
const DEFAULT_MAX_RETRIES: u32 = 5;

/// Async DeepL API client. Cheap to clone (shares the underlying connection
/// pool).
#[derive(Clone)]
pub struct DeepLClient {
    http: reqwest::Client,
    /// For pre-signed storage URLs: sends only the `User-Agent`.
    storage: reqwest::Client,
    base_url: Arc<str>,
    sleeper: Arc<dyn Sleeper>,
    retry: RetrySettings,
}

impl fmt::Debug for DeepLClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeepLClient")
            .field("base_url", &&*self.base_url)
            .finish_non_exhaustive()
    }
}

impl DeepLClient {
    /// Construct a client with default options. A key ending in `:fx` (a DeepL
    /// API Free key) selects `https://api-free.deepl.com`, any other key
    /// `https://api.deepl.com`.
    ///
    /// Returns [`Error::Argument`] if the key is empty after trimming.
    pub fn new(auth_key: impl Into<String>) -> Result<Self, Error> {
        Self::builder(auth_key).build()
    }

    /// Start a [`DeepLClientBuilder`] to set client options.
    pub fn builder(auth_key: impl Into<String>) -> DeepLClientBuilder {
        DeepLClientBuilder::new(auth_key)
    }

    /// Translate one text. `target_lang` is required; chain optional setters
    /// (e.g. [`TranslateText::formality`]) and finish with
    /// [`TranslateText::send`], which returns one [`TextResult`].
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let out = client.translate_text("Hello", "DE").send().await?;
    /// println!("{}", out.text);
    /// # Ok(())
    /// # }
    /// ```
    pub fn translate_text(
        &self,
        text: impl Into<String>,
        target_lang: impl Into<String>,
    ) -> TranslateText<TextResult> {
        TranslateText::new(self.clone(), vec![text.into()], target_lang.into())
    }

    /// Translate several texts in one request. Like
    /// [`translate_text`](Self::translate_text), but [`TranslateText::send`]
    /// returns one [`TextResult`] per text, in input order.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let out = client.translate_texts(["Hello", "Goodbye"], "DE").send().await?;
    /// # let _ = out; Ok(())
    /// # }
    /// ```
    pub fn translate_texts<S: Into<String>>(
        &self,
        texts: impl IntoIterator<Item = S>,
        target_lang: impl Into<String>,
    ) -> TranslateText<Vec<TextResult>> {
        let texts = texts.into_iter().map(Into::into).collect();
        TranslateText::new(self.clone(), texts, target_lang.into())
    }

    /// The source languages for text translation, from
    /// `GET /v3/languages?resource=translate_text`. Codes are in upper case;
    /// `supports_formality` is `None`.
    pub async fn get_source_languages(&self) -> Result<Vec<Language>, Error> {
        let languages = self
            .languages_for(LanguageResourceName::TranslateText, &[])
            .await?;
        Ok(languages
            .into_iter()
            .filter(|l| l.usable_as_source)
            .map(|l| Language {
                code: l.code.to_uppercase(),
                name: l.name,
                supports_formality: None,
            })
            .collect())
    }

    /// The target languages for text translation, from
    /// `GET /v3/languages?resource=translate_text`. Codes are in upper case;
    /// `supports_formality` tells whether the language supports the
    /// `formality` option.
    pub async fn get_target_languages(&self) -> Result<Vec<Language>, Error> {
        let languages = self
            .languages_for(LanguageResourceName::TranslateText, &[])
            .await?;
        Ok(languages
            .into_iter()
            .filter(|l| l.usable_as_target)
            .map(|l| Language {
                supports_formality: Some(l.features.contains_key("formality")),
                code: l.code.to_uppercase(),
                name: l.name,
            })
            .collect())
    }

    /// The source/target language pairs supported for glossaries, from
    /// `GET /v3/languages?resource=glossary`: every language usable as a
    /// source paired with every other language usable as a target. Codes are
    /// in upper case.
    pub async fn get_glossary_languages(&self) -> Result<Vec<GlossaryLanguagePair>, Error> {
        let languages = self
            .languages_for(LanguageResourceName::Glossary, &[])
            .await?;
        let codes = |usable: fn(&LanguageSupport) -> bool| -> Vec<String> {
            languages
                .iter()
                .filter(|l| usable(l))
                .map(|l| l.code.to_uppercase())
                .collect()
        };
        let (sources, targets) = (codes(|l| l.usable_as_source), codes(|l| l.usable_as_target));
        let mut pairs = Vec::new();
        for source in &sources {
            for target in targets.iter().filter(|t| *t != source) {
                pairs.push(GlossaryLanguagePair {
                    source_lang: source.clone(),
                    target_lang: target.clone(),
                });
            }
        }
        Ok(pairs)
    }

    /// The DeepL API resources and their features, from
    /// `GET /v3/languages/resources`.
    pub async fn get_language_resources(&self) -> Result<Vec<LanguageResource>, Error> {
        self.get_json("/v3/languages/resources", &[]).await
    }

    /// Begin querying the languages a resource supports, from
    /// `GET /v3/languages`. Chain [`GetLanguagesForResource::include`] and
    /// finish with [`GetLanguagesForResource::send`]. Language codes are
    /// returned as the API sends them.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// use deepl::{LanguageInclude, LanguageResourceName};
    /// let langs = client
    ///     .get_languages_for_resource(LanguageResourceName::Write)
    ///     .include([LanguageInclude::Beta])
    ///     .send()
    ///     .await?;
    /// # let _ = langs; Ok(())
    /// # }
    /// ```
    pub fn get_languages_for_resource(
        &self,
        resource: impl Into<LanguageResourceName>,
    ) -> GetLanguagesForResource {
        GetLanguagesForResource {
            client: self.clone(),
            resource: resource.into(),
            include: Vec::new(),
        }
    }

    /// Account usage and limits for the current billing period: characters of
    /// the account and of this API key, speech minutes, usage per product and
    /// the period's start and end. Fields the account does not have are `None`.
    pub async fn get_usage(&self) -> Result<Usage, Error> {
        self.get_json("/v2/usage", &[]).await
    }

    async fn languages_for(
        &self,
        resource: LanguageResourceName,
        include: &[LanguageInclude],
    ) -> Result<Vec<LanguageSupport>, Error> {
        let mut query = vec![("resource", resource.as_str())];
        query.extend(include.iter().map(|i| ("include", i.as_str())));
        self.get_json("/v3/languages", &query).await
    }

    /// Create a multilingual glossary from one or more dictionaries. Finish
    /// with [`CreateMultilingualGlossary::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if `name`
    /// is empty, there are no dictionaries, a dictionary has no entries or an
    /// empty language code, or a term is invalid (see [`GlossaryEntries`]).
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// use deepl::MultilingualGlossaryDictionaryEntries;
    ///
    /// let glossary = client
    ///     .create_multilingual_glossary(
    ///         "My glossary",
    ///         [MultilingualGlossaryDictionaryEntries::new("en", "de", [("Hello", "Hallo")])],
    ///     )
    ///     .send()
    ///     .await?;
    /// println!("{}", glossary.glossary_id);
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_multilingual_glossary(
        &self,
        name: impl Into<String>,
        dictionaries: impl IntoIterator<Item = MultilingualGlossaryDictionaryEntries>,
    ) -> CreateMultilingualGlossary {
        CreateMultilingualGlossary {
            client: self.clone(),
            name: name.into(),
            dictionaries: dictionaries.into_iter().collect(),
            extra: Map::new(),
        }
    }

    /// Create a multilingual glossary with one dictionary whose entries are
    /// given as CSV (`source,target` per line). Finish with
    /// [`CreateMultilingualGlossaryFromCsv::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if `name`,
    /// `source_lang` or `target_lang` is empty.
    pub fn create_multilingual_glossary_from_csv(
        &self,
        name: impl Into<String>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        csv: impl Into<String>,
    ) -> CreateMultilingualGlossaryFromCsv {
        CreateMultilingualGlossaryFromCsv {
            client: self.clone(),
            name: name.into(),
            dictionary: CsvDictionary::new(source_lang, target_lang, csv),
            extra: Map::new(),
        }
    }

    /// List all multilingual glossaries, without entries.
    pub async fn list_multilingual_glossaries(
        &self,
    ) -> Result<Vec<MultilingualGlossaryInfo>, Error> {
        let wrapper: MultilingualGlossaryList = self.get_json("/v3/glossaries", &[]).await?;
        Ok(wrapper.glossaries)
    }

    /// Fetch a multilingual glossary's metadata, by ID or as a
    /// [`MultilingualGlossaryInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the glossary ID
    /// is empty.
    pub async fn get_multilingual_glossary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
    ) -> Result<MultilingualGlossaryInfo, Error> {
        let path = glossary_path(&glossary.into(), "")?;
        self.get_json(&path, &[]).await
    }

    /// Change a multilingual glossary's name and merge entries into its
    /// dictionaries (a dictionary that does not exist yet is created). Set
    /// what to change with [`UpdateMultilingualGlossary::name`] and
    /// [`UpdateMultilingualGlossary::dictionaries`]; only those are sent. Finish
    /// with [`UpdateMultilingualGlossary::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID is empty, a dictionary has an empty language code, or a term
    /// is invalid (see [`GlossaryEntries`]).
    pub fn update_multilingual_glossary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
    ) -> UpdateMultilingualGlossary {
        UpdateMultilingualGlossary {
            client: self.clone(),
            glossary: glossary.into(),
            name: None,
            dictionaries: None,
            extra: Map::new(),
        }
    }

    /// Rename a multilingual glossary. Finish with
    /// [`UpdateMultilingualGlossaryName::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID or `name` is empty.
    pub fn update_multilingual_glossary_name(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        name: impl Into<String>,
    ) -> UpdateMultilingualGlossaryName {
        UpdateMultilingualGlossaryName {
            client: self.clone(),
            glossary: glossary.into(),
            name: name.into(),
            extra: Map::new(),
        }
    }

    /// Merge entries into one dictionary of a multilingual glossary (the
    /// dictionary is created if it does not exist). Finish with
    /// [`UpdateMultilingualGlossaryDictionary::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID or a language code is empty, the dictionary has no entries,
    /// or a term is invalid (see [`GlossaryEntries`]).
    pub fn update_multilingual_glossary_dictionary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        dictionary: MultilingualGlossaryDictionaryEntries,
    ) -> UpdateMultilingualGlossaryDictionary {
        UpdateMultilingualGlossaryDictionary {
            client: self.clone(),
            glossary: glossary.into(),
            dictionary,
            extra: Map::new(),
        }
    }

    /// Merge CSV entries (`source,target` per line) into one dictionary of a
    /// multilingual glossary (the dictionary is created if it does not exist).
    /// Finish with [`UpdateMultilingualGlossaryDictionaryFromCsv::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID, a language code or the CSV content is empty.
    pub fn update_multilingual_glossary_dictionary_from_csv(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        csv: impl Into<String>,
    ) -> UpdateMultilingualGlossaryDictionaryFromCsv {
        UpdateMultilingualGlossaryDictionaryFromCsv {
            client: self.clone(),
            glossary: glossary.into(),
            dictionary: CsvDictionary::new(source_lang, target_lang, csv),
            extra: Map::new(),
        }
    }

    /// Replace the entries of one dictionary of a multilingual glossary (the
    /// dictionary is created if it does not exist). Finish with
    /// [`ReplaceMultilingualGlossaryDictionary::send`], which returns the
    /// dictionary's [`MultilingualGlossaryDictionaryInfo`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID or a language code is empty, the dictionary has no entries,
    /// or a term is invalid (see [`GlossaryEntries`]).
    pub fn replace_multilingual_glossary_dictionary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        dictionary: MultilingualGlossaryDictionaryEntries,
    ) -> ReplaceMultilingualGlossaryDictionary {
        ReplaceMultilingualGlossaryDictionary {
            client: self.clone(),
            glossary: glossary.into(),
            dictionary,
            extra: Map::new(),
        }
    }

    /// Replace the entries of one dictionary of a multilingual glossary with
    /// CSV entries (`source,target` per line). Finish with
    /// [`ReplaceMultilingualGlossaryDictionaryFromCsv::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// glossary ID, a language code or the CSV content is empty.
    pub fn replace_multilingual_glossary_dictionary_from_csv(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        csv: impl Into<String>,
    ) -> ReplaceMultilingualGlossaryDictionaryFromCsv {
        ReplaceMultilingualGlossaryDictionaryFromCsv {
            client: self.clone(),
            glossary: glossary.into(),
            dictionary: CsvDictionary::new(source_lang, target_lang, csv),
            extra: Map::new(),
        }
    }

    /// Fetch the entries of one dictionary of a multilingual glossary,
    /// addressed by its language pair.
    ///
    /// Returns [`Error::Argument`] without sending a request if the glossary ID
    /// or a language code is empty, and [`Error::NotFound`] if the glossary has
    /// no dictionary for the language pair.
    pub async fn get_multilingual_glossary_dictionary_entries(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        source_lang: impl AsRef<str>,
        target_lang: impl AsRef<str>,
    ) -> Result<MultilingualGlossaryDictionaryEntries, Error> {
        let (source_lang, target_lang) = (source_lang.as_ref(), target_lang.as_ref());
        let path = glossary_path(&glossary.into(), "/entries")?;
        check_language_pair(source_lang, target_lang)?;
        let wrapper: DictionaryEntriesList = self
            .get_json(
                &path,
                &[("source_lang", source_lang), ("target_lang", target_lang)],
            )
            .await?;
        let Some(dictionary) = wrapper.dictionaries.into_iter().next() else {
            return Err(Error::NotFound {
                message: "the glossary has no dictionary for this language pair".to_string(),
            });
        };
        Ok(MultilingualGlossaryDictionaryEntries {
            source_lang: dictionary.source_lang,
            target_lang: dictionary.target_lang,
            entries: GlossaryEntries::from_tsv(&dictionary.entries).map_err(|e| Error::Api {
                status: None,
                message: format!("glossary entries do not parse: {e}"),
                should_retry: false,
            })?,
        })
    }

    /// Delete one dictionary of a multilingual glossary, addressed by its
    /// language pair.
    ///
    /// Returns [`Error::Argument`] without sending a request if the glossary ID
    /// or a language code is empty.
    pub async fn delete_multilingual_glossary_dictionary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
        source_lang: impl AsRef<str>,
        target_lang: impl AsRef<str>,
    ) -> Result<(), Error> {
        let (source_lang, target_lang) = (source_lang.as_ref(), target_lang.as_ref());
        let path = glossary_path(&glossary.into(), "/dictionaries")?;
        check_language_pair(source_lang, target_lang)?;
        self.send_no_content(
            Method::DELETE,
            &path,
            &[("source_lang", source_lang), ("target_lang", target_lang)],
        )
        .await
    }

    /// Delete a multilingual glossary, by ID or as a
    /// [`MultilingualGlossaryInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the glossary ID
    /// is empty.
    pub async fn delete_multilingual_glossary(
        &self,
        glossary: impl Into<MultilingualGlossaryRef>,
    ) -> Result<(), Error> {
        let path = glossary_path(&glossary.into(), "")?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Rephrase `text`, optionally into another language, writing style or
    /// tone. Chain optional setters ([`RephraseText::target_lang`],
    /// [`writing_style`], [`tone`]) and finish with [`RephraseText::send`],
    /// which returns one [`WriteResult`].
    ///
    /// Without `target_lang` the text keeps its language.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// use deepl::WritingStyle;
    /// let out = client
    ///     .rephrase_text("How are you?")
    ///     .writing_style(WritingStyle::Business)
    ///     .send()
    ///     .await?;
    /// println!("{}", out.text);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// [`writing_style`]: RephraseText::writing_style
    /// [`tone`]: RephraseText::tone
    pub fn rephrase_text(&self, text: impl Into<String>) -> RephraseText<WriteResult> {
        RephraseText::new(self.clone(), vec![text.into()])
    }

    /// Rephrase several texts in one request. Like
    /// [`rephrase_text`](Self::rephrase_text), but [`RephraseText::send`]
    /// returns one [`WriteResult`] per text, in input order.
    pub fn rephrase_texts<S: Into<String>>(
        &self,
        texts: impl IntoIterator<Item = S>,
    ) -> RephraseText<Vec<WriteResult>> {
        RephraseText::new(self.clone(), texts.into_iter().map(Into::into).collect())
    }

    /// Correct the grammar, spelling and punctuation of `text`, optionally
    /// into another language. Chain optional setters
    /// ([`CorrectText::target_lang`]) and finish with [`CorrectText::send`],
    /// which returns one [`WriteResult`].
    ///
    /// Without `target_lang` the text keeps its language.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let out = client.correct_text("How are yuo?").send().await?;
    /// println!("{}", out.text);
    /// # Ok(())
    /// # }
    /// ```
    pub fn correct_text(&self, text: impl Into<String>) -> CorrectText<WriteResult> {
        CorrectText::new(self.clone(), vec![text.into()])
    }

    /// Correct several texts in one request. Like
    /// [`correct_text`](Self::correct_text), but [`CorrectText::send`]
    /// returns one [`WriteResult`] per text, in input order.
    pub fn correct_texts<S: Into<String>>(
        &self,
        texts: impl IntoIterator<Item = S>,
    ) -> CorrectText<Vec<WriteResult>> {
        CorrectText::new(self.clone(), texts.into_iter().map(Into::into).collect())
    }

    /// Fetch one page of style rule lists. Chain [`GetAllStyleRules::page`],
    /// [`GetAllStyleRules::page_size`] and [`GetAllStyleRules::detailed`],
    /// then [`GetAllStyleRules::send`]. Without them the API returns page 0
    /// with 10 lists, each without configured rules and custom instructions.
    pub fn get_all_style_rules(&self) -> GetAllStyleRules {
        GetAllStyleRules {
            client: self.clone(),
            page: None,
            page_size: None,
            detailed: None,
        }
    }

    /// Create a style rule list for `language`. Chain optional setters
    /// ([`CreateStyleRule::configured_rules`],
    /// [`CreateStyleRule::custom_instructions`]) and finish with
    /// [`CreateStyleRule::send`]. The request is retried only when it was
    /// not sent, so a retry never creates a second list.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if `name`
    /// or `language` is empty, or a custom instruction's `source_language` is
    /// an empty string.
    pub fn create_style_rule(
        &self,
        name: impl Into<String>,
        language: impl Into<String>,
    ) -> CreateStyleRule {
        CreateStyleRule {
            client: self.clone(),
            req: CreateStyleRuleRequest {
                name: name.into(),
                language: language.into(),
                configured_rules: None,
                custom_instructions: None,
            },
            extra: Map::new(),
        }
    }

    /// Fetch a style rule list with its configured rules and custom
    /// instructions, by ID or as a [`StyleRuleInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the style rule
    /// ID is empty.
    pub async fn get_style_rule(
        &self,
        style_rule: impl Into<StyleRuleRef>,
    ) -> Result<StyleRuleInfo, Error> {
        let path = style_rule_path(&style_rule.into(), "")?;
        self.get_json(&path, &[]).await
    }

    /// Rename a style rule list. Finish with [`UpdateStyleRuleName::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// style rule ID or `name` is empty.
    pub fn update_style_rule_name(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        name: impl Into<String>,
    ) -> UpdateStyleRuleName {
        UpdateStyleRuleName {
            client: self.clone(),
            style_rule: style_rule.into(),
            name: name.into(),
            extra: Map::new(),
        }
    }

    /// Replace all configured rules of a style rule list. The map is the
    /// request body; extra body parameters are merged into it as further keys.
    /// Finish with [`UpdateStyleRuleConfiguredRules::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// style rule ID is empty.
    pub fn update_style_rule_configured_rules(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        configured_rules: ConfiguredRules,
    ) -> UpdateStyleRuleConfiguredRules {
        UpdateStyleRuleConfiguredRules {
            client: self.clone(),
            style_rule: style_rule.into(),
            configured_rules,
            extra: Map::new(),
        }
    }

    /// Delete a style rule list, by ID or as a [`StyleRuleInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the style rule
    /// ID is empty.
    pub async fn delete_style_rule(
        &self,
        style_rule: impl Into<StyleRuleRef>,
    ) -> Result<(), Error> {
        let path = style_rule_path(&style_rule.into(), "")?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Add a custom instruction to a style rule list. Chain
    /// [`CreateStyleRuleCustomInstruction::source_language`] and finish with
    /// [`CreateStyleRuleCustomInstruction::send`], which returns the new
    /// [`CustomInstruction`]. The request is retried only when it was not
    /// sent, so a retry never adds a second instruction.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// style rule ID, `label` or `prompt` is empty, or `source_language` is
    /// an empty string.
    pub fn create_style_rule_custom_instruction(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        label: impl Into<String>,
        prompt: impl Into<String>,
    ) -> CreateStyleRuleCustomInstruction {
        CreateStyleRuleCustomInstruction {
            client: self.clone(),
            style_rule: style_rule.into(),
            body: CustomInstructionInput::new(label, prompt),
            extra: Map::new(),
        }
    }

    /// Fetch one custom instruction of a style rule list. Both take an ID or
    /// the object ([`StyleRuleInfo`], [`CustomInstruction`]).
    ///
    /// Returns [`Error::Argument`] without sending a request if the style rule
    /// ID or the instruction ID is empty.
    pub async fn get_style_rule_custom_instruction(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        instruction: impl Into<CustomInstructionRef>,
    ) -> Result<CustomInstruction, Error> {
        let path = custom_instruction_path(&style_rule.into(), &instruction.into())?;
        self.get_json(&path, &[]).await
    }

    /// Update the label and prompt of a custom instruction, and its source
    /// language if [`UpdateStyleRuleCustomInstruction::source_language`] is
    /// set. Finish with [`UpdateStyleRuleCustomInstruction::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// style rule ID, the instruction ID, `label` or `prompt` is empty, or
    /// `source_language` is an empty string.
    pub fn update_style_rule_custom_instruction(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        instruction: impl Into<CustomInstructionRef>,
        label: impl Into<String>,
        prompt: impl Into<String>,
    ) -> UpdateStyleRuleCustomInstruction {
        UpdateStyleRuleCustomInstruction {
            client: self.clone(),
            style_rule: style_rule.into(),
            instruction: instruction.into(),
            body: CustomInstructionInput::new(label, prompt),
            extra: Map::new(),
        }
    }

    /// Delete a custom instruction from a style rule list.
    ///
    /// Returns [`Error::Argument`] without sending a request if the style rule
    /// ID or the instruction ID is empty.
    pub async fn delete_style_rule_custom_instruction(
        &self,
        style_rule: impl Into<StyleRuleRef>,
        instruction: impl Into<CustomInstructionRef>,
    ) -> Result<(), Error> {
        let path = custom_instruction_path(&style_rule.into(), &instruction.into())?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Fetch one page of style profiles, newest first. Chain
    /// [`ListStyleProfiles::page`] and [`ListStyleProfiles::page_size`], then
    /// [`ListStyleProfiles::send`]. Without them the API returns page 0 with
    /// 10 profiles.
    pub fn list_style_profiles(&self) -> ListStyleProfiles {
        ListStyleProfiles {
            client: self.clone(),
            page: None,
            page_size: None,
        }
    }

    /// Create a style profile named `name`. Chain optional setters
    /// ([`CreateStyleProfile::description`], [`CreateStyleProfile::glossary_ids`],
    /// …) and finish with [`CreateStyleProfile::send`]. The request is retried
    /// only when it was not sent, so a retry never creates a second profile.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let profile = client
    ///     .create_style_profile("Legal, German")
    ///     .industry("Legal")
    ///     .style_rule_ids(["bd0a38f3-1831-440b-a8dd-2c702e2325ab"])
    ///     .send()
    ///     .await?;
    /// let text = client
    ///     .translate_text("Hello", "DE")
    ///     .style_profile(&profile)
    ///     .send()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_style_profile(&self, name: impl Into<String>) -> CreateStyleProfile {
        CreateStyleProfile {
            client: self.clone(),
            body: StyleProfileBody {
                name: Some(name.into()),
                ..StyleProfileBody::default()
            },
            extra: Map::new(),
        }
    }

    /// Fetch a style profile, by ID or as a [`StyleProfile`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the style
    /// profile ID is empty.
    pub async fn get_style_profile(
        &self,
        style_profile: impl Into<StyleProfileRef>,
    ) -> Result<StyleProfile, Error> {
        let path = style_profile_path(&style_profile.into())?;
        self.get_json(&path, &[]).await
    }

    /// Update a style profile. Only the fields set on the builder are sent
    /// (`{}` if none); an ID list replaces the linked list of that kind in
    /// full. Finish with [`UpdateStyleProfile::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// style profile ID is empty.
    pub fn update_style_profile(
        &self,
        style_profile: impl Into<StyleProfileRef>,
    ) -> UpdateStyleProfile {
        UpdateStyleProfile {
            client: self.clone(),
            style_profile: style_profile.into(),
            body: StyleProfileBody::default(),
            extra: Map::new(),
        }
    }

    /// Delete a style profile, by ID or as a [`StyleProfile`]. The linked
    /// glossaries, style rule lists and translation memories are kept.
    ///
    /// Returns [`Error::Argument`] without sending a request if the style
    /// profile ID is empty.
    pub async fn delete_style_profile(
        &self,
        style_profile: impl Into<StyleProfileRef>,
    ) -> Result<(), Error> {
        let path = style_profile_path(&style_profile.into())?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Create a spoken terms collection named `name` with one term list per
    /// language. Spoken terms improve how speech recognition transcribes the
    /// given terms. Finish with [`CreateSpokenTerms::send`]. The request is
    /// retried only when it was not sent, so a retry never creates a second
    /// collection.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if a term
    /// list has an empty language code or a term is invalid (see
    /// [`SpokenTermsEntries`]).
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// use deepl::SpokenTermsEntries;
    ///
    /// let spoken_terms = client
    ///     .create_spoken_terms(
    ///         "Product names",
    ///         [SpokenTermsEntries::new("en", ["DeepL", "webhook"])],
    ///     )
    ///     .send()
    ///     .await?;
    /// println!("{}", spoken_terms.spoken_terms_id);
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_spoken_terms(
        &self,
        name: impl Into<String>,
        term_lists: impl IntoIterator<Item = SpokenTermsEntries>,
    ) -> CreateSpokenTerms {
        CreateSpokenTerms {
            client: self.clone(),
            name: name.into(),
            term_lists: term_lists.into_iter().collect(),
            extra: Map::new(),
        }
    }

    /// List all spoken terms collections, without their terms.
    pub async fn list_spoken_terms(&self) -> Result<Vec<SpokenTerms>, Error> {
        let wrapper: SpokenTermsCollectionList = self.get_json("/v3/spoken-terms", &[]).await?;
        Ok(wrapper.spoken_terms)
    }

    /// Fetch a spoken terms collection's metadata, by ID or as a
    /// [`SpokenTerms`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the spoken
    /// terms ID is empty.
    pub async fn get_spoken_terms(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
    ) -> Result<SpokenTerms, Error> {
        let path = spoken_terms_path(&spoken_terms.into(), "")?;
        self.get_json(&path, &[]).await
    }

    /// Change a spoken terms collection's name and merge terms into its term
    /// lists (a list for a language the collection does not have yet is
    /// created). Set what to change with [`UpdateSpokenTerms::name`] and
    /// [`UpdateSpokenTerms::term_lists`]; only those are sent (`{}` if none).
    /// Finish with [`UpdateSpokenTerms::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// spoken terms ID is empty, a term list has an empty language code, or a
    /// term is invalid (see [`SpokenTermsEntries`]).
    pub fn update_spoken_terms(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
    ) -> UpdateSpokenTerms {
        UpdateSpokenTerms {
            client: self.clone(),
            spoken_terms: spoken_terms.into(),
            name: None,
            term_lists: None,
            extra: Map::new(),
        }
    }

    /// Delete a spoken terms collection, by ID or as a [`SpokenTerms`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the spoken
    /// terms ID is empty.
    pub async fn delete_spoken_terms(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
    ) -> Result<(), Error> {
        let path = spoken_terms_path(&spoken_terms.into(), "")?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Fetch the terms of one language of a spoken terms collection.
    ///
    /// Returns [`Error::Argument`] without sending a request if the spoken
    /// terms ID or `lang` is empty.
    pub async fn get_spoken_terms_entries(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
        lang: impl AsRef<str>,
    ) -> Result<SpokenTermsEntries, Error> {
        let path = spoken_terms_path(&spoken_terms.into(), "/entries")?;
        let lang = check_lang(lang.as_ref())?;
        let wire: SpokenTermsEntriesWire = self.get_json(&path, &[("lang", lang)]).await?;
        Ok(wire.into())
    }

    /// Replace the term list of one language of a spoken terms collection, or
    /// add it if the collection has none for that language. Finish with
    /// [`ReplaceSpokenTermsList::send`], which returns the list's
    /// [`SpokenTermsList`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// spoken terms ID or the language code is empty, or a term is invalid
    /// (see [`SpokenTermsEntries`]).
    pub fn replace_spoken_terms_list(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
        entries: SpokenTermsEntries,
    ) -> ReplaceSpokenTermsList {
        ReplaceSpokenTermsList {
            client: self.clone(),
            spoken_terms: spoken_terms.into(),
            entries,
            extra: Map::new(),
        }
    }

    /// Delete the term list of one language from a spoken terms collection.
    ///
    /// Returns [`Error::Argument`] without sending a request if the spoken
    /// terms ID or `lang` is empty.
    pub async fn delete_spoken_terms_list(
        &self,
        spoken_terms: impl Into<SpokenTermsRef>,
        lang: impl AsRef<str>,
    ) -> Result<(), Error> {
        let path = spoken_terms_path(&spoken_terms.into(), "/term-lists")?;
        let lang = check_lang(lang.as_ref())?;
        self.send_no_content(Method::DELETE, &path, &[("lang", lang)])
            .await
    }

    /// List one page of the translation memories on the account. Set the page
    /// with [`ListTranslationMemories::page`] and
    /// [`ListTranslationMemories::page_size`] (the API defaults to page 0 with
    /// 10 items), then call [`ListTranslationMemories::send`].
    pub fn list_translation_memories(&self) -> ListTranslationMemories {
        ListTranslationMemories {
            client: self.clone(),
            page: None,
            page_size: None,
        }
    }

    /// Fetch a translation memory's metadata, by ID or as a
    /// [`TranslationMemoryInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the
    /// translation memory ID is empty.
    pub async fn get_translation_memory(
        &self,
        translation_memory: impl Into<TranslationMemoryRef>,
    ) -> Result<TranslationMemoryInfo, Error> {
        let path = translation_memory_path(&translation_memory.into(), "")?;
        self.get_json(&path, &[]).await
    }

    /// Delete a translation memory and all its segments, by ID or as a
    /// [`TranslationMemoryInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the
    /// translation memory ID is empty.
    pub async fn delete_translation_memory(
        &self,
        translation_memory: impl Into<TranslationMemoryRef>,
    ) -> Result<(), Error> {
        let path = translation_memory_path(&translation_memory.into(), "")?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// List one page of the segments of a translation memory. Chain the
    /// paging and filter options, then call
    /// [`ListTranslationMemorySegments::send`]. Pages are cursor-based: pass
    /// the [`next_page_cursor`](TranslationMemorySegments::next_page_cursor) of
    /// a page to [`page_cursor`](ListTranslationMemorySegments::page_cursor) to
    /// fetch the next one.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the
    /// translation memory ID is empty.
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let mut cursor = None;
    /// loop {
    ///     let mut request = client
    ///         .list_translation_memory_segments("a74d88fb-ed2a-4943-a664-a4512398b994")
    ///         .page_size(100);
    ///     if let Some(c) = cursor {
    ///         request = request.page_cursor(c);
    ///     }
    ///     let page = request.send().await?;
    ///     for segment in &page.segments {
    ///         println!("{}", segment.source_text);
    ///     }
    ///     match page.next_page_cursor {
    ///         Some(next) => cursor = Some(next),
    ///         None => break,
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn list_translation_memory_segments(
        &self,
        translation_memory: impl Into<TranslationMemoryRef>,
    ) -> ListTranslationMemorySegments {
        ListTranslationMemorySegments {
            client: self.clone(),
            translation_memory: translation_memory.into(),
            page_size: None,
            page_cursor: None,
            filter_text: None,
            filter_case_sensitive: None,
        }
    }

    /// Create a job that imports a TMX file as a new translation memory.
    /// The request declares the file by name and size; upload the file
    /// itself to the returned
    /// [`upload_url`](TranslationMemoryImport::upload_url), then poll
    /// [`get_translation_memory_job`](Self::get_translation_memory_job) until
    /// the job is done. Finish with [`CreateTranslationMemoryImport::send`].
    /// The request is retried only when it was not sent, so a retry never
    /// creates a second job.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if
    /// `file_name` is empty or `content_length` is 0.
    pub fn create_translation_memory_import(
        &self,
        file_name: impl Into<String>,
        content_length: u64,
    ) -> CreateTranslationMemoryImport {
        CreateTranslationMemoryImport {
            client: self.clone(),
            file_name: file_name.into(),
            content_length,
            content_type: None,
            display_name: None,
            extra: Map::new(),
        }
    }

    /// Create a job that exports a translation memory as a TMX file, by ID or
    /// as a [`TranslationMemoryInfo`]. Poll
    /// [`get_translation_memory_job`](Self::get_translation_memory_job) until
    /// the job is done; its result has the download URL. If a recent export of
    /// the same translation memory is still available, the API reuses it
    /// ([`reused_existing`](TranslationMemoryExport::reused_existing)). The
    /// request is retried only when it was not sent.
    ///
    /// Returns [`Error::Argument`] without sending a request if the
    /// translation memory ID is empty.
    pub async fn create_translation_memory_export(
        &self,
        translation_memory: impl Into<TranslationMemoryRef>,
    ) -> Result<TranslationMemoryExport, Error> {
        let path = translation_memory_path(&translation_memory.into(), "/export")?;
        let body = self
            .request(Method::POST, &path, &[], None, RetryClass::Create)
            .await?;
        let reused_existing = body.status == 200;
        let wire: TranslationMemoryExportWire = parse(body)?;
        Ok(TranslationMemoryExport {
            job_id: wire.job_id,
            translation_memory_id: wire.parameters.and_then(|p| p.translation_memory_id),
            reused_existing,
        })
    }

    /// Fetch the current state of a translation memory import or export job,
    /// by ID or as a [`TranslationMemoryJob`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the job ID is
    /// empty.
    pub async fn get_translation_memory_job(
        &self,
        job: impl Into<TranslationMemoryJobRef>,
    ) -> Result<TranslationMemoryJob, Error> {
        self.get_job(&job.into().0).await
    }

    /// Upload a TMX file to the upload URL of an import job, given as the
    /// [`TranslationMemoryImport`] from
    /// [`create_translation_memory_import`](Self::create_translation_memory_import)
    /// or as the URL. Chain
    /// [`content_type`](UploadTranslationMemoryFile::content_type), then call
    /// [`send`](UploadTranslationMemoryFile::send).
    ///
    /// The upload URL is a pre-signed storage URL, not the DeepL API: the
    /// request carries no `Authorization` header and none of the client's
    /// [`headers`](DeepLClientBuilder::headers), only its `User-Agent`. The
    /// API notices the upload with a delay, so the job reports
    /// [`AwaitingInput`](crate::TranslationMemoryJobStatus::AwaitingInput) for
    /// a while afterwards.
    pub fn upload_translation_memory_file(
        &self,
        translation_memory_import: impl Into<TranslationMemoryImportRef>,
        content: impl Into<Vec<u8>>,
    ) -> UploadTranslationMemoryFile {
        UploadTranslationMemoryFile {
            client: self.clone(),
            upload_url: translation_memory_import.into(),
            content: content.into(),
            content_type: None,
        }
    }

    /// Wait until a translation memory job completes, checking its status
    /// every 5 s, by ID or as a [`TranslationMemoryJob`]. Chain
    /// [`timeout`](WaitUntilTranslationMemoryJobDone::timeout), then call
    /// [`send`](WaitUntilTranslationMemoryJobDone::send).
    ///
    /// An import job whose file is never uploaded does not finish on its own;
    /// set a timeout when that can happen.
    pub fn wait_until_translation_memory_job_done(
        &self,
        job: impl Into<TranslationMemoryJobRef>,
    ) -> WaitUntilTranslationMemoryJobDone {
        WaitUntilTranslationMemoryJobDone {
            client: self.clone(),
            job: job.into(),
            timeout: None,
        }
    }

    /// Download the TMX file of a completed export job to `output`, streamed
    /// in chunks. The file must not exist yet; it is created before any
    /// request and removed if the download fails. Like the upload, the
    /// download URL is a pre-signed storage URL: no `Authorization` header and
    /// none of the client's headers are sent, only its `User-Agent`.
    ///
    /// Returns [`Error::Api`] without a status if the job has no download URL
    /// (it has not completed, or is not an export), and [`Error::Io`] without
    /// sending a request if `output` exists or cannot be created. An error
    /// answer of the download URL is always [`Error::Api`] with its status,
    /// never one of the DeepL API variants such as [`Error::NotFound`].
    pub async fn download_translation_memory_export(
        &self,
        job: &TranslationMemoryJob,
        output: impl AsRef<Path>,
    ) -> Result<(), Error> {
        let url = download_url(job)?;
        let (output, file) = NewOutput::create(output.as_ref()).await?;
        self.download_storage_into(url, &file).await?;
        drop(file);
        output.keep();
        Ok(())
    }

    /// Import the TMX file at `input` as a new translation memory: create the
    /// import job, upload the file and wait until the job completes. The file
    /// name sent is the last component of `input`. Chain options, then call
    /// [`send`](ImportTranslationMemoryFromFilepath::send).
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let job = client
    ///     .import_translation_memory_from_filepath("legal.tmx")
    ///     .display_name("Legal")
    ///     .send()
    ///     .await?;
    /// println!("{:?}", job.result().and_then(|r| r.translation_memory_id.as_deref()));
    /// # Ok(())
    /// # }
    /// ```
    pub fn import_translation_memory_from_filepath(
        &self,
        input: impl AsRef<Path>,
    ) -> ImportTranslationMemoryFromFilepath {
        ImportTranslationMemoryFromFilepath {
            client: self.clone(),
            input: input.as_ref().to_path_buf(),
            content_type: None,
            display_name: None,
            timeout: None,
            extra: Map::new(),
        }
    }

    /// Export a translation memory, by ID or as a [`TranslationMemoryInfo`],
    /// to a TMX file at `output`: create the export job, wait until it
    /// completes and download the file. Chain
    /// [`timeout`](ExportTranslationMemoryToFilepath::timeout), then call
    /// [`send`](ExportTranslationMemoryToFilepath::send).
    pub fn export_translation_memory_to_filepath(
        &self,
        translation_memory: impl Into<TranslationMemoryRef>,
        output: impl AsRef<Path>,
    ) -> ExportTranslationMemoryToFilepath {
        ExportTranslationMemoryToFilepath {
            client: self.clone(),
            translation_memory: translation_memory.into(),
            output: output.as_ref().to_path_buf(),
            timeout: None,
        }
    }

    /// List one page of the example documents on the account, newest first.
    /// Set the page with [`ListExampleDocuments::page`] and
    /// [`ListExampleDocuments::page_size`] (the API defaults to page 0 with
    /// 10 items), then call [`ListExampleDocuments::send`].
    pub fn list_example_documents(&self) -> ListExampleDocuments {
        ListExampleDocuments {
            client: self.clone(),
            page: None,
            page_size: None,
        }
    }

    /// Fetch an example document's metadata, by ID or as an
    /// [`ExampleDocumentInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the example
    /// document ID is empty.
    pub async fn get_example_document(
        &self,
        example_document: impl Into<ExampleDocumentRef>,
    ) -> Result<ExampleDocumentInfo, Error> {
        let path = example_document_path(&example_document.into())?;
        self.get_json(&path, &[]).await
    }

    /// Delete an example document, by ID or as an [`ExampleDocumentInfo`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the example
    /// document ID is empty.
    pub async fn delete_example_document(
        &self,
        example_document: impl Into<ExampleDocumentRef>,
    ) -> Result<(), Error> {
        let path = example_document_path(&example_document.into())?;
        self.send_no_content(Method::DELETE, &path, &[]).await
    }

    /// Create a job that imports a file as a new example document. The
    /// request declares the file by name and size; the extension of
    /// `file_name` decides how the file is read. Upload the file itself to the
    /// returned [`upload_url`](ExampleDocumentImport::upload_url), then poll
    /// [`get_example_document_job`](Self::get_example_document_job) until the
    /// job is done. Finish with [`CreateExampleDocumentImport::send`]. The
    /// request is retried only when it was not sent, so a retry never creates
    /// a second job.
    ///
    /// `send` returns [`Error::Argument`] without sending a request if
    /// `file_name` is empty or `content_length` is 0, and
    /// [`Error::QuotaExceeded`] if the account has reached its example
    /// document limit.
    pub fn create_example_document_import(
        &self,
        file_name: impl Into<String>,
        content_length: u64,
    ) -> CreateExampleDocumentImport {
        CreateExampleDocumentImport {
            client: self.clone(),
            file_name: file_name.into(),
            content_length,
            content_type: None,
            display_name: None,
            extra: Map::new(),
        }
    }

    /// Upload a file to the upload URL of an example document import job,
    /// given as the [`ExampleDocumentImport`] from
    /// [`create_example_document_import`](Self::create_example_document_import)
    /// or as the URL. Chain
    /// [`content_type`](UploadExampleDocumentFile::content_type), then call
    /// [`send`](UploadExampleDocumentFile::send).
    ///
    /// The upload URL is a pre-signed storage URL, not the DeepL API: the
    /// request carries no `Authorization` header and none of the client's
    /// [`headers`](DeepLClientBuilder::headers), only its `User-Agent`. The
    /// API notices the upload with a delay, so the job reports
    /// [`AwaitingInput`](crate::ExampleDocumentJobStatus::AwaitingInput) for
    /// a while afterwards.
    pub fn upload_example_document_file(
        &self,
        example_document_import: impl Into<ExampleDocumentImportRef>,
        content: impl Into<Vec<u8>>,
    ) -> UploadExampleDocumentFile {
        UploadExampleDocumentFile {
            client: self.clone(),
            upload_url: example_document_import.into(),
            content: content.into(),
            content_type: None,
        }
    }

    /// Import the file at `input` as a new example document: create the
    /// import job, upload the file and wait until the job completes. The file
    /// name sent is the last component of `input`; its extension decides how
    /// the file is read. Chain options, then call
    /// [`send`](ImportExampleDocumentFromFilepath::send).
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let job = client
    ///     .import_example_document_from_filepath("newsletter.docx")
    ///     .display_name("Member newsletter")
    ///     .send()
    ///     .await?;
    /// println!("{:?}", job.result().and_then(|r| r.example_document_id.as_deref()));
    /// # Ok(())
    /// # }
    /// ```
    pub fn import_example_document_from_filepath(
        &self,
        input: impl AsRef<Path>,
    ) -> ImportExampleDocumentFromFilepath {
        ImportExampleDocumentFromFilepath {
            client: self.clone(),
            input: input.as_ref().to_path_buf(),
            content_type: None,
            display_name: None,
            timeout: None,
            extra: Map::new(),
        }
    }

    /// Fetch the current state of an example document import job, by ID or
    /// as an [`ExampleDocumentJob`].
    ///
    /// Returns [`Error::Argument`] without sending a request if the job ID is
    /// empty.
    pub async fn get_example_document_job(
        &self,
        job: impl Into<ExampleDocumentJobRef>,
    ) -> Result<ExampleDocumentJob, Error> {
        self.get_job(&job.into().0).await
    }

    /// Wait until an example document import job completes, checking its
    /// status every 5 s, by ID or as an [`ExampleDocumentJob`]. Chain
    /// [`timeout`](WaitUntilExampleDocumentJobDone::timeout), then call
    /// [`send`](WaitUntilExampleDocumentJobDone::send).
    ///
    /// A job whose file is never uploaded does not finish until its upload
    /// URL expires; set a timeout when that can happen.
    pub fn wait_until_example_document_job_done(
        &self,
        job: impl Into<ExampleDocumentJobRef>,
    ) -> WaitUntilExampleDocumentJobDone {
        WaitUntilExampleDocumentJobDone {
            client: self.clone(),
            job: job.into(),
            timeout: None,
        }
    }

    async fn upload_storage(
        &self,
        upload_url: &str,
        content: bytes::Bytes,
        content_type: &str,
        what: &str,
    ) -> Result<(), Error> {
        if upload_url.is_empty() {
            return Err(Error::argument("upload_url must not be empty".to_string()));
        }
        let length = content.len();
        retry::send(self.sleeper.as_ref(), &self.retry, RetryClass::Full, || {
            self.storage
                .put(upload_url)
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .header(reqwest::header::CONTENT_LENGTH, length)
                .body(reqwest::Body::wrap(retry::ProgressBody::new(
                    content.clone(),
                )))
        })
        .await
        .map_err(|e| e.into_storage_error(&format!("uploading the {what} failed")))?;
        Ok(())
    }

    async fn download_storage_into(&self, url: &str, file: &tokio::fs::File) -> Result<(), Error> {
        retry::receive(
            self.sleeper.as_ref(),
            &self.retry,
            RetryClass::Full,
            || self.storage.get(url),
            |resp| write_body(resp, file),
        )
        .await
        .map_err(|e| e.into_storage_error("downloading the translation memory export failed"))
    }

    /// Fetch a translation memory or example document job by ID.
    async fn get_job<J: PolledJob>(&self, job_id: &str) -> Result<J, Error> {
        if job_id.is_empty() {
            return Err(Error::argument("job must not be empty".to_string()));
        }
        let path = format!("{}/{}", J::PATH, segment(job_id));
        self.get_json(&path, &[]).await
    }

    /// Poll a job until it completes; `last` holds the last status fetched,
    /// for the file helpers' error.
    async fn wait_until_job_completed<J: PolledJob>(
        &self,
        job_id: &str,
        timeout: Option<Duration>,
        last: &mut Option<J>,
    ) -> Result<J, Error> {
        // A timeout too large to add to the clock is no limit.
        let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
        let mut current: J = self.get_job(job_id).await?;
        loop {
            *last = Some(current.clone());
            if current.done() {
                return Ok(current);
            }
            if !current.ok() {
                return Err(Error::Api {
                    status: None,
                    message: current.failure_message(),
                    should_retry: false,
                });
            }
            let mut wait = POLL_INTERVAL;
            if let (Some(deadline), Some(timeout)) = (deadline, timeout) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Error::Api {
                        status: None,
                        message: format!("{} not done within the timeout of {timeout:?}", J::KIND),
                        should_retry: false,
                    });
                }
                wait = wait.min(left);
            }
            self.sleeper.sleep(wait).await;
            current = self.get_job(current.id()).await?;
        }
    }

    /// Check the arguments, then create a translation memory or example
    /// document import job at `path`.
    async fn create_import<T: DeserializeOwned>(
        &self,
        path: &str,
        file_name: &str,
        content_length: u64,
        content_type: Option<&str>,
        display_name: Option<&str>,
        extra: &Map<String, Value>,
    ) -> Result<T, Error> {
        if file_name.is_empty() {
            return Err(Error::argument("file_name must not be empty".to_string()));
        }
        if content_length == 0 {
            return Err(Error::argument(
                "content_length must be greater than 0".to_string(),
            ));
        }
        let body = ImportBody {
            source_file: ImportSourceFile {
                file_name,
                content_type,
                content_length,
            },
            parameters: display_name.map(|display_name| ImportParameters { display_name }),
        };
        self.send_with_extra(Method::POST, path, &body, extra, RetryClass::Create)
            .await
    }

    /// Translate the document at `input` into `target_lang` and write the
    /// result to `output`: upload, wait until done, download. Chain options,
    /// then call [`send`](TranslateDocument::send).
    ///
    /// ```no_run
    /// # async fn run(client: deepl::DeepLClient) -> Result<(), deepl::Error> {
    /// let status = client
    ///     .translate_document("report.docx", "report.de.docx", "DE")
    ///     .source_lang("EN")
    ///     .send()
    ///     .await?;
    /// println!("billed: {:?}", status.billed_characters);
    /// # Ok(())
    /// # }
    /// ```
    pub fn translate_document(
        &self,
        input: impl AsRef<Path>,
        output: impl AsRef<Path>,
        target_lang: impl Into<String>,
    ) -> TranslateDocument {
        TranslateDocument {
            client: self.clone(),
            input: input.as_ref().to_path_buf(),
            output: output.as_ref().to_path_buf(),
            options: DocumentOptions::new(target_lang.into()),
            timeout: None,
        }
    }

    /// Upload the document at `input` for translation into `target_lang`.
    /// [`send`](TranslateDocumentUpload::send) returns the [`DocumentHandle`]
    /// to check, wait for and download the translation.
    pub fn translate_document_upload(
        &self,
        input: impl AsRef<Path>,
        target_lang: impl Into<String>,
    ) -> TranslateDocumentUpload {
        TranslateDocumentUpload {
            client: self.clone(),
            input: input.as_ref().to_path_buf(),
            options: DocumentOptions::new(target_lang.into()),
        }
    }

    /// Fetch the current status of a document translation.
    ///
    /// Returns [`Error::Argument`] without sending a request if the handle's
    /// `document_id` is empty.
    pub async fn translate_document_get_status(
        &self,
        handle: &DocumentHandle,
    ) -> Result<DocumentStatus, Error> {
        check_document_id(handle)?;
        let path = format!("/v2/document/{}", segment(&handle.document_id));
        let body = DocumentKeyBody {
            document_key: &handle.document_key,
        };
        self.send_json(Method::POST, &path, &body, RetryClass::Full)
            .await
    }

    /// Wait until a document translation is done, checking its status every
    /// 5 s. Chain [`timeout`](TranslateDocumentWaitUntilDone::timeout), then
    /// call [`send`](TranslateDocumentWaitUntilDone::send).
    pub fn translate_document_wait_until_done(
        &self,
        handle: &DocumentHandle,
    ) -> TranslateDocumentWaitUntilDone {
        TranslateDocumentWaitUntilDone {
            client: self.clone(),
            handle: handle.clone(),
            timeout: None,
        }
    }

    /// Download a finished translation to `output`, streamed in chunks. The
    /// file must not exist yet; it is created before any request and removed
    /// if the download fails.
    ///
    /// Returns [`Error::DocumentNotReady`] if the translation is not done (HTTP
    /// 503, after retries), [`Error::Argument`] without sending a request if
    /// the handle's `document_id` is empty, and [`Error::Io`] without sending
    /// a request if `output` exists or cannot be created. A download cut off mid-body is
    /// retried from the start.
    pub async fn translate_document_download(
        &self,
        handle: &DocumentHandle,
        output: impl AsRef<Path>,
    ) -> Result<(), Error> {
        check_document_id(handle)?;
        let (output, file) = NewOutput::create(output.as_ref()).await?;
        self.download_into(handle, &file).await?;
        drop(file);
        output.keep();
        Ok(())
    }

    async fn download_into(
        &self,
        handle: &DocumentHandle,
        file: &tokio::fs::File,
    ) -> Result<(), Error> {
        let url = self.url(&format!(
            "/v2/document/{}/result",
            segment(&handle.document_id)
        ));
        let body = DocumentKeyBody {
            document_key: &handle.document_key,
        };
        let result = retry::receive(
            self.sleeper.as_ref(),
            &self.retry,
            RetryClass::Full,
            || self.http.post(url.as_str()).json(&body),
            |resp| write_body(resp, file),
        )
        .await;
        match result {
            Err(Error::Api {
                status: Some(503),
                message,
                ..
            }) => Err(Error::DocumentNotReady { message }),
            other => other,
        }
    }

    async fn upload_document(
        &self,
        input: &Path,
        options: &DocumentOptions,
    ) -> Result<DocumentHandle, Error> {
        options.check()?;
        let content = read_input(input).await?;
        let filename = match &options.filename {
            Some(name) => name.clone(),
            None => input
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let fields = options.form_fields();
        let content = bytes::Bytes::from(content);
        let length = content.len() as u64;
        let url = self.url("/v2/document");
        let body = retry::send(
            self.sleeper.as_ref(),
            &self.retry,
            RetryClass::Create,
            || {
                let mut form = reqwest::multipart::Form::new();
                for (name, value) in &fields {
                    form = form.text(name.clone(), value.clone());
                }
                let file = reqwest::multipart::Part::stream_with_length(
                    reqwest::Body::wrap(retry::ProgressBody::new(content.clone())),
                    length,
                )
                .file_name(filename.clone());
                self.http
                    .post(url.as_str())
                    .multipart(form.part("file", file))
            },
        )
        .await?;
        parse(body)
    }

    async fn wait_until_document_done(
        &self,
        handle: &DocumentHandle,
        timeout: Option<Duration>,
    ) -> Result<DocumentStatus, Error> {
        // A timeout too large to add to the clock is no limit.
        let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
        let mut status = self.translate_document_get_status(handle).await?;
        loop {
            if status.done() {
                return Ok(status);
            }
            if !status.ok() {
                return Err(Error::Api {
                    status: None,
                    message: status
                        .error_message
                        .unwrap_or_else(|| "unknown error".to_string()),
                    should_retry: false,
                });
            }
            let mut wait = POLL_INTERVAL;
            if let (Some(deadline), Some(timeout)) = (deadline, timeout) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Error::Api {
                        status: None,
                        message: format!(
                            "document translation not done within the timeout of {timeout:?}"
                        ),
                        should_retry: false,
                    });
                }
                wait = wait.min(left);
            }
            self.sleeper.sleep(wait).await;
            status = self.translate_document_get_status(handle).await?;
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// Send a request through the retry loop and return the response body.
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
        class: RetryClass,
    ) -> Result<Body, Error> {
        let mut url = self.url(path);
        for (i, (key, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&format!("{}={}", segment(key), segment(value)));
        }
        retry::send(self.sleeper.as_ref(), &self.retry, class, || {
            let mut req = self.http.request(method.clone(), url.as_str());
            if let Some(body) = body {
                req = req.json(body);
            }
            req
        })
        .await
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, Error> {
        parse(
            self.request(Method::GET, path, query, None, RetryClass::Full)
                .await?,
        )
    }

    async fn send_json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
        class: RetryClass,
    ) -> Result<T, Error> {
        self.send_with_extra(method, path, body, &Map::new(), class)
            .await
    }

    /// Send a JSON body with `extra` fields merged in last, replacing any field
    /// of the same name.
    async fn send_with_extra<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
        extra: &Map<String, Value>,
        class: RetryClass,
    ) -> Result<T, Error> {
        let mut value = serde_json::to_value(body).map_err(|e| Error::argument(e.to_string()))?;
        if let Value::Object(fields) = &mut value {
            fields.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        parse(self.request(method, path, &[], Some(&value), class).await?)
    }

    async fn send_no_content(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<(), Error> {
        self.request(method, path, query, None, RetryClass::Full)
            .await?;
        Ok(())
    }
}

fn check_document_id(handle: &DocumentHandle) -> Result<(), Error> {
    if handle.document_id.is_empty() {
        return Err(Error::argument("document_id must not be empty".to_string()));
    }
    Ok(())
}

/// Percent-encode an id for use as one URL path segment or query value
/// (RFC 3986): every byte except the unreserved characters, so a space is `%20`.
fn segment(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse<T: DeserializeOwned>(body: Body) -> Result<T, Error> {
    serde_json::from_slice(&body.bytes).map_err(Error::parse)
}

/// The `extra_body_parameters` setter of a builder with an `extra` field.
macro_rules! extra_body_parameters_setter {
    () => {
        /// Extra body fields, added last; a field the SDK also sets is
        /// replaced. Values are sent as given, `null` included.
        pub fn extra_body_parameters<K: Into<String>>(
            mut self,
            params: impl IntoIterator<Item = (K, Value)>,
        ) -> Self {
            extend_extra(&mut self.extra, params);
            self
        }
    };
}

/// Extra body fields, sent as given and merged after the SDK's own.
fn extend_extra<K: Into<String>>(
    extra: &mut Map<String, Value>,
    params: impl IntoIterator<Item = (K, Value)>,
) {
    extra.extend(params.into_iter().map(|(k, v)| (k.into(), v)));
}

/// Removes a document output file the SDK created when dropped (on an error,
/// or when the caller drops the future), unless [`keep`](Self::keep) ran.
struct NewOutput {
    path: Option<PathBuf>,
}

impl NewOutput {
    /// Create the file, which must not exist yet. Bind the result as
    /// `let (guard, file)`: locals drop in reverse order, so the file is
    /// closed before the guard removes it.
    async fn create(path: &Path) -> Result<(Self, tokio::fs::File), Error> {
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .await
            .map_err(Error::io)?;
        let guard = NewOutput {
            path: Some(path.to_path_buf()),
        };
        Ok((guard, file))
    }

    fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for NewOutput {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Read a document input file; a missing file is an argument error.
async fn read_input(input: &Path) -> Result<Vec<u8>, Error> {
    tokio::fs::read(input).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => missing_input(input),
        _ => Error::io(e),
    })
}

fn missing_input(input: &Path) -> Error {
    Error::argument(format!("input file does not exist: {}", input.display()))
}

/// Write a response body to `file` from its start, replacing what an earlier,
/// cut-off attempt wrote.
async fn write_body(
    mut resp: reqwest::Response,
    file: &tokio::fs::File,
) -> Result<(), retry::ReadError> {
    let mut out = file.try_clone().await?;
    out.set_len(0).await?;
    out.seek(std::io::SeekFrom::Start(0)).await?;
    let streamed = async {
        while let Some(chunk) = resp.chunk().await? {
            out.write_all(&chunk).await?;
            retry::mark_progress();
        }
        Ok::<(), retry::ReadError>(())
    }
    .await;
    // Flush even after a failure, so no write is still running when the next
    // attempt truncates the file.
    let flushed = out.flush().await;
    streamed?;
    Ok(flushed?)
}

/// A pending text-translation request from
/// [`DeepLClient::translate_text`] or [`DeepLClient::translate_texts`]. Add
/// options with the chainable setters, then call
/// [`send`](TranslateText::send). `R` is what `send` returns: one
/// [`TextResult`] or a `Vec` of them.
#[must_use = "a translation is only performed when you call .send().await"]
pub struct TranslateText<R> {
    client: DeepLClient,
    req: TranslateRequest,
    extra: Map<String, Value>,
    output: PhantomData<R>,
}

impl<R> TranslateText<R> {
    fn new(client: DeepLClient, text: Vec<String>, target_lang: String) -> Self {
        TranslateText {
            client,
            req: TranslateRequest {
                text,
                target_lang,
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
                style_profile_id: None,
                tag_handling: None,
                tag_handling_version: None,
                splitting_tags: Vec::new(),
                non_splitting_tags: Vec::new(),
                ignore_tags: Vec::new(),
                translation_memory_id: None,
                translation_memory_threshold: None,
                show_translation_memory_matches: None,
                custom_instructions: Vec::new(),
                show_billed_characters: true,
                customizations: None,
                glossary_ids_set: false,
                custom_instructions_set: false,
            },
            extra: Map::new(),
            output: PhantomData,
        }
    }

    /// Set the source language (otherwise DeepL auto-detects).
    pub fn source_lang(mut self, lang: impl Into<String>) -> Self {
        self.req.source_lang = Some(lang.into());
        self
    }

    /// Set the target-language formality.
    pub fn formality(mut self, formality: impl Into<Formality>) -> Self {
        self.req.formality = Some(formality.into());
        self
    }

    /// Provide context that influences the translation but is not itself
    /// translated or billed.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.req.context = Some(context.into());
        self
    }

    /// Select the translation model.
    pub fn model_type(mut self, model_type: impl Into<ModelType>) -> Self {
        self.req.model_type = Some(model_type.into());
        self
    }

    /// Control how the input is split into sentences.
    pub fn split_sentences(mut self, split: impl Into<SentenceSplittingMode>) -> Self {
        self.req.split_sentences = Some(split.into());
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

    /// Use a glossary, by ID or as a [`MultilingualGlossaryInfo`]. Requires
    /// [`source_lang`](Self::source_lang). Cannot be combined with
    /// [`glossary_ids`](Self::glossary_ids).
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn glossary(mut self, glossary: impl Into<MultilingualGlossaryRef>) -> Self {
        self.req.glossary_id = Some(glossary.into().0);
        self
    }

    /// Use up to five glossaries, by ID or as [`MultilingualGlossaryInfo`] values. Requires
    /// [`source_lang`](Self::source_lang). Cannot be combined with
    /// [`glossary`](Self::glossary).
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn glossary_ids<G: Into<MultilingualGlossaryRef>>(
        mut self,
        glossaries: impl IntoIterator<Item = G>,
    ) -> Self {
        self.req.glossary_ids = glossaries.into_iter().map(|g| g.into().0).collect();
        self.req.glossary_ids_set = true;
        self
    }

    /// Apply a style rule list, by ID or as a [`StyleRuleInfo`].
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn style_rule(mut self, style_rule: impl Into<StyleRuleRef>) -> Self {
        self.req.style_id = Some(style_rule.into().0);
        self
    }

    /// Apply a style profile, by ID. Cannot be combined with
    /// [`customizations`](Self::customizations).
    pub fn style_profile(mut self, style_profile: impl Into<StyleProfileRef>) -> Self {
        self.req.style_profile_id = Some(style_profile.into().0);
        self
    }

    /// Enable tag handling for XML or HTML input.
    pub fn tag_handling(mut self, tag_handling: impl Into<TagHandlingMode>) -> Self {
        self.req.tag_handling = Some(tag_handling.into());
        self
    }

    /// Select the tag-handling algorithm version.
    pub fn tag_handling_version(mut self, version: impl Into<TagHandlingVersion>) -> Self {
        self.req.tag_handling_version = Some(version.into());
        self
    }

    /// Use a translation memory, by ID or as a [`TranslationMemoryInfo`].
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn translation_memory(
        mut self,
        translation_memory: impl Into<TranslationMemoryRef>,
    ) -> Self {
        self.req.translation_memory_id = Some(translation_memory.into().0);
        self
    }

    /// Minimum match percentage (0–100) for a translation-memory segment to
    /// apply. Requires [`translation_memory`](Self::translation_memory).
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn translation_memory_threshold(mut self, threshold: u8) -> Self {
        self.req.translation_memory_threshold = Some(threshold);
        self
    }

    /// Ask the API to report, per text, the translation memory segments that
    /// were integrated into the translation, in
    /// [`TextResultCustomizations::translation_memory_matches`](crate::TextResultCustomizations::translation_memory_matches).
    /// The request needs a translation memory (through
    /// [`customizations`](Self::customizations), the deprecated
    /// [`translation_memory`](Self::translation_memory) or a
    /// [`style_profile`](Self::style_profile) that links one); without one
    /// the API rejects it and `send()` returns its error. Slows the response,
    /// so only set it when you use the result.
    pub fn show_translation_memory_matches(mut self, show: bool) -> Self {
        self.req.show_translation_memory_matches = Some(show);
        self
    }

    /// Up to ten natural-language instructions that customize the translation
    /// (next-gen models only).
    #[deprecated(
        since = "2.1.0",
        note = "use `customizations` instead; removed in the next major version"
    )]
    pub fn custom_instructions<I, S>(mut self, instructions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.req.custom_instructions = instructions.into_iter().map(Into::into).collect();
        self.req.custom_instructions_set = true;
        self
    }

    /// Customize the translation with glossaries, a style rule list, custom
    /// instructions, translation memories and example documents. Cannot be
    /// combined with the deprecated flat options (`glossary`, `glossary_ids`,
    /// `style_rule`, `translation_memory`, `translation_memory_threshold`,
    /// `custom_instructions`) or with [`style_profile`](Self::style_profile).
    pub fn customizations(mut self, customizations: TranslationCustomizations) -> Self {
        self.req.customizations = Some(customizations);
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

    /// Extra body fields, added last; a field the SDK also sets is replaced.
    /// Values are sent as given, `null` included.
    pub fn extra_body_parameters<K: Into<String>>(
        mut self,
        params: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        extend_extra(&mut self.extra, params);
        self
    }

    async fn send_request(self) -> Result<Vec<TextResult>, Error> {
        self.req.check()?;
        let body: TranslateResponse = self
            .client
            .send_with_extra(
                Method::POST,
                "/v2/translate",
                &self.req,
                &self.extra,
                RetryClass::Full,
            )
            .await?;
        Ok(body.translations)
    }
}

impl TranslateText<TextResult> {
    /// Perform the translation.
    ///
    /// Returns [`Error::Argument`], without sending a request, if the text,
    /// `target_lang` or `source_lang` is empty, if both `glossary` and
    /// `glossary_ids` are set or `glossary_ids` has more than five entries,
    /// if `translation_memory_threshold` is set without `translation_memory`
    /// or is above 100, or if `customizations` is set together with
    /// `glossary`, `glossary_ids`, `style_rule`, `style_profile`,
    /// `translation_memory`, `translation_memory_threshold` or
    /// `custom_instructions`.
    pub async fn send(self) -> Result<TextResult, Error> {
        self.send_request()
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::Api {
                status: None,
                message: "the response contains no translation".to_string(),
                should_retry: false,
            })
    }
}

impl TranslateText<Vec<TextResult>> {
    /// Perform the translation; one [`TextResult`] per text, in input order.
    ///
    /// Returns [`Error::Argument`], without sending a request, if a text,
    /// `target_lang` or `source_lang` is empty, if both `glossary` and
    /// `glossary_ids` are set or `glossary_ids` has more than five entries,
    /// if `translation_memory_threshold` is set without `translation_memory`
    /// or is above 100, or if `customizations` is set together with
    /// `glossary`, `glossary_ids`, `style_rule`, `style_profile`,
    /// `translation_memory`, `translation_memory_threshold` or
    /// `custom_instructions`.
    pub async fn send(self) -> Result<Vec<TextResult>, Error> {
        self.send_request().await
    }
}

/// A pending rephrase request, from [`DeepLClient::rephrase_text`] or
/// [`DeepLClient::rephrase_texts`]. Add options with the chainable setters,
/// then call [`send`](RephraseText::send).
#[must_use = "a rephrase is only performed when you call .send().await"]
pub struct RephraseText<R> {
    client: DeepLClient,
    req: WriteRequest,
    extra: Map<String, Value>,
    output: PhantomData<R>,
}

impl<R> RephraseText<R> {
    fn new(client: DeepLClient, text: Vec<String>) -> Self {
        RephraseText {
            client,
            req: WriteRequest::new(text),
            extra: Map::new(),
            output: PhantomData,
        }
    }

    /// Set the language to rephrase into (otherwise the text keeps its
    /// language).
    pub fn target_lang(mut self, lang: impl Into<String>) -> Self {
        self.req.target_lang = Some(lang.into());
        self
    }

    /// Set the writing style. The API rejects a request that sets both a
    /// writing style and a [`tone`](Self::tone).
    pub fn writing_style(mut self, style: impl Into<WritingStyle>) -> Self {
        self.req.writing_style = Some(style.into());
        self
    }

    /// Set the tone. The API rejects a request that sets both a tone and a
    /// [`writing_style`](Self::writing_style).
    pub fn tone(mut self, tone: impl Into<WritingTone>) -> Self {
        self.req.tone = Some(tone.into());
        self
    }

    /// Extra body fields, added last; a field the SDK also sets is replaced.
    /// Values are sent as given, `null` included.
    pub fn extra_body_parameters<K: Into<String>>(
        mut self,
        params: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        extend_extra(&mut self.extra, params);
        self
    }
}

impl RephraseText<WriteResult> {
    /// Perform the rephrase.
    ///
    /// Returns [`Error::Argument`], without sending a request, if the text or
    /// `target_lang` is empty.
    pub async fn send(self) -> Result<WriteResult, Error> {
        let mut results = self
            .client
            .send_write("/v2/write/rephrase", self.req, &self.extra)
            .await?;
        Ok(results.remove(0))
    }
}

impl RephraseText<Vec<WriteResult>> {
    /// Perform the rephrase; one [`WriteResult`] per text, in input order.
    ///
    /// Returns [`Error::Argument`], without sending a request, if a text or
    /// `target_lang` is empty.
    pub async fn send(self) -> Result<Vec<WriteResult>, Error> {
        self.client
            .send_write("/v2/write/rephrase", self.req, &self.extra)
            .await
    }
}

/// A pending correction request, from [`DeepLClient::correct_text`] or
/// [`DeepLClient::correct_texts`]. Add options with the chainable setters,
/// then call [`send`](CorrectText::send).
#[must_use = "a correction is only performed when you call .send().await"]
pub struct CorrectText<R> {
    client: DeepLClient,
    req: WriteRequest,
    extra: Map<String, Value>,
    output: PhantomData<R>,
}

impl<R> CorrectText<R> {
    fn new(client: DeepLClient, text: Vec<String>) -> Self {
        CorrectText {
            client,
            req: WriteRequest::new(text),
            extra: Map::new(),
            output: PhantomData,
        }
    }

    /// Set the language to correct into (otherwise the text keeps its
    /// language).
    pub fn target_lang(mut self, lang: impl Into<String>) -> Self {
        self.req.target_lang = Some(lang.into());
        self
    }

    /// Extra body fields, added last; a field the SDK also sets is replaced.
    /// Values are sent as given, `null` included.
    pub fn extra_body_parameters<K: Into<String>>(
        mut self,
        params: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        extend_extra(&mut self.extra, params);
        self
    }
}

impl CorrectText<WriteResult> {
    /// Perform the correction.
    ///
    /// Returns [`Error::Argument`], without sending a request, if the text or
    /// `target_lang` is empty.
    pub async fn send(self) -> Result<WriteResult, Error> {
        let mut results = self
            .client
            .send_write("/v2/write/correct", self.req, &self.extra)
            .await?;
        Ok(results.remove(0))
    }
}

impl CorrectText<Vec<WriteResult>> {
    /// Perform the correction; one [`WriteResult`] per text, in input order.
    ///
    /// Returns [`Error::Argument`], without sending a request, if a text or
    /// `target_lang` is empty.
    pub async fn send(self) -> Result<Vec<WriteResult>, Error> {
        self.client
            .send_write("/v2/write/correct", self.req, &self.extra)
            .await
    }
}

impl DeepLClient {
    /// Send a rephrase or correct request and check that the response has one
    /// result per text.
    async fn send_write(
        &self,
        path: &str,
        req: WriteRequest,
        extra: &Map<String, Value>,
    ) -> Result<Vec<WriteResult>, Error> {
        req.check()?;
        let body: WriteResponse = self
            .send_with_extra(Method::POST, path, &req, extra, RetryClass::Full)
            .await?;
        if body.improvements.len() < req.text.len() {
            return Err(Error::Api {
                status: None,
                message: format!(
                    "expected {} improvements in the response, received {}",
                    req.text.len(),
                    body.improvements.len()
                ),
                should_retry: false,
            });
        }
        Ok(body.improvements)
    }
}

/// Body of `POST /v2/write/rephrase` and `POST /v2/write/correct`; correct
/// never sets `writing_style` or `tone`.
#[derive(Serialize)]
struct WriteRequest {
    text: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    writing_style: Option<WritingStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<WritingTone>,
}

impl WriteRequest {
    fn new(text: Vec<String>) -> Self {
        WriteRequest {
            text,
            target_lang: None,
            writing_style: None,
            tone: None,
        }
    }

    fn check(&self) -> Result<(), Error> {
        if self.text.iter().any(String::is_empty) {
            return Err(Error::argument("text must not be empty".to_string()));
        }
        if self.target_lang.as_deref() == Some("") {
            return Err(Error::argument(
                "target_lang must not be empty; leave it unset to keep the language of the text"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// A custom instruction given inline to [`DeepLClient::create_style_rule`],
/// sent as `{label, prompt, source_language}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CustomInstructionInput {
    /// A short human-readable label.
    pub label: String,
    /// The instruction text applied during translation.
    pub prompt: String,
    /// The source language the instruction applies to; `None` for every
    /// source language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_language: Option<String>,
}

impl CustomInstructionInput {
    /// An instruction for every source language; set
    /// [`source_language`](Self::source_language) to scope it to one.
    pub fn new(label: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            prompt: prompt.into(),
            source_language: None,
        }
    }

    /// Scope the instruction to one source language.
    pub fn source_language(mut self, lang: impl Into<String>) -> Self {
        self.source_language = Some(lang.into());
        self
    }

    fn check(&self) -> Result<(), Error> {
        if self.label.is_empty() {
            return Err(Error::argument("label must not be empty".to_string()));
        }
        if self.prompt.is_empty() {
            return Err(Error::argument("prompt must not be empty".to_string()));
        }
        check_source_language(self.source_language.as_deref())
    }
}

fn check_source_language(lang: Option<&str>) -> Result<(), Error> {
    if lang == Some("") {
        return Err(Error::argument(
            "source_language must not be empty; leave it unset for every source language"
                .to_string(),
        ));
    }
    Ok(())
}

fn style_rule_path(style_rule: &StyleRuleRef, suffix: &str) -> Result<String, Error> {
    if style_rule.0.is_empty() {
        return Err(Error::argument("style_rule must not be empty".to_string()));
    }
    Ok(format!(
        "/v3/style_rules/{}{suffix}",
        segment(&style_rule.0)
    ))
}

fn custom_instruction_path(
    style_rule: &StyleRuleRef,
    instruction: &CustomInstructionRef,
) -> Result<String, Error> {
    let base = style_rule_path(style_rule, "/custom_instructions")?;
    if instruction.0.is_empty() {
        return Err(Error::argument("instruction must not be empty".to_string()));
    }
    Ok(format!("{base}/{}", segment(&instruction.0)))
}

/// A pending request from [`DeepLClient::get_all_style_rules`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct GetAllStyleRules {
    client: DeepLClient,
    page: Option<u32>,
    page_size: Option<u32>,
    detailed: Option<bool>,
}

impl GetAllStyleRules {
    /// The page to return, 0-based.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// The number of style rule lists per page.
    pub fn page_size(mut self, page_size: u32) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// Include each list's configured rules and custom instructions.
    pub fn detailed(mut self, detailed: bool) -> Self {
        self.detailed = Some(detailed);
        self
    }

    /// Fetch the page.
    pub async fn send(self) -> Result<Vec<StyleRuleInfo>, Error> {
        let page = self.page.map(|p| p.to_string());
        let page_size = self.page_size.map(|p| p.to_string());
        let detailed = self.detailed.map(|d| d.to_string());
        let query: Vec<(&str, &str)> = [
            ("page", page.as_deref()),
            ("page_size", page_size.as_deref()),
            ("detailed", detailed.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
        let wrapper: StyleRuleList = self.client.get_json("/v3/style_rules", &query).await?;
        Ok(wrapper.style_rules)
    }
}

/// A pending request from [`DeepLClient::create_style_rule`].
#[must_use = "a style rule list is only created when you call .send().await"]
pub struct CreateStyleRule {
    client: DeepLClient,
    req: CreateStyleRuleRequest,
    extra: Map<String, Value>,
}

impl CreateStyleRule {
    /// The rules to enable, as category → rule → option; sent as given.
    pub fn configured_rules(mut self, rules: ConfiguredRules) -> Self {
        self.req.configured_rules = Some(rules);
        self
    }

    /// Custom instructions to create with the list.
    pub fn custom_instructions(
        mut self,
        instructions: impl IntoIterator<Item = CustomInstructionInput>,
    ) -> Self {
        self.req.custom_instructions = Some(instructions.into_iter().collect());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then create the style rule list.
    pub async fn send(self) -> Result<StyleRuleInfo, Error> {
        if self.req.name.is_empty() {
            return Err(Error::argument("name must not be empty".to_string()));
        }
        if self.req.language.is_empty() {
            return Err(Error::argument("language must not be empty".to_string()));
        }
        for instruction in self.req.custom_instructions.iter().flatten() {
            check_source_language(instruction.source_language.as_deref())?;
        }
        self.client
            .send_with_extra(
                Method::POST,
                "/v3/style_rules",
                &self.req,
                &self.extra,
                RetryClass::Create,
            )
            .await
    }
}

/// Body of `POST /v3/style_rules`.
#[derive(Serialize)]
struct CreateStyleRuleRequest {
    name: String,
    language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    configured_rules: Option<ConfiguredRules>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<Vec<CustomInstructionInput>>,
}

/// A pending request from [`DeepLClient::update_style_rule_name`].
#[must_use = "a style rule list is only renamed when you call .send().await"]
pub struct UpdateStyleRuleName {
    client: DeepLClient,
    style_rule: StyleRuleRef,
    name: String,
    extra: Map<String, Value>,
}

impl UpdateStyleRuleName {
    extra_body_parameters_setter!();

    /// Check the arguments, then rename the style rule list.
    pub async fn send(self) -> Result<StyleRuleInfo, Error> {
        let path = style_rule_path(&self.style_rule, "")?;
        if self.name.is_empty() {
            return Err(Error::argument("name must not be empty".to_string()));
        }
        let body = NameBody { name: self.name };
        self.client
            .send_with_extra(Method::PATCH, &path, &body, &self.extra, RetryClass::Full)
            .await
    }
}

/// A pending request from [`DeepLClient::update_style_rule_configured_rules`].
#[must_use = "the rules are only replaced when you call .send().await"]
pub struct UpdateStyleRuleConfiguredRules {
    client: DeepLClient,
    style_rule: StyleRuleRef,
    configured_rules: ConfiguredRules,
    extra: Map<String, Value>,
}

impl UpdateStyleRuleConfiguredRules {
    extra_body_parameters_setter!();

    /// Check the arguments, then replace the configured rules.
    pub async fn send(self) -> Result<StyleRuleInfo, Error> {
        let path = style_rule_path(&self.style_rule, "/configured_rules")?;
        self.client
            .send_with_extra(
                Method::PUT,
                &path,
                &self.configured_rules,
                &self.extra,
                RetryClass::Full,
            )
            .await
    }
}

fn style_profile_path(style_profile: &StyleProfileRef) -> Result<String, Error> {
    if style_profile.0.is_empty() {
        return Err(Error::argument(
            "style_profile must not be empty".to_string(),
        ));
    }
    Ok(format!("/v3/style_profiles/{}", segment(&style_profile.0)))
}

/// A pending request from [`DeepLClient::list_style_profiles`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct ListStyleProfiles {
    client: DeepLClient,
    page: Option<u32>,
    page_size: Option<u32>,
}

impl ListStyleProfiles {
    /// The page to return, 0-based.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// The number of style profiles per page.
    pub fn page_size(mut self, page_size: u32) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// Fetch the page.
    pub async fn send(self) -> Result<Vec<StyleProfile>, Error> {
        let page = self.page.map(|p| p.to_string());
        let page_size = self.page_size.map(|p| p.to_string());
        let query: Vec<(&str, &str)> = [
            ("page", page.as_deref()),
            ("page_size", page_size.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
        let wrapper: StyleProfileList = self.client.get_json("/v3/style_profiles", &query).await?;
        Ok(wrapper.style_profiles)
    }
}

/// Body of `POST /v3/style_profiles` and `PATCH /v3/style_profiles/{id}`.
#[derive(Serialize, Default)]
struct StyleProfileBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    industry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    glossary_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style_rule_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_memory_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    glossary_priority_order_enabled: Option<bool>,
}

/// The option setters shared by [`CreateStyleProfile`] and
/// [`UpdateStyleProfile`].
macro_rules! style_profile_setters {
    ($update:literal) => {
        #[doc = concat!("The free-text description.", $update)]
        pub fn description(mut self, description: impl Into<String>) -> Self {
            self.body.description = Some(description.into());
            self
        }

        #[doc = concat!("The industry the profile is written for.", $update)]
        pub fn industry(mut self, industry: impl Into<String>) -> Self {
            self.body.industry = Some(industry.into());
            self
        }

        /// The glossaries to link, as IDs or [`MultilingualGlossaryInfo`]s,
        /// highest priority first; sent as given.
        pub fn glossary_ids<G: Into<MultilingualGlossaryRef>>(
            mut self,
            glossaries: impl IntoIterator<Item = G>,
        ) -> Self {
            self.body.glossary_ids = Some(glossaries.into_iter().map(|g| g.into().0).collect());
            self
        }

        /// The style rule lists to link, as IDs or [`StyleRuleInfo`]s; sent as
        /// given.
        pub fn style_rule_ids<S: Into<StyleRuleRef>>(
            mut self,
            style_rules: impl IntoIterator<Item = S>,
        ) -> Self {
            self.body.style_rule_ids = Some(style_rules.into_iter().map(|s| s.into().0).collect());
            self
        }

        /// The translation memories to link, as IDs or [`TranslationMemoryInfo`]s;
        /// sent as given.
        pub fn translation_memory_ids<T: Into<TranslationMemoryRef>>(
            mut self,
            translation_memories: impl IntoIterator<Item = T>,
        ) -> Self {
            self.body.translation_memory_ids = Some(
                translation_memories
                    .into_iter()
                    .map(|t| t.into().0)
                    .collect(),
            );
            self
        }

        /// Whether the order of the glossary IDs sets their priority.
        pub fn glossary_priority_order_enabled(mut self, enabled: bool) -> Self {
            self.body.glossary_priority_order_enabled = Some(enabled);
            self
        }

        extra_body_parameters_setter!();
    };
}

/// A pending request from [`DeepLClient::create_style_profile`].
#[must_use = "a style profile is only created when you call .send().await"]
pub struct CreateStyleProfile {
    client: DeepLClient,
    body: StyleProfileBody,
    extra: Map<String, Value>,
}

impl CreateStyleProfile {
    style_profile_setters!("");

    /// Create the style profile.
    pub async fn send(self) -> Result<StyleProfile, Error> {
        self.client
            .send_with_extra(
                Method::POST,
                "/v3/style_profiles",
                &self.body,
                &self.extra,
                RetryClass::Create,
            )
            .await
    }
}

/// A pending request from [`DeepLClient::update_style_profile`].
#[must_use = "a style profile is only updated when you call .send().await"]
pub struct UpdateStyleProfile {
    client: DeepLClient,
    style_profile: StyleProfileRef,
    body: StyleProfileBody,
    extra: Map<String, Value>,
}

impl UpdateStyleProfile {
    /// The new name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.body.name = Some(name.into());
        self
    }

    style_profile_setters!(" An empty string clears it.");

    /// Check the arguments, then update the style profile.
    pub async fn send(self) -> Result<StyleProfile, Error> {
        let path = style_profile_path(&self.style_profile)?;
        self.client
            .send_with_extra(
                Method::PATCH,
                &path,
                &self.body,
                &self.extra,
                RetryClass::Full,
            )
            .await
    }
}

/// The path of a translation memory, or of `suffix` below it; an empty ID is
/// an argument error.
fn translation_memory_path(
    translation_memory: &TranslationMemoryRef,
    suffix: &str,
) -> Result<String, Error> {
    if translation_memory.0.is_empty() {
        return Err(Error::argument(
            "translation_memory must not be empty".to_string(),
        ));
    }
    Ok(format!(
        "/v3/translation_memories/{}{suffix}",
        segment(&translation_memory.0)
    ))
}

/// The download URL of a completed export job.
fn download_url(job: &TranslationMemoryJob) -> Result<&str, Error> {
    match job.result().and_then(|r| r.download_url.as_deref()) {
        Some(url) if !url.is_empty() => Ok(url),
        _ => Err(Error::Api {
            status: None,
            message: "the translation memory job has no download URL; it has not completed \
                      or is not an export"
                .to_string(),
            should_retry: false,
        }),
    }
}

/// A pending request from [`DeepLClient::list_translation_memories`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct ListTranslationMemories {
    client: DeepLClient,
    page: Option<u32>,
    page_size: Option<u32>,
}

impl ListTranslationMemories {
    /// The page to return, 0-based.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// The number of translation memories per page (1–100).
    pub fn page_size(mut self, page_size: u32) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// Fetch the page.
    pub async fn send(self) -> Result<Vec<TranslationMemoryInfo>, Error> {
        let page = self.page.map(|p| p.to_string());
        let page_size = self.page_size.map(|p| p.to_string());
        let query: Vec<(&str, &str)> = [
            ("page", page.as_deref()),
            ("page_size", page_size.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
        let wrapper: TranslationMemoryList = self
            .client
            .get_json("/v3/translation_memories", &query)
            .await?;
        Ok(wrapper.translation_memories)
    }
}

/// A pending request from [`DeepLClient::list_translation_memory_segments`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct ListTranslationMemorySegments {
    client: DeepLClient,
    translation_memory: TranslationMemoryRef,
    page_size: Option<u32>,
    page_cursor: Option<String>,
    filter_text: Option<String>,
    filter_case_sensitive: Option<bool>,
}

impl ListTranslationMemorySegments {
    /// The number of segments per page (1–100; the API defaults to 50).
    pub fn page_size(mut self, page_size: u32) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// The [`next_page_cursor`](TranslationMemorySegments::next_page_cursor)
    /// of the previous page. Omit it for the first page.
    pub fn page_cursor(mut self, page_cursor: impl Into<String>) -> Self {
        self.page_cursor = Some(page_cursor.into());
        self
    }

    /// Return only segments whose source or any translation contains this
    /// text (at least 2 characters).
    pub fn filter_text(mut self, filter_text: impl Into<String>) -> Self {
        self.filter_text = Some(filter_text.into());
        self
    }

    /// Whether [`filter_text`](Self::filter_text) matches case-sensitively
    /// (the API defaults to `false`).
    pub fn filter_case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.filter_case_sensitive = Some(case_sensitive);
        self
    }

    /// Check the arguments, then fetch the page.
    pub async fn send(self) -> Result<TranslationMemorySegments, Error> {
        let path = translation_memory_path(&self.translation_memory, "/segments")?;
        let page_size = self.page_size.map(|p| p.to_string());
        let case_sensitive = self.filter_case_sensitive.map(|b| b.to_string());
        let query: Vec<(&str, &str)> = [
            ("page_size", page_size.as_deref()),
            ("page_cursor", self.page_cursor.as_deref()),
            ("filter_text", self.filter_text.as_deref()),
            ("filter_case_sensitive", case_sensitive.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
        self.client.get_json(&path, &query).await
    }
}

/// Request body of the translation memory and example document imports.
#[derive(Serialize)]
struct ImportBody<'a> {
    source_file: ImportSourceFile<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameters: Option<ImportParameters<'a>>,
}

#[derive(Serialize)]
struct ImportSourceFile<'a> {
    file_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_type: Option<&'a str>,
    content_length: u64,
}

#[derive(Serialize)]
struct ImportParameters<'a> {
    display_name: &'a str,
}

/// A pending request from [`DeepLClient::create_translation_memory_import`].
#[must_use = "an import job is only created when you call .send().await"]
pub struct CreateTranslationMemoryImport {
    client: DeepLClient,
    file_name: String,
    content_length: u64,
    content_type: Option<String>,
    display_name: Option<String>,
    extra: Map<String, Value>,
}

impl CreateTranslationMemoryImport {
    /// The content type of the file. Not sent unless set; the API defaults to
    /// `application/xml`, which is right for TMX.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// The name of the translation memory the import creates.
    pub fn display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then create the import job.
    pub async fn send(self) -> Result<TranslationMemoryImport, Error> {
        self.client
            .create_import(
                "/v3/translation_memories/import",
                &self.file_name,
                self.content_length,
                self.content_type.as_deref(),
                self.display_name.as_deref(),
                &self.extra,
            )
            .await
    }
}

/// The content type the file helpers upload with unless one is set.
const TMX_CONTENT_TYPE: &str = "application/xml";

/// A pending upload from [`DeepLClient::upload_translation_memory_file`].
#[must_use = "nothing is uploaded until you call .send().await"]
pub struct UploadTranslationMemoryFile {
    client: DeepLClient,
    upload_url: TranslationMemoryImportRef,
    content: Vec<u8>,
    content_type: Option<String>,
}

impl UploadTranslationMemoryFile {
    /// The content type of the file; it must match the one declared when the
    /// import job was created. Default: `application/xml`.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// Upload the file with a `PUT`. Any 2xx answer is success.
    ///
    /// Returns [`Error::Argument`] without sending a request if the upload URL
    /// is empty. An error answer of the upload URL is always [`Error::Api`]
    /// with its status ([`should_retry`](Error::should_retry) for 429 and
    /// 5xx), never one of the DeepL API variants such as [`Error::NotFound`].
    pub async fn send(self) -> Result<(), Error> {
        let content_type = self.content_type.as_deref().unwrap_or(TMX_CONTENT_TYPE);
        self.client
            .upload_storage(
                &self.upload_url.0,
                self.content.into(),
                content_type,
                "translation memory file",
            )
            .await
    }
}

/// A pending wait from [`DeepLClient::wait_until_translation_memory_job_done`].
#[must_use = "nothing is waited for until you call .send().await"]
pub struct WaitUntilTranslationMemoryJobDone {
    client: DeepLClient,
    job: TranslationMemoryJobRef,
    timeout: Option<Duration>,
}

impl WaitUntilTranslationMemoryJobDone {
    /// Limit the wait. Default: no limit. Zero checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Check the status every 5 s until the job is
    /// [`Completed`](crate::TranslationMemoryJobStatus::Completed), and return
    /// the completed job. Any other status, including one this crate does not
    /// know, keeps the wait going.
    ///
    /// Returns [`Error::Argument`] without sending a request if the job ID is
    /// empty, [`Error::Api`] with the job's error message if it fails or
    /// expires, and [`Error::Api`] if the timeout expires first. The last wait
    /// is cut so the call never runs past the timeout.
    pub async fn send(self) -> Result<TranslationMemoryJob, Error> {
        self.client
            .wait_until_job_completed(&self.job.0, self.timeout, &mut None)
            .await
    }
}

/// A pending import from
/// [`DeepLClient::import_translation_memory_from_filepath`]: create the
/// import job, upload the file, wait until the job completes. Add options with
/// the chainable setters, then call
/// [`send`](ImportTranslationMemoryFromFilepath::send).
#[must_use = "nothing is imported until you call .send().await"]
pub struct ImportTranslationMemoryFromFilepath {
    client: DeepLClient,
    input: PathBuf,
    content_type: Option<String>,
    display_name: Option<String>,
    timeout: Option<Duration>,
    extra: Map<String, Value>,
}

impl ImportTranslationMemoryFromFilepath {
    /// The content type of the file. Default: `application/xml`, which is
    /// right for TMX; sent to the import request only when set.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// The name of the translation memory the import creates.
    pub fn display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }

    /// Limit the wait for the job after the upload. Default: no limit. Zero
    /// checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    extra_body_parameters_setter!();

    /// Import the file and return the completed job; its
    /// [`result`](TranslationMemoryJob::result) carries the ID of the new
    /// translation memory.
    ///
    /// Returns [`Error::Argument`] without sending a request if `input` does
    /// not exist. Every other failure is an [`Error::TranslationMemoryJob`]
    /// wrapping the cause: an `input` that cannot be read or is empty (before
    /// any request), and any failure of the job creation, the upload or the
    /// wait (failure status, timeout). Once the job was created, the error
    /// carries its ID, and after the first status check the last job status,
    /// so the import can be resumed with
    /// [`DeepLClient::wait_until_translation_memory_job_done`].
    pub async fn send(self) -> Result<TranslationMemoryJob, Error> {
        let content = match tokio::fs::read(&self.input).await {
            Ok(content) => content,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(missing_input(&self.input))
            }
            Err(e) => return Err(translation_memory_job_error(None, None, Error::io(e))),
        };
        let file_name = self
            .input
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let content_type = self.content_type.as_deref().unwrap_or(TMX_CONTENT_TYPE);
        let mut job_id = None;
        let mut last = None;
        let result = async {
            let create = CreateTranslationMemoryImport {
                client: self.client.clone(),
                file_name,
                content_length: content.len() as u64,
                content_type: self.content_type.clone(),
                display_name: self.display_name.clone(),
                extra: self.extra.clone(),
            };
            let created = create.send().await?;
            let job = job_id.insert(created.job_id);
            self.client
                .upload_storage(
                    &created.upload_url,
                    content.into(),
                    content_type,
                    "translation memory file",
                )
                .await?;
            self.client
                .wait_until_job_completed(job, self.timeout, &mut last)
                .await
        }
        .await;
        result.map_err(|e| translation_memory_job_error(job_id, last, e))
    }
}

/// A pending export from
/// [`DeepLClient::export_translation_memory_to_filepath`]: create the export
/// job, wait until it completes, download the file. Chain
/// [`timeout`](Self::timeout), then call
/// [`send`](ExportTranslationMemoryToFilepath::send).
#[must_use = "nothing is exported until you call .send().await"]
pub struct ExportTranslationMemoryToFilepath {
    client: DeepLClient,
    translation_memory: TranslationMemoryRef,
    output: PathBuf,
    timeout: Option<Duration>,
}

impl ExportTranslationMemoryToFilepath {
    /// Limit the wait for the export job. Default: no limit. Zero checks the
    /// status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Export the translation memory and return the completed job.
    ///
    /// Every failure is an [`Error::TranslationMemoryJob`] wrapping the cause:
    /// an `output` that exists or cannot be created (before any request), an
    /// empty translation memory ID, and any failure of the job creation, the
    /// wait (failure status, timeout) or the download. Once the job was
    /// created, the error carries its ID, and after the first status check the
    /// last job status. The output file is removed on failure.
    pub async fn send(self) -> Result<TranslationMemoryJob, Error> {
        let (output, file) = NewOutput::create(&self.output)
            .await
            .map_err(|e| translation_memory_job_error(None, None, e))?;
        let mut job_id = None;
        let mut last = None;
        let result = async {
            let created = self
                .client
                .create_translation_memory_export(self.translation_memory.clone())
                .await?;
            let job = job_id.insert(created.job_id);
            let completed = self
                .client
                .wait_until_job_completed(job, self.timeout, &mut last)
                .await?;
            self.client
                .download_storage_into(download_url(&completed)?, &file)
                .await?;
            Ok(completed)
        }
        .await;
        match result {
            Ok(completed) => {
                drop(file);
                output.keep();
                Ok(completed)
            }
            Err(e) => Err(translation_memory_job_error(job_id, last, e)),
        }
    }
}

fn translation_memory_job_error(
    job_id: Option<String>,
    job: Option<TranslationMemoryJob>,
    source: Error,
) -> Error {
    Error::TranslationMemoryJob {
        job_id,
        job: job.map(Box::new),
        source: Box::new(source),
    }
}

/// A job polled by the shared wait loop.
trait PolledJob: DeserializeOwned + Clone {
    /// Names the job in error messages.
    const KIND: &'static str;
    /// The path the job is fetched below.
    const PATH: &'static str;
    fn id(&self) -> &str;
    fn done(&self) -> bool;
    fn ok(&self) -> bool;
    /// The error message of a failed or expired job.
    fn failure_message(&self) -> String;
}

macro_rules! polled_job {
    ($job:ty, $kind:literal, $path:literal) => {
        impl PolledJob for $job {
            const KIND: &'static str = $kind;
            const PATH: &'static str = $path;
            fn id(&self) -> &str {
                &self.job_id
            }
            fn done(&self) -> bool {
                <$job>::done(self)
            }
            fn ok(&self) -> bool {
                <$job>::ok(self)
            }
            fn failure_message(&self) -> String {
                match self.result() {
                    Some(r) => match r.error_message.as_deref() {
                        Some(m) if !m.is_empty() => m.to_string(),
                        _ => format!("{} {}", Self::KIND, r.status.as_str()),
                    },
                    None => format!("{} failed", Self::KIND),
                }
            }
        }
    };
}

polled_job!(
    TranslationMemoryJob,
    "translation memory job",
    "/v3/translation_memories/jobs"
);
polled_job!(
    ExampleDocumentJob,
    "example document job",
    "/v3/example_documents/jobs"
);

/// The path of an example document; an empty ID is an argument error.
fn example_document_path(example_document: &ExampleDocumentRef) -> Result<String, Error> {
    if example_document.0.is_empty() {
        return Err(Error::argument(
            "example_document must not be empty".to_string(),
        ));
    }
    Ok(format!(
        "/v3/example_documents/{}",
        segment(&example_document.0)
    ))
}

/// A pending request from [`DeepLClient::list_example_documents`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct ListExampleDocuments {
    client: DeepLClient,
    page: Option<u32>,
    page_size: Option<u32>,
}

impl ListExampleDocuments {
    /// The page to return, 0-based.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// The number of example documents per page (1–100; larger values are
    /// reduced to 100).
    pub fn page_size(mut self, page_size: u32) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// Fetch the page.
    pub async fn send(self) -> Result<Vec<ExampleDocumentInfo>, Error> {
        let page = self.page.map(|p| p.to_string());
        let page_size = self.page_size.map(|p| p.to_string());
        let query: Vec<(&str, &str)> = [
            ("page", page.as_deref()),
            ("page_size", page_size.as_deref()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
        let wrapper: ExampleDocumentList = self
            .client
            .get_json("/v3/example_documents", &query)
            .await?;
        Ok(wrapper.example_documents)
    }
}

/// A pending request from [`DeepLClient::create_example_document_import`].
#[must_use = "an import job is only created when you call .send().await"]
pub struct CreateExampleDocumentImport {
    client: DeepLClient,
    file_name: String,
    content_length: u64,
    content_type: Option<String>,
    display_name: Option<String>,
    extra: Map<String, Value>,
}

impl CreateExampleDocumentImport {
    /// The content type of the file. Not sent unless set; the extension of
    /// `file_name`, not the content type, decides how the file is read.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// The name of the example document the import creates. The API names it
    /// after the file unless set.
    pub fn display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then create the import job.
    pub async fn send(self) -> Result<ExampleDocumentImport, Error> {
        self.client
            .create_import(
                "/v3/example_documents/import",
                &self.file_name,
                self.content_length,
                self.content_type.as_deref(),
                self.display_name.as_deref(),
                &self.extra,
            )
            .await
    }
}

/// The content type an example document is uploaded with unless one is set.
const OCTET_STREAM: &str = "application/octet-stream";

/// A pending upload from [`DeepLClient::upload_example_document_file`].
#[must_use = "nothing is uploaded until you call .send().await"]
pub struct UploadExampleDocumentFile {
    client: DeepLClient,
    upload_url: ExampleDocumentImportRef,
    content: Vec<u8>,
    content_type: Option<String>,
}

impl UploadExampleDocumentFile {
    /// The content type of the file; it should match the one declared when
    /// the import job was created. Default: `application/octet-stream`.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// Upload the file with a `PUT`. Any 2xx answer is success.
    ///
    /// Returns [`Error::Argument`] without sending a request if the upload URL
    /// is empty. An error answer of the upload URL is always [`Error::Api`]
    /// with its status ([`should_retry`](Error::should_retry) for 429 and
    /// 5xx), never one of the DeepL API variants such as [`Error::NotFound`].
    pub async fn send(self) -> Result<(), Error> {
        let content_type = self.content_type.as_deref().unwrap_or(OCTET_STREAM);
        self.client
            .upload_storage(
                &self.upload_url.0,
                self.content.into(),
                content_type,
                "example document file",
            )
            .await
    }
}

/// A pending wait from [`DeepLClient::wait_until_example_document_job_done`].
#[must_use = "nothing is waited for until you call .send().await"]
pub struct WaitUntilExampleDocumentJobDone {
    client: DeepLClient,
    job: ExampleDocumentJobRef,
    timeout: Option<Duration>,
}

impl WaitUntilExampleDocumentJobDone {
    /// Limit the wait. Default: no limit. Zero checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Check the status every 5 s until the job is
    /// [`Completed`](crate::ExampleDocumentJobStatus::Completed), and return
    /// the completed job. Any other status, including one this crate does not
    /// know, keeps the wait going.
    ///
    /// Returns [`Error::Argument`] without sending a request if the job ID is
    /// empty, [`Error::Api`] with the job's error message if it fails or
    /// expires, and [`Error::Api`] if the timeout expires first. The last wait
    /// is cut so the call never runs past the timeout.
    pub async fn send(self) -> Result<ExampleDocumentJob, Error> {
        self.client
            .wait_until_job_completed(&self.job.0, self.timeout, &mut None)
            .await
    }
}

/// A pending import from
/// [`DeepLClient::import_example_document_from_filepath`]: create the import
/// job, upload the file, wait until the job completes. Add options with the
/// chainable setters, then call
/// [`send`](ImportExampleDocumentFromFilepath::send).
#[must_use = "nothing is imported until you call .send().await"]
pub struct ImportExampleDocumentFromFilepath {
    client: DeepLClient,
    input: PathBuf,
    content_type: Option<String>,
    display_name: Option<String>,
    timeout: Option<Duration>,
    extra: Map<String, Value>,
}

impl ImportExampleDocumentFromFilepath {
    /// The content type of the file, declared on the import and sent with the
    /// upload. Unset: not declared, and uploaded as
    /// `application/octet-stream`.
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// The name of the example document the import creates. The API names it
    /// after the file unless set.
    pub fn display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }

    /// Limit the wait for the job after the upload. Default: no limit. Zero
    /// checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    extra_body_parameters_setter!();

    /// Import the file and return the completed job; its
    /// [`result`](ExampleDocumentJob::result) carries the ID of the new
    /// example document.
    ///
    /// Returns [`Error::Argument`] without sending a request if `input` does
    /// not exist. Every other failure is an [`Error::ExampleDocumentJob`]
    /// wrapping the cause: an `input` that cannot be read or is empty (before
    /// any request), and any failure of the job creation, the upload or the
    /// wait (failure status, timeout). Once the job was created, the error
    /// carries its ID, and after the first status check the last job status,
    /// so the import can be resumed with
    /// [`DeepLClient::wait_until_example_document_job_done`].
    pub async fn send(self) -> Result<ExampleDocumentJob, Error> {
        let content = match tokio::fs::read(&self.input).await {
            Ok(content) => content,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(missing_input(&self.input))
            }
            Err(e) => return Err(example_document_job_error(None, None, Error::io(e))),
        };
        let file_name = self
            .input
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let content_type = self.content_type.as_deref().unwrap_or(OCTET_STREAM);
        let mut job_id = None;
        let mut last = None;
        let result = async {
            let created: ExampleDocumentImport = self
                .client
                .create_import(
                    "/v3/example_documents/import",
                    &file_name,
                    content.len() as u64,
                    self.content_type.as_deref(),
                    self.display_name.as_deref(),
                    &self.extra,
                )
                .await?;
            let job = job_id.insert(created.job_id);
            self.client
                .upload_storage(
                    &created.upload_url,
                    content.into(),
                    content_type,
                    "example document file",
                )
                .await?;
            self.client
                .wait_until_job_completed(job, self.timeout, &mut last)
                .await
        }
        .await;
        result.map_err(|e| example_document_job_error(job_id, last, e))
    }
}

fn example_document_job_error(
    job_id: Option<String>,
    job: Option<ExampleDocumentJob>,
    source: Error,
) -> Error {
    Error::ExampleDocumentJob {
        job_id,
        job: job.map(Box::new),
        source: Box::new(source),
    }
}

/// The path of a spoken terms collection, or of `suffix` below it; an empty ID
/// is an argument error.
fn spoken_terms_path(spoken_terms: &SpokenTermsRef, suffix: &str) -> Result<String, Error> {
    if spoken_terms.0.is_empty() {
        return Err(Error::argument(
            "spoken_terms must not be empty".to_string(),
        ));
    }
    Ok(format!(
        "/v3/spoken-terms/{}{suffix}",
        segment(&spoken_terms.0)
    ))
}

fn check_lang(lang: &str) -> Result<&str, Error> {
    if lang.is_empty() {
        return Err(Error::argument("lang must not be empty".to_string()));
    }
    Ok(lang)
}

/// One term list as sent in a spoken terms request body.
#[derive(Serialize)]
struct SpokenTermsListBody<'a> {
    lang: &'a str,
    entries: String,
}

impl<'a> SpokenTermsListBody<'a> {
    /// Check the language code and the terms; the trimmed terms are sent one
    /// per line.
    fn new(entries: &'a SpokenTermsEntries) -> Result<Self, Error> {
        let lang = check_lang(&entries.lang)?;
        let terms = entries
            .entries
            .iter()
            .map(|t| check_term(t, "spoken term"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(SpokenTermsListBody {
            lang,
            entries: terms.join("\n"),
        })
    }

    fn all(term_lists: &'a [SpokenTermsEntries]) -> Result<Vec<Self>, Error> {
        term_lists.iter().map(Self::new).collect()
    }
}

#[derive(Serialize)]
struct SpokenTermsBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    term_lists: Option<Vec<SpokenTermsListBody<'a>>>,
}

/// A pending request from [`DeepLClient::create_spoken_terms`].
#[must_use = "a spoken terms collection is only created when you call .send().await"]
pub struct CreateSpokenTerms {
    client: DeepLClient,
    name: String,
    term_lists: Vec<SpokenTermsEntries>,
    extra: Map<String, Value>,
}

impl CreateSpokenTerms {
    extra_body_parameters_setter!();

    /// Check the arguments, then create the collection.
    pub async fn send(self) -> Result<SpokenTerms, Error> {
        let body = SpokenTermsBody {
            name: Some(&self.name),
            term_lists: Some(SpokenTermsListBody::all(&self.term_lists)?),
        };
        self.client
            .send_with_extra(
                Method::POST,
                "/v3/spoken-terms",
                &body,
                &self.extra,
                RetryClass::Create,
            )
            .await
    }
}

/// A pending request from [`DeepLClient::update_spoken_terms`].
#[must_use = "a spoken terms collection is only updated when you call .send().await"]
pub struct UpdateSpokenTerms {
    client: DeepLClient,
    spoken_terms: SpokenTermsRef,
    name: Option<String>,
    term_lists: Option<Vec<SpokenTermsEntries>>,
    extra: Map<String, Value>,
}

impl UpdateSpokenTerms {
    /// The new collection name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Term lists whose terms are merged into the collection's; a list for a
    /// language the collection does not have yet is created.
    pub fn term_lists(mut self, term_lists: impl IntoIterator<Item = SpokenTermsEntries>) -> Self {
        self.term_lists = Some(term_lists.into_iter().collect());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then update the collection.
    pub async fn send(self) -> Result<SpokenTerms, Error> {
        let path = spoken_terms_path(&self.spoken_terms, "")?;
        let body = SpokenTermsBody {
            name: self.name.as_deref(),
            term_lists: match &self.term_lists {
                Some(lists) => Some(SpokenTermsListBody::all(lists)?),
                None => None,
            },
        };
        self.client
            .send_with_extra(Method::PATCH, &path, &body, &self.extra, RetryClass::Full)
            .await
    }
}

/// A pending request from [`DeepLClient::replace_spoken_terms_list`].
#[must_use = "a term list is only replaced when you call .send().await"]
pub struct ReplaceSpokenTermsList {
    client: DeepLClient,
    spoken_terms: SpokenTermsRef,
    entries: SpokenTermsEntries,
    extra: Map<String, Value>,
}

impl ReplaceSpokenTermsList {
    extra_body_parameters_setter!();

    /// Check the arguments, then replace the term list.
    pub async fn send(self) -> Result<SpokenTermsList, Error> {
        let path = spoken_terms_path(&self.spoken_terms, "/term-lists")?;
        let body = SpokenTermsListBody::new(&self.entries)?;
        self.client
            .send_with_extra(Method::PUT, &path, &body, &self.extra, RetryClass::Full)
            .await
    }
}

/// A pending request from [`DeepLClient::create_style_rule_custom_instruction`].
#[must_use = "a custom instruction is only created when you call .send().await"]
pub struct CreateStyleRuleCustomInstruction {
    client: DeepLClient,
    style_rule: StyleRuleRef,
    body: CustomInstructionInput,
    extra: Map<String, Value>,
}

impl CreateStyleRuleCustomInstruction {
    /// Scope the instruction to one source language.
    pub fn source_language(mut self, lang: impl Into<String>) -> Self {
        self.body.source_language = Some(lang.into());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then create the custom instruction.
    pub async fn send(self) -> Result<CustomInstruction, Error> {
        let path = style_rule_path(&self.style_rule, "/custom_instructions")?;
        self.body.check()?;
        self.client
            .send_with_extra(
                Method::POST,
                &path,
                &self.body,
                &self.extra,
                RetryClass::Create,
            )
            .await
    }
}

/// A pending request from [`DeepLClient::update_style_rule_custom_instruction`].
#[must_use = "a custom instruction is only updated when you call .send().await"]
pub struct UpdateStyleRuleCustomInstruction {
    client: DeepLClient,
    style_rule: StyleRuleRef,
    instruction: CustomInstructionRef,
    body: CustomInstructionInput,
    extra: Map<String, Value>,
}

impl UpdateStyleRuleCustomInstruction {
    /// Scope the instruction to one source language.
    pub fn source_language(mut self, lang: impl Into<String>) -> Self {
        self.body.source_language = Some(lang.into());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then replace the custom instruction.
    pub async fn send(self) -> Result<CustomInstruction, Error> {
        let path = custom_instruction_path(&self.style_rule, &self.instruction)?;
        self.body.check()?;
        self.client
            .send_with_extra(
                Method::PUT,
                &path,
                &self.body,
                &self.extra,
                RetryClass::Full,
            )
            .await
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
    split_sentences: Option<SentenceSplittingMode>,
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
    style_profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag_handling: Option<TagHandlingMode>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    show_translation_memory_matches: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    custom_instructions: Vec<String>,
    show_billed_characters: bool,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_customizations"
    )]
    customizations: Option<TranslationCustomizations>,
    // "Set" for the customizations conflict check, even when empty (and so not sent).
    #[serde(skip)]
    glossary_ids_set: bool,
    #[serde(skip)]
    custom_instructions_set: bool,
}

fn serialize_customizations<S: serde::Serializer>(
    customizations: &Option<TranslationCustomizations>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    customizations
        .as_ref()
        .map(TranslationCustomizations::wire)
        .serialize(serializer)
}

impl TranslateRequest {
    fn check(&self) -> Result<(), Error> {
        let argument = |message: &str| Err(Error::argument(message.to_string()));
        if self.text.iter().any(String::is_empty) {
            return argument("text must not be empty");
        }
        if self.target_lang.is_empty() {
            return argument("target_lang must not be empty");
        }
        if self.source_lang.as_deref() == Some("") {
            return argument("source_lang must not be empty");
        }
        if self.customizations.is_some() {
            let flat_options = [
                ("glossary", self.glossary_id.is_some()),
                ("glossary_ids", self.glossary_ids_set),
                ("style_rule", self.style_id.is_some()),
                ("style_profile", self.style_profile_id.is_some()),
                ("translation_memory", self.translation_memory_id.is_some()),
                (
                    "translation_memory_threshold",
                    self.translation_memory_threshold.is_some(),
                ),
                ("custom_instructions", self.custom_instructions_set),
            ];
            if let Some((setter, _)) = flat_options.iter().find(|(_, set)| *set) {
                return Err(Error::argument(format!(
                    "Specify either {setter} or customizations, not both."
                )));
            }
        }
        if self.glossary_id.is_some() && !self.glossary_ids.is_empty() {
            return argument("glossary and glossary_ids cannot be used together");
        }
        if self.glossary_ids.len() > 5 {
            return argument("glossary_ids supports at most 5 glossaries");
        }
        if let Some(threshold) = self.translation_memory_threshold {
            if self.translation_memory_id.is_none() {
                return argument("translation_memory_threshold requires translation_memory");
            }
            if threshold > 100 {
                return argument("translation_memory_threshold must be between 0 and 100");
            }
        }
        Ok(())
    }
}

/// Body of `POST /v3/glossaries`.
/// Body of the name-only updates: the glossary and style-rule rename `PATCH`es.
/// The path of a glossary, or of `suffix` below it; an empty ID is an argument
/// error.
fn glossary_path(glossary: &MultilingualGlossaryRef, suffix: &str) -> Result<String, Error> {
    if glossary.0.is_empty() {
        return Err(Error::argument("glossary must not be empty".to_string()));
    }
    Ok(format!("/v3/glossaries/{}{suffix}", segment(&glossary.0)))
}

fn check_language_pair(source_lang: &str, target_lang: &str) -> Result<(), Error> {
    if source_lang.is_empty() {
        return Err(Error::argument("source_lang must not be empty".to_string()));
    }
    if target_lang.is_empty() {
        return Err(Error::argument("target_lang must not be empty".to_string()));
    }
    Ok(())
}

/// One dictionary as sent in a glossary request body.
#[derive(Serialize)]
struct DictionaryBody<'a> {
    source_lang: &'a str,
    target_lang: &'a str,
    entries: String,
    entries_format: &'static str,
}

impl<'a> DictionaryBody<'a> {
    /// Check a dictionary and encode its entries as TSV. `require_entries`:
    /// whether a dictionary without entries is an argument error.
    fn tsv(
        dictionary: &'a MultilingualGlossaryDictionaryEntries,
        require_entries: bool,
    ) -> Result<Self, Error> {
        check_language_pair(&dictionary.source_lang, &dictionary.target_lang)?;
        if require_entries && dictionary.entries.is_empty() {
            return Err(Error::argument(
                "glossary dictionary entries must not be empty".to_string(),
            ));
        }
        Ok(DictionaryBody {
            source_lang: &dictionary.source_lang,
            target_lang: &dictionary.target_lang,
            entries: dictionary.entries.to_tsv()?,
            entries_format: "tsv",
        })
    }
}

/// A dictionary given as CSV content.
struct CsvDictionary {
    source_lang: String,
    target_lang: String,
    csv: String,
}

impl CsvDictionary {
    fn new(
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        csv: impl Into<String>,
    ) -> Self {
        CsvDictionary {
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
            csv: csv.into(),
        }
    }

    /// Check the dictionary; `require_csv`: whether empty CSV content is an
    /// argument error.
    fn body(&self, require_csv: bool) -> Result<DictionaryBody<'_>, Error> {
        check_language_pair(&self.source_lang, &self.target_lang)?;
        if require_csv && self.csv.is_empty() {
            return Err(Error::argument("csv must not be empty".to_string()));
        }
        Ok(DictionaryBody {
            source_lang: &self.source_lang,
            target_lang: &self.target_lang,
            entries: self.csv.clone(),
            entries_format: "csv",
        })
    }
}

#[derive(Serialize)]
struct CreateGlossaryBody<'a> {
    name: &'a str,
    dictionaries: Vec<DictionaryBody<'a>>,
}

impl<'a> CreateGlossaryBody<'a> {
    fn new(name: &'a str, dictionaries: Vec<DictionaryBody<'a>>) -> Result<Self, Error> {
        if name.is_empty() {
            return Err(Error::argument("name must not be empty".to_string()));
        }
        Ok(CreateGlossaryBody { name, dictionaries })
    }
}

#[derive(Serialize)]
struct UpdateGlossaryBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dictionaries: Option<Vec<DictionaryBody<'a>>>,
}

impl DeepLClient {
    async fn create_glossary_with(
        &self,
        body: CreateGlossaryBody<'_>,
        extra: &Map<String, Value>,
    ) -> Result<MultilingualGlossaryInfo, Error> {
        self.send_with_extra(
            Method::POST,
            "/v3/glossaries",
            &body,
            extra,
            RetryClass::Create,
        )
        .await
    }

    async fn patch_glossary(
        &self,
        path: &str,
        body: UpdateGlossaryBody<'_>,
        extra: &Map<String, Value>,
    ) -> Result<MultilingualGlossaryInfo, Error> {
        self.send_with_extra(Method::PATCH, path, &body, extra, RetryClass::Full)
            .await
    }

    async fn put_glossary_dictionary(
        &self,
        path: &str,
        body: DictionaryBody<'_>,
        extra: &Map<String, Value>,
    ) -> Result<MultilingualGlossaryDictionaryInfo, Error> {
        self.send_with_extra(Method::PUT, path, &body, extra, RetryClass::Full)
            .await
    }
}

/// A pending request from [`DeepLClient::create_multilingual_glossary`].
#[must_use = "a glossary is only created when you call .send().await"]
pub struct CreateMultilingualGlossary {
    client: DeepLClient,
    name: String,
    dictionaries: Vec<MultilingualGlossaryDictionaryEntries>,
    extra: Map<String, Value>,
}

impl CreateMultilingualGlossary {
    extra_body_parameters_setter!();

    /// Check the arguments, then create the glossary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        if self.dictionaries.is_empty() {
            return Err(Error::argument(
                "dictionaries must not be empty".to_string(),
            ));
        }
        let dictionaries = self
            .dictionaries
            .iter()
            .map(|d| DictionaryBody::tsv(d, true))
            .collect::<Result<_, _>>()?;
        let body = CreateGlossaryBody::new(&self.name, dictionaries)?;
        self.client.create_glossary_with(body, &self.extra).await
    }
}

/// A pending request from [`DeepLClient::create_multilingual_glossary_from_csv`].
#[must_use = "a glossary is only created when you call .send().await"]
pub struct CreateMultilingualGlossaryFromCsv {
    client: DeepLClient,
    name: String,
    dictionary: CsvDictionary,
    extra: Map<String, Value>,
}

impl CreateMultilingualGlossaryFromCsv {
    extra_body_parameters_setter!();

    /// Check the arguments, then create the glossary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        let body = CreateGlossaryBody::new(&self.name, vec![self.dictionary.body(false)?])?;
        self.client.create_glossary_with(body, &self.extra).await
    }
}

/// A pending request from [`DeepLClient::update_multilingual_glossary`].
#[must_use = "a glossary is only updated when you call .send().await"]
pub struct UpdateMultilingualGlossary {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    name: Option<String>,
    dictionaries: Option<Vec<MultilingualGlossaryDictionaryEntries>>,
    extra: Map<String, Value>,
}

impl UpdateMultilingualGlossary {
    /// The new glossary name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Dictionaries whose entries are merged into the glossary's; a dictionary
    /// the glossary does not have yet is created.
    pub fn dictionaries(
        mut self,
        dictionaries: impl IntoIterator<Item = MultilingualGlossaryDictionaryEntries>,
    ) -> Self {
        self.dictionaries = Some(dictionaries.into_iter().collect());
        self
    }

    extra_body_parameters_setter!();

    /// Check the arguments, then update the glossary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        let path = glossary_path(&self.glossary, "")?;
        let dictionaries = match &self.dictionaries {
            Some(dictionaries) => Some(
                dictionaries
                    .iter()
                    .map(|d| DictionaryBody::tsv(d, false))
                    .collect::<Result<_, _>>()?,
            ),
            None => None,
        };
        let body = UpdateGlossaryBody {
            name: self.name.as_deref(),
            dictionaries,
        };
        self.client.patch_glossary(&path, body, &self.extra).await
    }
}

/// A pending request from [`DeepLClient::get_languages_for_resource`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct GetLanguagesForResource {
    client: DeepLClient,
    resource: LanguageResourceName,
    include: Vec<LanguageInclude>,
}

impl GetLanguagesForResource {
    /// Languages and features to include in addition to stable ones, sent as
    /// one `include` query parameter each.
    pub fn include<I: Into<LanguageInclude>>(
        mut self,
        include: impl IntoIterator<Item = I>,
    ) -> Self {
        self.include = include.into_iter().map(Into::into).collect();
        self
    }

    /// Check the arguments, then fetch the languages.
    ///
    /// Returns [`Error::Argument`] without sending a request if the resource
    /// is empty.
    pub async fn send(self) -> Result<Vec<LanguageSupport>, Error> {
        if self.resource.as_str().is_empty() {
            return Err(Error::argument("resource must not be empty".to_string()));
        }
        self.client
            .languages_for(self.resource, &self.include)
            .await
    }
}

/// A pending request from [`DeepLClient::update_multilingual_glossary_name`].
#[must_use = "a glossary is only renamed when you call .send().await"]
pub struct UpdateMultilingualGlossaryName {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    name: String,
    extra: Map<String, Value>,
}

impl UpdateMultilingualGlossaryName {
    extra_body_parameters_setter!();

    /// Check the arguments, then rename the glossary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        let path = glossary_path(&self.glossary, "")?;
        if self.name.is_empty() {
            return Err(Error::argument("name must not be empty".to_string()));
        }
        let body = UpdateGlossaryBody {
            name: Some(&self.name),
            dictionaries: None,
        };
        self.client.patch_glossary(&path, body, &self.extra).await
    }
}

/// A pending request from
/// [`DeepLClient::update_multilingual_glossary_dictionary`].
#[must_use = "a glossary is only updated when you call .send().await"]
pub struct UpdateMultilingualGlossaryDictionary {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    dictionary: MultilingualGlossaryDictionaryEntries,
    extra: Map<String, Value>,
}

impl UpdateMultilingualGlossaryDictionary {
    extra_body_parameters_setter!();

    /// Check the arguments, then merge the entries into the dictionary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        let path = glossary_path(&self.glossary, "")?;
        let body = UpdateGlossaryBody {
            name: None,
            dictionaries: Some(vec![DictionaryBody::tsv(&self.dictionary, true)?]),
        };
        self.client.patch_glossary(&path, body, &self.extra).await
    }
}

/// A pending request from
/// [`DeepLClient::update_multilingual_glossary_dictionary_from_csv`].
#[must_use = "a glossary is only updated when you call .send().await"]
pub struct UpdateMultilingualGlossaryDictionaryFromCsv {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    dictionary: CsvDictionary,
    extra: Map<String, Value>,
}

impl UpdateMultilingualGlossaryDictionaryFromCsv {
    extra_body_parameters_setter!();

    /// Check the arguments, then merge the entries into the dictionary.
    pub async fn send(self) -> Result<MultilingualGlossaryInfo, Error> {
        let path = glossary_path(&self.glossary, "")?;
        let body = UpdateGlossaryBody {
            name: None,
            dictionaries: Some(vec![self.dictionary.body(true)?]),
        };
        self.client.patch_glossary(&path, body, &self.extra).await
    }
}

/// A pending request from
/// [`DeepLClient::replace_multilingual_glossary_dictionary`].
#[must_use = "a dictionary is only replaced when you call .send().await"]
pub struct ReplaceMultilingualGlossaryDictionary {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    dictionary: MultilingualGlossaryDictionaryEntries,
    extra: Map<String, Value>,
}

impl ReplaceMultilingualGlossaryDictionary {
    extra_body_parameters_setter!();

    /// Check the arguments, then replace the dictionary.
    pub async fn send(self) -> Result<MultilingualGlossaryDictionaryInfo, Error> {
        let path = glossary_path(&self.glossary, "/dictionaries")?;
        let body = DictionaryBody::tsv(&self.dictionary, true)?;
        self.client
            .put_glossary_dictionary(&path, body, &self.extra)
            .await
    }
}

/// A pending request from
/// [`DeepLClient::replace_multilingual_glossary_dictionary_from_csv`].
#[must_use = "a dictionary is only replaced when you call .send().await"]
pub struct ReplaceMultilingualGlossaryDictionaryFromCsv {
    client: DeepLClient,
    glossary: MultilingualGlossaryRef,
    dictionary: CsvDictionary,
    extra: Map<String, Value>,
}

impl ReplaceMultilingualGlossaryDictionaryFromCsv {
    extra_body_parameters_setter!();

    /// Check the arguments, then replace the dictionary.
    pub async fn send(self) -> Result<MultilingualGlossaryDictionaryInfo, Error> {
        let path = glossary_path(&self.glossary, "/dictionaries")?;
        let body = self.dictionary.body(true)?;
        self.client
            .put_glossary_dictionary(&path, body, &self.extra)
            .await
    }
}

#[derive(Serialize)]
struct NameBody {
    name: String,
}

/// Options shared by [`TranslateDocument`] and [`TranslateDocumentUpload`].
struct DocumentOptions {
    target_lang: String,
    source_lang: Option<String>,
    formality: Option<Formality>,
    glossary: Option<String>,
    glossary_ids: Vec<String>,
    style_rule: Option<String>,
    style_profile: Option<String>,
    translation_memory: Option<String>,
    translation_memory_ids: Vec<String>,
    translation_memory_threshold: Option<u8>,
    custom_instructions: Vec<String>,
    filename: Option<String>,
    output_format: Option<String>,
    enable_watermark: Option<bool>,
    extra: Map<String, Value>,
}

impl DocumentOptions {
    fn new(target_lang: String) -> Self {
        DocumentOptions {
            target_lang,
            source_lang: None,
            formality: None,
            glossary: None,
            glossary_ids: Vec::new(),
            style_rule: None,
            style_profile: None,
            translation_memory: None,
            translation_memory_ids: Vec::new(),
            translation_memory_threshold: None,
            custom_instructions: Vec::new(),
            filename: None,
            output_format: None,
            enable_watermark: None,
            extra: Map::new(),
        }
    }

    fn check(&self) -> Result<(), Error> {
        let argument = |message: &str| Err(Error::argument(message.to_string()));
        if self.target_lang.is_empty() {
            return argument("target_lang must not be empty");
        }
        if self.source_lang.as_deref() == Some("") {
            return argument("source_lang must not be empty");
        }
        if self.glossary.is_some() && !self.glossary_ids.is_empty() {
            return argument("glossary and glossary_ids cannot be used together");
        }
        if self.glossary_ids.len() > 5 {
            return argument("glossary_ids supports at most 5 glossaries");
        }
        if (self.glossary.is_some() || !self.glossary_ids.is_empty()) && self.source_lang.is_none()
        {
            return argument("source_lang is required with glossary or glossary_ids");
        }
        if let Some(threshold) = self.translation_memory_threshold {
            if self.translation_memory.is_none() && self.translation_memory_ids.is_empty() {
                return argument(
                    "translation_memory_threshold requires translation_memory or translation_memory_ids",
                );
            }
            if threshold > 100 {
                return argument("translation_memory_threshold must be between 0 and 100");
            }
        }
        Ok(())
    }

    /// The multipart text fields, `extra_body_parameters` merged last: a
    /// `null` removes the field, other values replace it.
    fn form_fields(&self) -> Vec<(String, String)> {
        let mut fields = vec![("target_lang".to_string(), self.target_lang.clone())];
        let mut add = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                fields.push((name.to_string(), value));
            }
        };
        add("source_lang", self.source_lang.clone());
        add(
            "formality",
            self.formality.as_ref().map(|f| f.as_str().to_string()),
        );
        add("glossary_id", self.glossary.clone());
        add(
            "glossary_ids",
            (!self.glossary_ids.is_empty()).then(|| self.glossary_ids.join(",")),
        );
        add("style_id", self.style_rule.clone());
        add("style_profile_id", self.style_profile.clone());
        add("translation_memory_id", self.translation_memory.clone());
        add(
            "translation_memory_ids",
            (!self.translation_memory_ids.is_empty())
                .then(|| self.translation_memory_ids.join(",")),
        );
        add(
            "translation_memory_threshold",
            self.translation_memory_threshold.map(|t| t.to_string()),
        );
        // A JSON array, not comma-joined: an instruction can contain a comma.
        add(
            "custom_instructions",
            (!self.custom_instructions.is_empty())
                .then(|| Value::from(self.custom_instructions.clone()).to_string()),
        );
        add("output_format", self.output_format.clone());
        add(
            "enable_watermark",
            self.enable_watermark.map(|w| w.to_string()),
        );
        for (name, value) in &self.extra {
            fields.retain(|(n, _)| n != name);
            if let Some(value) = form_value(value) {
                fields.push((name.clone(), value));
            }
        }
        fields
    }
}

/// A JSON value as a form field: strings as given, lists comma-joined, `null`
/// as no field.
fn form_value(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => Some(
            items
                .iter()
                .map(|v| form_value(v).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(","),
        ),
        other => Some(other.to_string()),
    }
}

/// The option setters of the document upload builders.
macro_rules! document_option_setters {
    () => {
        /// Set the source language (otherwise DeepL auto-detects). Required
        /// with [`glossary`](Self::glossary) or
        /// [`glossary_ids`](Self::glossary_ids).
        pub fn source_lang(mut self, lang: impl Into<String>) -> Self {
            self.options.source_lang = Some(lang.into());
            self
        }

        /// Set the target-language formality.
        pub fn formality(mut self, formality: impl Into<Formality>) -> Self {
            self.options.formality = Some(formality.into());
            self
        }

        /// Use a glossary, by ID or as a [`MultilingualGlossaryInfo`]. Requires
        /// [`source_lang`](Self::source_lang). Cannot be combined with
        /// [`glossary_ids`](Self::glossary_ids).
        pub fn glossary(mut self, glossary: impl Into<MultilingualGlossaryRef>) -> Self {
            self.options.glossary = Some(glossary.into().0);
            self
        }

        /// Use up to five glossaries, by ID or as [`MultilingualGlossaryInfo`] values. Requires
        /// [`source_lang`](Self::source_lang). Cannot be combined with
        /// [`glossary`](Self::glossary).
        pub fn glossary_ids<G: Into<MultilingualGlossaryRef>>(
            mut self,
            glossaries: impl IntoIterator<Item = G>,
        ) -> Self {
            self.options.glossary_ids = glossaries.into_iter().map(|g| g.into().0).collect();
            self
        }

        /// Apply a style rule list, by ID or as a [`StyleRuleInfo`].
        pub fn style_rule(mut self, style_rule: impl Into<StyleRuleRef>) -> Self {
            self.options.style_rule = Some(style_rule.into().0);
            self
        }

        /// Apply a style profile, by ID.
        pub fn style_profile(mut self, style_profile: impl Into<StyleProfileRef>) -> Self {
            self.options.style_profile = Some(style_profile.into().0);
            self
        }

        /// Use a translation memory, by ID or as a [`TranslationMemoryInfo`].
        pub fn translation_memory(
            mut self,
            translation_memory: impl Into<TranslationMemoryRef>,
        ) -> Self {
            self.options.translation_memory = Some(translation_memory.into().0);
            self
        }

        /// Use up to five translation memories, by ID or as
        /// [`TranslationMemoryInfo`] values. Each segment is compared against
        /// all of them and the best match applies; the order sets no
        /// priority. The API leaves out translation memories it cannot use,
        /// without an error. An empty list is not sent. The API rejects it
        /// together with [`translation_memory`](Self::translation_memory) or
        /// [`style_profile`](Self::style_profile).
        pub fn translation_memory_ids<T: Into<TranslationMemoryRef>>(
            mut self,
            translation_memories: impl IntoIterator<Item = T>,
        ) -> Self {
            self.options.translation_memory_ids = translation_memories
                .into_iter()
                .map(|t| t.into().0)
                .collect();
            self
        }

        /// Minimum match percentage (0–100) for a translation-memory segment
        /// to apply, to every translation memory used. Requires
        /// [`translation_memory`](Self::translation_memory) or a non-empty
        /// [`translation_memory_ids`](Self::translation_memory_ids).
        pub fn translation_memory_threshold(mut self, threshold: u8) -> Self {
            self.options.translation_memory_threshold = Some(threshold);
            self
        }

        /// Up to ten natural-language instructions of at most 300 characters
        /// each that customize the translation, e.g. `"Use a friendly,
        /// diplomatic tone"`. An empty list is not sent. The API rejects them
        /// together with [`style_profile`](Self::style_profile).
        pub fn custom_instructions<I, S>(mut self, instructions: I) -> Self
        where
            I: IntoIterator<Item = S>,
            S: Into<String>,
        {
            self.options.custom_instructions = instructions.into_iter().map(Into::into).collect();
            self
        }

        /// The file name sent with the upload; DeepL reads the format from its
        /// extension. Default: the input path's file name.
        pub fn filename(mut self, filename: impl Into<String>) -> Self {
            self.options.filename = Some(filename.into());
            self
        }

        /// The file extension of the output format, e.g. `docx`.
        pub fn output_format(mut self, format: impl Into<String>) -> Self {
            self.options.output_format = Some(format.into());
            self
        }

        /// Add a watermark to the translated document.
        pub fn enable_watermark(mut self, enable: bool) -> Self {
            self.options.enable_watermark = Some(enable);
            self
        }

        /// Extra multipart fields, added last; a field the SDK also sets is
        /// replaced, and a `null` value removes it. Strings are sent as given,
        /// lists comma-joined, other values as JSON.
        pub fn extra_body_parameters<K: Into<String>>(
            mut self,
            params: impl IntoIterator<Item = (K, Value)>,
        ) -> Self {
            extend_extra(&mut self.options.extra, params);
            self
        }
    };
}

/// A pending document translation from [`DeepLClient::translate_document`]:
/// upload, wait until done, download. Add options with the chainable setters,
/// then call [`send`](TranslateDocument::send).
#[must_use = "a document is only translated when you call .send().await"]
pub struct TranslateDocument {
    client: DeepLClient,
    input: PathBuf,
    output: PathBuf,
    options: DocumentOptions,
    timeout: Option<Duration>,
}

impl TranslateDocument {
    document_option_setters!();

    /// Limit the wait between upload and download. Default: no limit. Zero
    /// checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Translate the document and return its final [`DocumentStatus`].
    ///
    /// Returns [`Error::Argument`] if `input` does not exist. Every other
    /// failure is an [`Error::DocumentTranslation`] wrapping the cause: an
    /// `output` that exists or cannot be created (before any request), the
    /// argument errors of
    /// [`TranslateDocumentUpload::send`], and any failure of the upload, the
    /// wait or the download. Once the document is uploaded, the error carries
    /// its [`DocumentHandle`], so the translation can be resumed with
    /// [`DeepLClient::translate_document_wait_until_done`] and
    /// [`DeepLClient::translate_document_download`]. The output file is
    /// removed on failure.
    pub async fn send(self) -> Result<DocumentStatus, Error> {
        if !tokio::fs::try_exists(&self.input).await.unwrap_or(true) {
            return Err(missing_input(&self.input));
        }
        let wrap = |handle: Option<&DocumentHandle>, source: Error| Error::DocumentTranslation {
            handle: handle.cloned(),
            source: Box::new(source),
        };
        let (output, file) = NewOutput::create(&self.output)
            .await
            .map_err(|e| wrap(None, e))?;
        let mut handle = None;
        let result = async {
            let uploaded = self
                .client
                .upload_document(&self.input, &self.options)
                .await?;
            let handle = handle.insert(uploaded);
            let status = self
                .client
                .wait_until_document_done(handle, self.timeout)
                .await?;
            self.client.download_into(handle, &file).await?;
            Ok(status)
        }
        .await;
        match result {
            Ok(status) => {
                output.keep();
                Ok(status)
            }
            Err(e) => Err(wrap(handle.as_ref(), e)),
        }
    }
}

/// A pending document upload from [`DeepLClient::translate_document_upload`].
/// Add options with the chainable setters, then call
/// [`send`](TranslateDocumentUpload::send).
#[must_use = "a document is only uploaded when you call .send().await"]
pub struct TranslateDocumentUpload {
    client: DeepLClient,
    input: PathBuf,
    options: DocumentOptions,
}

impl TranslateDocumentUpload {
    document_option_setters!();

    /// Upload the document and return its [`DocumentHandle`].
    ///
    /// Retried only on HTTP 429 and on failures before the upload was sent, as
    /// the API bills an accepted upload.
    ///
    /// Returns [`Error::Argument`], without sending a request, if `input` does
    /// not exist, `target_lang` or `source_lang` is empty, both `glossary` and
    /// `glossary_ids` are set or `glossary_ids` has more than five entries,
    /// `glossary` or `glossary_ids` is set without `source_lang`, or
    /// `translation_memory_threshold` is set without `translation_memory` or
    /// a non-empty `translation_memory_ids`, or is above 100. Returns
    /// [`Error::Io`] if `input` cannot be read.
    pub async fn send(self) -> Result<DocumentHandle, Error> {
        self.client
            .upload_document(&self.input, &self.options)
            .await
    }
}

/// A pending wait from [`DeepLClient::translate_document_wait_until_done`].
#[must_use = "nothing is waited for until you call .send().await"]
pub struct TranslateDocumentWaitUntilDone {
    client: DeepLClient,
    handle: DocumentHandle,
    timeout: Option<Duration>,
}

impl TranslateDocumentWaitUntilDone {
    /// Limit the wait. Default: no limit. Zero checks the status once.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Check the status every 5 s until the translation is done, and return
    /// the final [`DocumentStatus`]. A status this crate does not know keeps
    /// the wait going.
    ///
    /// Returns [`Error::Api`] with the API's error message if the translation
    /// fails, and [`Error::Api`] if the timeout expires first. The last wait
    /// is cut so the call never runs past the timeout.
    pub async fn send(self) -> Result<DocumentStatus, Error> {
        self.client
            .wait_until_document_done(&self.handle, self.timeout)
            .await
    }
}

/// Body of the status and result endpoints: just the document key.
#[derive(Serialize)]
struct DocumentKeyBody<'a> {
    document_key: &'a str,
}

/// The library token of the `User-Agent` (`deepl-rust/<version>`).
const USER_AGENT_BASE: &str = concat!("deepl-rust/", env!("CARGO_PKG_VERSION"));

/// Headers a caller cannot replace: they describe the request the SDK sends.
const SDK_OWNED_HEADERS: [&str; 4] = [
    "content-type",
    "content-length",
    "transfer-encoding",
    "host",
];

fn user_agent(send_platform_info: bool, app_info: Option<&(String, String)>) -> String {
    let mut ua = USER_AGENT_BASE.to_string();
    if send_platform_info {
        ua.push_str(&format!(
            " ({} {}) rustc/{}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            env!("DEEPL_RUSTC_VERSION")
        ));
    }
    if let Some((name, version)) = app_info {
        ua.push_str(&format!(" {name}/{version}"));
    }
    ua
}

/// Whether `url` is an absolute `http` or `https` URL with a host.
fn is_http_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
    })
}

/// Builder for [`DeepLClient`]: the client options.
///
/// ```no_run
/// # fn run() -> Result<(), deepl::Error> {
/// use std::time::Duration;
///
/// let client = deepl::DeepLClient::builder("your-key:fx")
///     .headers([("X-Trace", "1")])
///     .max_retries(3)
///     .timeout(Duration::from_secs(30))
///     .app_info("my-app", "1.2.3")
///     .build()?;
/// # let _ = client; Ok(())
/// # }
/// ```
pub struct DeepLClientBuilder {
    auth_key: String,
    server_url: Option<String>,
    headers: Vec<(String, String)>,
    max_retries: u32,
    timeout: Duration,
    proxy: Option<String>,
    send_platform_info: bool,
    app_info: Option<(String, String)>,
    sleeper: Option<Arc<dyn Sleeper>>,
    accept_invalid_certs: bool,
    /// Building a [`DeepLAdminClient`]: the default server ignores `:fx`.
    admin: bool,
}

impl DeepLClientBuilder {
    fn new(auth_key: impl Into<String>) -> Self {
        Self {
            auth_key: auth_key.into(),
            server_url: None,
            headers: Vec::new(),
            max_retries: DEFAULT_MAX_RETRIES,
            timeout: DEFAULT_TIMEOUT,
            proxy: None,
            send_platform_info: true,
            app_info: None,
            sleeper: None,
            accept_invalid_certs: false,
            admin: false,
        }
    }

    /// The API base URL, an absolute `http` or `https` URL; a path prefix in it
    /// is kept. Default: `https://api-free.deepl.com` for a key ending in
    /// `:fx`, else `https://api.deepl.com`.
    pub fn server_url(mut self, url: impl Into<String>) -> Self {
        self.server_url = Some(url.into());
        self
    }

    /// Extra HTTP headers sent with every request. A header with the name of
    /// one the client sets replaces it (case-insensitive), `Authorization` and
    /// `User-Agent` included; `Content-Type`, `Content-Length`,
    /// `Transfer-Encoding` and `Host` keep the client's value.
    pub fn headers<K: Into<String>, V: Into<String>>(
        mut self,
        headers: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        self.headers
            .extend(headers.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// Number of retries after the first attempt (default 5, so up to 6
    /// attempts).
    pub fn max_retries(mut self, max_retries: u32) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// Timeout of each attempt (default 10 s). An attempt may run longer if
    /// the retry backoff for it is longer.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Route requests through an `http` or `https` proxy URL.
    pub fn proxy(mut self, url: impl Into<String>) -> Self {
        self.proxy = Some(url.into());
        self
    }

    /// Whether the `User-Agent` includes the OS, architecture and compiler
    /// version (default `true`).
    pub fn send_platform_info(mut self, send: bool) -> Self {
        self.send_platform_info = send;
        self
    }

    /// Identify your application in the `User-Agent` as `<name>/<version>`.
    pub fn app_info(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.app_info = Some((name.into(), version.into()));
        self
    }

    /// Inject a custom [`Sleeper`] for retry and polling waits (default:
    /// [`TokioSleeper`]). Tests use this to observe waits without waiting.
    pub fn sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = Some(sleeper);
        self
    }

    /// Disable TLS certificate verification. **Dangerous**: only for testing
    /// against a server with a self-signed certificate, never in production.
    pub fn danger_accept_invalid_certs(mut self, accept: bool) -> Self {
        self.accept_invalid_certs = accept;
        self
    }

    /// Build the client.
    ///
    /// Returns [`Error::Argument`] for an empty auth key, a `server_url` or
    /// `proxy` that is not an absolute `http`/`https` URL with a host, or an
    /// invalid header name or value.
    pub fn build(mut self) -> Result<DeepLClient, Error> {
        let key_name = if self.admin { "admin_key" } else { "auth_key" };
        let auth_key = AuthKey::new(&self.auth_key)
            .ok_or_else(|| Error::argument(format!("{key_name} must not be empty")))?;
        let base_url = match self.server_url.take() {
            Some(url) if is_http_url(&url) => url.trim_end_matches('/').to_string(),
            // The value is left out of the message: it may contain credentials.
            Some(_) => {
                return Err(Error::argument(
                    "server_url must be an absolute http or https URL with a host".to_string(),
                ))
            }
            None if auth_key.is_free() && !self.admin => FREE_API_URL.to_string(),
            None => PRO_API_URL.to_string(),
        };

        let mut headers = HeaderMap::new();
        let mut auth = HeaderValue::from_str(&auth_key.header_value())
            .map_err(|_| Error::argument(format!("{key_name} contains invalid characters")))?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
        let ua = user_agent(self.send_platform_info, self.app_info.as_ref());
        headers.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_str(&ua)
                .map_err(|_| Error::argument("app_info contains invalid characters".to_string()))?,
        );
        for (name, value) in &self.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| Error::argument(format!("invalid header name: {name:?}")))?;
            if SDK_OWNED_HEADERS.contains(&name.as_str()) {
                continue;
            }
            let value = HeaderValue::from_str(value).map_err(|_| {
                Error::argument(format!("invalid value for header {}", name.as_str()))
            })?;
            headers.insert(name, value);
        }

        // Pre-signed storage URLs get the effective User-Agent and nothing else.
        let mut storage_headers = HeaderMap::new();
        if let Some(ua) = headers.get(reqwest::header::USER_AGENT) {
            storage_headers.insert(reqwest::header::USER_AGENT, ua.clone());
        }
        let http = self.http_client(headers)?;
        let storage = self.http_client(storage_headers)?;

        Ok(DeepLClient {
            http,
            storage,
            base_url: base_url.into(),
            sleeper: self.sleeper.unwrap_or_else(|| Arc::new(TokioSleeper)),
            retry: RetrySettings {
                max_retries: self.max_retries,
                timeout: self.timeout,
            },
        })
    }

    fn http_client(&self, headers: HeaderMap) -> Result<reqwest::Client, Error> {
        let mut http = reqwest::Client::builder()
            .default_headers(headers)
            // The attempt timer in the retry loop bounds connection setup too.
            .connector_layer(retry::PhaseLayer);
        if let Some(url) = &self.proxy {
            let invalid = || {
                Error::argument(
                    "proxy must be an absolute http or https URL with a host".to_string(),
                )
            };
            if !is_http_url(url) {
                return Err(invalid());
            }
            http = http.proxy(reqwest::Proxy::all(url.as_str()).map_err(|_| invalid())?);
        }
        // reqwest has this method only when a TLS backend is compiled in.
        #[cfg(any(feature = "rustls", feature = "native-tls"))]
        if self.accept_invalid_certs {
            http = http.danger_accept_invalid_certs(true);
        }
        http.build()
            .map_err(|e| Error::argument(retry::chain_message(&e.without_url())))
    }
}

// After the macros above, which it uses.
mod admin;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_does_not_show_the_auth_key() {
        let client = DeepLClient::builder("super-secret:fx")
            .server_url("http://localhost")
            .build()
            .unwrap();
        assert!(!format!("{client:?}").contains("super-secret"));
    }

    #[test]
    fn user_agent_has_platform_info_and_app_info() {
        let ua = user_agent(true, Some(&("my-app".to_string(), "1.2.3".to_string())));
        let expected = format!(
            "deepl-rust/{} ({} {}) rustc/{} my-app/1.2.3",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            env!("DEEPL_RUSTC_VERSION")
        );
        assert_eq!(ua, expected);
        assert_eq!(
            user_agent(false, None),
            concat!("deepl-rust/", env!("CARGO_PKG_VERSION"))
        );
    }
}
