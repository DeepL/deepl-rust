//! The Admin API client: developer keys and usage analytics.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{extend_extra, DeepLClient, DeepLClientBuilder};
use crate::error::Error;
use crate::retry::{RetryClass, Sleeper};
use crate::types::{
    AdminDate, AdminUsageGroupBy, AdminUsageReport, AdminUsageReportWire,
    CustomTagUsageAggregateBy, CustomTagUsageReport, CustomTagUsageReportWire, DeveloperKey,
    DeveloperKeyRef, DeveloperKeyUsageLimitsUpdate, LanguagePairUsageGroupBy,
    LanguagePairUsageReport, LanguagePairUsageReportWire,
};

/// Async client for the DeepL Admin API: manage the developer keys of your
/// organization and read its usage analytics. It needs an admin key, which
/// cannot translate. Cheap to clone (shares the underlying connection pool).
///
/// ```no_run
/// # async fn run() -> Result<(), deepl::Error> {
/// let admin = deepl::DeepLAdminClient::new("your-admin-key")?;
/// let key = admin.create_developer_key().label("Production").send().await?;
/// println!("{}", key.key_id);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct DeepLAdminClient {
    inner: DeepLClient,
}

impl fmt::Debug for DeepLAdminClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeepLAdminClient")
            .field("base_url", &self.inner.base_url)
            .finish_non_exhaustive()
    }
}

impl DeepLAdminClient {
    /// Construct an admin client with default options, for
    /// `https://api.deepl.com`.
    ///
    /// Returns [`Error::Argument`] if the key is empty after trimming.
    pub fn new(admin_key: impl Into<String>) -> Result<Self, Error> {
        Self::builder(admin_key).build()
    }

    /// Start a [`DeepLAdminClientBuilder`] to set client options.
    pub fn builder(admin_key: impl Into<String>) -> DeepLAdminClientBuilder {
        let mut builder = DeepLClientBuilder::new(admin_key);
        builder.admin = true;
        DeepLAdminClientBuilder(builder)
    }

