//! Explicit, credential-free discovery of the site for one login attempt.
use reqwest::{Client, Url};
use serde::Deserialize;
use std::time::Duration;

const MAX_RESPONSE: usize = 4096;
// ISO 3166-1 alpha-2 assigned country codes. Unknown/reserved codes are not a region.
const COUNTRIES: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NanoDocSite {
    Domestic,
    International,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NanoDocLoginMethod {
    Wechat,
    Google,
}

/// A suggestion for this attempt only; it contains no account, key or deployment URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSelection {
    country_code: String,
}

impl LoginSelection {
    /// Validated, uppercase ISO 3166-1 alpha-2 code returned by the lookup.
    pub fn country_code(&self) -> &str {
        &self.country_code
    }

    pub fn site(&self) -> NanoDocSite {
        if self.country_code == "CN" { NanoDocSite::Domestic } else { NanoDocSite::International }
    }

    pub fn login_method(&self) -> NanoDocLoginMethod {
        match self.site() {
            NanoDocSite::Domestic => NanoDocLoginMethod::Wechat,
            NanoDocSite::International => NanoDocLoginMethod::Google,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RegionLookupError {
    #[error("invalid IP region configuration: {0}")]
    Configuration(&'static str),
    #[error("IP region lookup timed out; retry or check the network and proxy")]
    Timeout,
    #[error("IP region request failed; check the network and proxy")]
    Request(#[source] reqwest::Error),
    #[error("IP region service returned HTTP {0}")]
    Http(reqwest::StatusCode),
    #[error("IP region service must return JSON with a valid ISO country field")]
    InvalidResponse,
    #[error("IP region response exceeds 4 KiB")]
    ResponseTooLarge,
    #[error("IP region runtime could not start")]
    Runtime(#[source] std::io::Error),
}

impl From<reqwest::Error> for RegionLookupError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() { Self::Timeout } else { Self::Request(error.without_url()) }
    }
}

/// Independent transport: never shares the parser's Authorization or login cookies.
/// Construction does no network I/O. Each explicit lookup queries the current egress IP anew,
/// rereading system proxy settings without reusing an earlier connection, and returns an error
/// rather than a fallback site.
#[derive(Clone)]
pub struct IpRegionClient {
    endpoint: Url,
    timeout: Duration,
    loopback: bool,
}

impl IpRegionClient {
    pub const DEFAULT_ENDPOINT: &'static str = match option_env!("NANODOC_BUILD_REGION_ENDPOINT") {
        Some(endpoint) => {
            assert!(!endpoint.is_empty(), "NANODOC_BUILD_REGION_ENDPOINT must be non-empty");
            endpoint
        }
        None => "https://api.country.is/",
    };
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

    pub fn new() -> Result<Self, RegionLookupError> {
        Self::with_endpoint(Self::DEFAULT_ENDPOINT, Self::DEFAULT_TIMEOUT)
    }

    /// A country.is-compatible JSON endpoint. HTTPS is required except on loopback.
    /// The positive timeout (at most 60 seconds) covers both headers and response body.
    pub fn with_endpoint(endpoint: &str, timeout: Duration) -> Result<Self, RegionLookupError> {
        if timeout.is_zero() || timeout > Duration::from_secs(60) {
            return Err(RegionLookupError::Configuration("timeout must be greater than zero and at most 60 seconds"));
        }
        if endpoint.len() > 2048 || endpoint.chars().any(char::is_control) {
            return Err(RegionLookupError::Configuration("invalid service URL"));
        }
        let endpoint = Url::parse(endpoint).map_err(|_| RegionLookupError::Configuration("invalid service URL"))?;
        let loopback = endpoint.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        });
        if endpoint.host_str().is_none() || (endpoint.scheme() != "https" && !(endpoint.scheme() == "http" && loopback)) {
            return Err(RegionLookupError::Configuration("use HTTPS (HTTP is allowed only on loopback)"));
        }
        if !endpoint.username().is_empty() || endpoint.password().is_some() || endpoint.query().is_some() || endpoint.fragment().is_some() {
            return Err(RegionLookupError::Configuration("service URL must not contain credentials, a query or a fragment"));
        }
        Ok(Self { endpoint, timeout, loopback })
    }

    pub async fn lookup(&self) -> Result<LoginSelection, RegionLookupError> {
        // Reqwest snapshots proxy settings when built. One transport per attempt also prevents
        // an old pooled connection from keeping a previous egress route after a network change.
        let builder = Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(self.timeout).timeout(self.timeout);
        let http = if self.loopback { builder.no_proxy() } else { builder }.build()?;
        let mut response = http.get(self.endpoint.clone()).header(reqwest::header::ACCEPT, "application/json").send().await?;
        if !response.status().is_success() {
            return Err(RegionLookupError::Http(response.status()));
        }
        if response.content_length().is_some_and(|length| length > MAX_RESPONSE as u64) {
            return Err(RegionLookupError::ResponseTooLarge);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > MAX_RESPONSE.saturating_sub(bytes.len()) {
                return Err(RegionLookupError::ResponseTooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        #[derive(Deserialize)]
        struct Region {
            country: String,
        }
        let region: Region = serde_json::from_slice(&bytes).map_err(|_| RegionLookupError::InvalidResponse)?;
        let country_code = region.country.trim().to_ascii_uppercase();
        if !COUNTRIES.split_ascii_whitespace().any(|country| country == country_code) {
            return Err(RegionLookupError::InvalidResponse);
        }
        Ok(LoginSelection { country_code })
    }

    /// Native callers should run this on a worker thread, outside an async runtime.
    pub fn lookup_blocking(&self) -> Result<LoginSelection, RegionLookupError> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(RegionLookupError::Configuration("use lookup().await inside an async runtime"));
        }
        tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(RegionLookupError::Runtime)?.block_on(self.lookup())
    }
}