    /// Create a developer key. Chain [`CreateDeveloperKey::label`] and finish
    /// with [`CreateDeveloperKey::send`]. Without a label the API names the
    /// key "DeepL API Key". The request is retried only when it was not sent,
    /// so a retry never creates a second key.
    pub fn create_developer_key(&self) -> CreateDeveloperKey<'_> {
        CreateDeveloperKey {
            client: self,
            body: CreateDeveloperKeyBody::default(),
            extra: Map::new(),
        }
    }

    /// List every developer key of the organization, deactivated ones
    /// included.
    pub async fn list_developer_keys(&self) -> Result<Vec<DeveloperKey>, Error> {
        self.inner.get_json("/v2/admin/developer-keys", &[]).await
    }

    /// Deactivate a developer key, by key ID or as a [`DeveloperKey`].
    /// Deactivation is permanent. Finish with [`DeactivateDeveloperKey::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the key
    /// ID is empty.
    pub fn deactivate_developer_key(
        &self,
        key: impl Into<DeveloperKeyRef>,
    ) -> DeactivateDeveloperKey<'_> {
        DeactivateDeveloperKey {
            client: self,
            key: key.into(),
            extra: Map::new(),
        }
    }

    /// Change the label of a developer key, by key ID or as a
    /// [`DeveloperKey`]. Finish with [`RenameDeveloperKey::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the key
    /// ID is empty.
    pub fn rename_developer_key(
        &self,
        key: impl Into<DeveloperKeyRef>,
        label: impl Into<String>,
    ) -> RenameDeveloperKey<'_> {
        RenameDeveloperKey {
            client: self,
            key: key.into(),
            label: label.into(),
            extra: Map::new(),
        }
    }

    /// Change the usage limits of a developer key, by key ID or as a
    /// [`DeveloperKey`]. Only the limits set in `limits` are sent; the others
    /// keep their value. Finish with [`SetDeveloperKeyUsageLimits::send`].
    ///
    /// `send` returns [`Error::Argument`] without sending a request if the key
    /// ID is empty.
    ///
    /// ```no_run
    /// # async fn run(admin: deepl::DeepLAdminClient, key: deepl::DeveloperKey) -> Result<(), deepl::Error> {
    /// use deepl::DeveloperKeyUsageLimitsUpdate;
    ///
    /// let limits = DeveloperKeyUsageLimitsUpdate::new()
    ///     .characters(Some(5000))
    ///     .speech_to_text_milliseconds(None); // unlimited
    /// let key = admin.set_developer_key_usage_limits(&key, limits).send().await?;
    /// # let _ = key; Ok(())
    /// # }
    /// ```
    pub fn set_developer_key_usage_limits(
        &self,
        key: impl Into<DeveloperKeyRef>,
        limits: DeveloperKeyUsageLimitsUpdate,
    ) -> SetDeveloperKeyUsageLimits<'_> {
        SetDeveloperKeyUsageLimits {
            client: self,
            key: key.into(),
            limits,
            extra: Map::new(),
        }
    }

    /// Begin a usage report of the organization from `start_date` to
    /// `end_date`, both UTC days included. Chain
    /// [`GetUsageAnalytics::group_by`] and finish with
    /// [`GetUsageAnalytics::send`].
    ///
    /// The dates take a [`chrono::NaiveDate`], a [`chrono::DateTime`] (sent as
    /// its UTC date, so local midnight in UTC+2 `2026-10-20T00:00+02:00` is
    /// sent as `2026-10-19`) or a `YYYY-MM-DD` string. `send` returns
    /// [`Error::Argument`] without sending a request if a string is not a valid
    /// `YYYY-MM-DD` date.
    ///
    /// ```no_run
    /// # async fn run(admin: deepl::DeepLAdminClient) -> Result<(), deepl::Error> {
    /// use deepl::AdminUsageGroupBy;
    ///
    /// let report = admin
    ///     .get_usage_analytics("2026-10-01", "2026-10-31")
    ///     .group_by(AdminUsageGroupBy::Key)
    ///     .send()
    ///     .await?;
    /// for usage in &report.key_usages {
    ///     println!("{}: {}", usage.api_key, usage.usage.total_characters);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn get_usage_analytics(
        &self,
        start_date: impl Into<AdminDate>,
        end_date: impl Into<AdminDate>,
    ) -> GetUsageAnalytics<'_> {
        GetUsageAnalytics {
            client: self,
            dates: DateRange::new(start_date, end_date),
            group_by: None,
        }
    }

    /// Begin a report of the usage per custom tag from `start_date` to
    /// `end_date`, both UTC days included. Chain
    /// [`GetCustomTagUsageAnalytics::aggregate_by`] and
    /// [`GetCustomTagUsageAnalytics::page`] and finish with
    /// [`GetCustomTagUsageAnalytics::send`]. The report is paginated: pass its
    /// `next_page` as `page` to get the following page.
    ///
    /// Dates as for [`get_usage_analytics`](Self::get_usage_analytics).
    pub fn get_custom_tag_usage_analytics(
        &self,
        start_date: impl Into<AdminDate>,
        end_date: impl Into<AdminDate>,
    ) -> GetCustomTagUsageAnalytics<'_> {
        GetCustomTagUsageAnalytics {
            client: self,
            dates: DateRange::new(start_date, end_date),
            aggregate_by: None,
            page: None,
        }
    }

    /// Begin a report of the usage per language pair from `start_date` to
    /// `end_date`, both UTC days included. Chain
    /// [`GetLanguagePairUsageAnalytics::group_by`],
    /// [`GetLanguagePairUsageAnalytics::aggregate_by`] and
    /// [`GetLanguagePairUsageAnalytics::page`] and finish with
    /// [`GetLanguagePairUsageAnalytics::send`]. The report is paginated: pass
    /// its `next_page` as `page` to get the following page. Accounts without
    /// language pair data get an empty report.
    ///
    /// Dates as for [`get_usage_analytics`](Self::get_usage_analytics).
    pub fn get_language_pair_usage_analytics(
        &self,
        start_date: impl Into<AdminDate>,
        end_date: impl Into<AdminDate>,
    ) -> GetLanguagePairUsageAnalytics<'_> {
        GetLanguagePairUsageAnalytics {
            client: self,
            dates: DateRange::new(start_date, end_date),
            group_by: None,
            aggregate_by: None,
            page: None,
        }
    }

    async fn put_developer_key<B: Serialize>(
        &self,
        action: &str,
        body: &B,
        extra: &Map<String, Value>,
    ) -> Result<DeveloperKey, Error> {
        let path = format!("/v2/admin/developer-keys/{action}");
        self.inner
            .send_with_extra(Method::PUT, &path, body, extra, RetryClass::Full)
            .await
    }
}

/// The key ID sent as `key_id`; an empty one is an argument error.
fn key_id(key: &DeveloperKeyRef) -> Result<&str, Error> {
    if key.0.is_empty() {
        return Err(Error::argument("key must not be empty".to_string()));
    }
    Ok(&key.0)
}

/// The `start_date` and `end_date` query parameters.
struct DateRange {
    start_date: AdminDate,
    end_date: AdminDate,
}

impl DateRange {
    fn new(start_date: impl Into<AdminDate>, end_date: impl Into<AdminDate>) -> Self {
        Self {
            start_date: start_date.into(),
            end_date: end_date.into(),
        }
    }

    fn query(&self) -> Result<Vec<(&'static str, String)>, Error> {
        Ok(vec![
            ("start_date", self.start_date.to_wire("start_date")?),
            ("end_date", self.end_date.to_wire("end_date")?),
        ])
    }
}

/// Send a report request with the date range and the parameters that are set.
async fn get_report<T: serde::de::DeserializeOwned>(
    client: &DeepLAdminClient,
    path: &str,
    dates: &DateRange,
    params: &[(&'static str, Option<String>)],
) -> Result<T, Error> {
    let mut query = dates.query()?;
    query.extend(
        params
            .iter()
            .filter_map(|(k, v)| v.as_ref().map(|v| (*k, v.clone()))),
    );
    let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
    client.inner.get_json(path, &query).await
}

/// A pending request from [`DeepLAdminClient::get_usage_analytics`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct GetUsageAnalytics<'a> {
    client: &'a DeepLAdminClient,
    dates: DateRange,
    group_by: Option<AdminUsageGroupBy>,
}

impl GetUsageAnalytics<'_> {
    /// Split the usage per key or per key and day; a member or any string.
    pub fn group_by(mut self, group_by: impl Into<AdminUsageGroupBy>) -> Self {
        self.group_by = Some(group_by.into());
        self
    }

    /// Check the dates, then fetch the report.
    pub async fn send(self) -> Result<AdminUsageReport, Error> {
        let group_by = self.group_by.map(|g| g.as_str().to_string());
        let wire: AdminUsageReportWire = get_report(
            self.client,
            "/v2/admin/analytics",
            &self.dates,
            &[("group_by", group_by)],
        )
        .await?;
        Ok(wire.usage_report)
    }
}

/// A pending request from [`DeepLAdminClient::get_custom_tag_usage_analytics`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct GetCustomTagUsageAnalytics<'a> {
    client: &'a DeepLAdminClient,
    dates: DateRange,
    aggregate_by: Option<CustomTagUsageAggregateBy>,
    page: Option<u32>,
}

impl GetCustomTagUsageAnalytics<'_> {
    /// Aggregate over the whole range or per day; a member or any string.
    pub fn aggregate_by(mut self, aggregate_by: impl Into<CustomTagUsageAggregateBy>) -> Self {
        self.aggregate_by = Some(aggregate_by.into());
        self
    }

    /// The page to fetch, from the `next_page` of a previous report.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// Check the dates, then fetch the page.
    pub async fn send(self) -> Result<CustomTagUsageReport, Error> {
        let wire: CustomTagUsageReportWire = get_report(
            self.client,
            "/v2/admin/analytics/custom-tags",
            &self.dates,
            &[
                ("aggregate_by", self.aggregate_by.map(|a| a.to_string())),
                ("page", self.page.map(|p| p.to_string())),
            ],
        )
        .await?;
        Ok(wire.custom_tag_usage_report)
    }
}

/// A pending request from
/// [`DeepLAdminClient::get_language_pair_usage_analytics`].
#[must_use = "nothing is sent until you call .send().await"]
pub struct GetLanguagePairUsageAnalytics<'a> {
    client: &'a DeepLAdminClient,
    dates: DateRange,
    group_by: Option<LanguagePairUsageGroupBy>,
    aggregate_by: Option<CustomTagUsageAggregateBy>,
    page: Option<u32>,
}

impl GetLanguagePairUsageAnalytics<'_> {
    /// Split the usage per key; a member or any string.
    pub fn group_by(mut self, group_by: impl Into<LanguagePairUsageGroupBy>) -> Self {
        self.group_by = Some(group_by.into());
        self
    }

    /// Aggregate over the whole range or per day; a member or any string.
    pub fn aggregate_by(mut self, aggregate_by: impl Into<CustomTagUsageAggregateBy>) -> Self {
        self.aggregate_by = Some(aggregate_by.into());
        self
    }

    /// The page to fetch, from the `next_page` of a previous report.
    pub fn page(mut self, page: u32) -> Self {
        self.page = Some(page);
        self
    }

    /// Check the dates, then fetch the page.
    pub async fn send(self) -> Result<LanguagePairUsageReport, Error> {
        let wire: LanguagePairUsageReportWire = get_report(
            self.client,
            "/v2/admin/analytics/language-pairs",
            &self.dates,
            &[
                ("group_by", self.group_by.map(|g| g.to_string())),
                ("aggregate_by", self.aggregate_by.map(|a| a.to_string())),
                ("page", self.page.map(|p| p.to_string())),
            ],
        )
        .await?;
        Ok(wire.language_pair_usage_report)
    }
}

#[derive(Serialize, Default)]
struct CreateDeveloperKeyBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

/// A pending request from [`DeepLAdminClient::create_developer_key`].
#[must_use = "a developer key is only created when you call .send().await"]
pub struct CreateDeveloperKey<'a> {
    client: &'a DeepLAdminClient,
    body: CreateDeveloperKeyBody,
    extra: Map<String, Value>,
}

impl CreateDeveloperKey<'_> {
    /// The key's label.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.body.label = Some(label.into());
        self
    }

    extra_body_parameters_setter!();

    /// Create the developer key.
    pub async fn send(self) -> Result<DeveloperKey, Error> {
        self.client
            .inner
            .send_with_extra(
                Method::POST,
                "/v2/admin/developer-keys",
                &self.body,
                &self.extra,
                RetryClass::Create,
            )
            .await
    }
}

#[derive(Serialize)]
struct KeyIdBody<'a> {
    key_id: &'a str,
}

/// A pending request from [`DeepLAdminClient::deactivate_developer_key`].
#[must_use = "a developer key is only deactivated when you call .send().await"]
pub struct DeactivateDeveloperKey<'a> {
    client: &'a DeepLAdminClient,
    key: DeveloperKeyRef,
    extra: Map<String, Value>,
}

impl DeactivateDeveloperKey<'_> {
    extra_body_parameters_setter!();

    /// Check the key ID, then deactivate the key.
    pub async fn send(self) -> Result<DeveloperKey, Error> {
        let body = KeyIdBody {
            key_id: key_id(&self.key)?,
        };
        self.client
            .put_developer_key("deactivate", &body, &self.extra)
            .await
    }
}

#[derive(Serialize)]
struct RenameBody<'a> {
    key_id: &'a str,
    label: &'a str,
}

/// A pending request from [`DeepLAdminClient::rename_developer_key`].
#[must_use = "a developer key is only renamed when you call .send().await"]
pub struct RenameDeveloperKey<'a> {
    client: &'a DeepLAdminClient,
    key: DeveloperKeyRef,
    label: String,
    extra: Map<String, Value>,
}

impl RenameDeveloperKey<'_> {
    extra_body_parameters_setter!();

    /// Check the key ID, then rename the key.
    pub async fn send(self) -> Result<DeveloperKey, Error> {
        let body = RenameBody {
            key_id: key_id(&self.key)?,
            label: &self.label,
        };
        self.client
            .put_developer_key("label", &body, &self.extra)
            .await
    }
}

#[derive(Serialize)]
struct LimitsBody<'a> {
    key_id: &'a str,
    #[serde(flatten)]
    limits: &'a DeveloperKeyUsageLimitsUpdate,
}

/// A pending request from [`DeepLAdminClient::set_developer_key_usage_limits`].
#[must_use = "the usage limits are only changed when you call .send().await"]
pub struct SetDeveloperKeyUsageLimits<'a> {
    client: &'a DeepLAdminClient,
    key: DeveloperKeyRef,
    limits: DeveloperKeyUsageLimitsUpdate,
    extra: Map<String, Value>,
}

impl SetDeveloperKeyUsageLimits<'_> {
    extra_body_parameters_setter!();

    /// Check the key ID, then change the limits.
    pub async fn send(self) -> Result<DeveloperKey, Error> {
        let body = LimitsBody {
            key_id: key_id(&self.key)?,
            limits: &self.limits,
        };
        self.client
            .put_developer_key("limits", &body, &self.extra)
            .await
    }
}

/// Builder for [`DeepLAdminClient`]: the same options as
/// [`DeepLClientBuilder`], except that the default server is always
/// `https://api.deepl.com`.
///
/// ```no_run
/// # fn run() -> Result<(), deepl::Error> {
/// let admin = deepl::DeepLAdminClient::builder("your-admin-key")
///     .max_retries(3)
///     .app_info("my-app", "1.2.3")
///     .build()?;
/// # let _ = admin; Ok(())
/// # }
/// ```
pub struct DeepLAdminClientBuilder(DeepLClientBuilder);

impl DeepLAdminClientBuilder {
    /// The API base URL, an absolute `http` or `https` URL; a path prefix in it
    /// is kept. Default: `https://api.deepl.com`.
    pub fn server_url(self, url: impl Into<String>) -> Self {
        Self(self.0.server_url(url))
    }

    /// Extra HTTP headers sent with every request; see
    /// [`DeepLClientBuilder::headers`].
    pub fn headers<K: Into<String>, V: Into<String>>(
        self,
        headers: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self(self.0.headers(headers))
    }

    /// Number of retries after the first attempt (default 5).
    pub fn max_retries(self, max_retries: u32) -> Self {
        Self(self.0.max_retries(max_retries))
    }

    /// Timeout of each attempt (default 10 s).
    pub fn timeout(self, timeout: Duration) -> Self {
        Self(self.0.timeout(timeout))
    }

    /// Route requests through an `http` or `https` proxy URL.
    pub fn proxy(self, url: impl Into<String>) -> Self {
        Self(self.0.proxy(url))
    }

    /// Whether the `User-Agent` includes the OS, architecture and compiler
    /// version (default `true`).
    pub fn send_platform_info(self, send: bool) -> Self {
        Self(self.0.send_platform_info(send))
    }

    /// Identify your application in the `User-Agent` as `<name>/<version>`.
    pub fn app_info(self, name: impl Into<String>, version: impl Into<String>) -> Self {
        Self(self.0.app_info(name, version))
    }

    /// Inject a custom [`Sleeper`] for retry waits; see
    /// [`DeepLClientBuilder::sleeper`].
    pub fn sleeper(self, sleeper: Arc<dyn Sleeper>) -> Self {
        Self(self.0.sleeper(sleeper))
    }

    /// Disable TLS certificate verification. **Dangerous**: only for testing
    /// against a server with a self-signed certificate, never in production.
    pub fn danger_accept_invalid_certs(self, accept: bool) -> Self {
        Self(self.0.danger_accept_invalid_certs(accept))
    }

    /// Build the admin client.
    ///
    /// Returns [`Error::Argument`] for an empty admin key, a `server_url` or
    /// `proxy` that is not an absolute `http`/`https` URL with a host, or an
    /// invalid header name or value.
    pub fn build(self) -> Result<DeepLAdminClient, Error> {
        Ok(DeepLAdminClient {
            inner: self.0.build()?,
        })
    }
}
