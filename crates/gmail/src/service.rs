//! The other services of Google (the calendar, contacts) over the same transport as Gmail's: tokens and
//! their renewal, the budget, throttling, retries and the errors are those of [`GmailClient`]. Only the
//! addresses and what they mean belong to the crate that uses it (`crates/google`).

use std::fmt;

use reqwest::Method;
use reqwest::header::{HeaderValue, IF_MATCH};
use serde_json::Value;
use url::Url;

use crate::client::{Call, GmailClient, GmailConfig, Repeat};
use crate::endpoint;
use crate::error::GmailError;
use crate::tokens::AccessTokens;

pub use crate::text::{identifier, one_line};

/// One service of Google for one account. Clones share everything, as those of [`GmailClient`] do.
pub struct GoogleService<T> {
    client: GmailClient<T>,
    base: Url,
}

impl<T> Clone for GoogleService<T> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            base: self.base.clone(),
        }
    }
}

impl<T> fmt::Debug for GoogleService<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleService")
            .field("base", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

/// One request to a service. `Debug` shows no address: it holds ids and search words.
#[must_use]
pub struct ServiceRequest {
    call: Call,
}

impl fmt::Debug for ServiceRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceRequest").finish_non_exhaustive()
    }
}

impl ServiceRequest {
    /// One more parameter of the query.
    pub fn query(mut self, name: &str, value: &str) -> Self {
        self.call.url.query_pairs_mut().append_pair(name, value);
        self
    }

    /// The body.
    pub fn body(self, body: &Value) -> Self {
        Self {
            call: self.call.json(body),
        }
    }

    /// What it costs, in the quota units of the service (one at first).
    pub fn units(mut self, units: u32) -> Self {
        self.call.units = units;
        self
    }

    /// Only when the thing is still of this version (`If-Match`); otherwise the answer is `412`.
    ///
    /// # Errors
    ///
    /// [`GmailError::InvalidInput`] for a version no header can carry.
    pub fn if_version(self, etag: &str) -> Result<Self, GmailError> {
        let value = HeaderValue::from_str(etag)
            .map_err(|_| GmailError::InvalidInput("a version that is none"))?;
        Ok(Self {
            call: self.call.header(IF_MATCH.as_str(), value),
        })
    }

    /// Doing it twice may do it twice, or undo what somebody did in between: it is sent again only
    /// after an answer that says that nothing was done, and in doubt ends in
    /// [`GmailError::OutcomeUnknown`].
    pub fn never_twice(mut self) -> Self {
        self.call.repeat = Repeat::Never;
        self
    }
}

impl<T> GoogleService<T> {
    /// The same service for work nobody waits for ([`GmailClient::in_background`]).
    #[must_use]
    pub fn in_background(&self) -> Self {
        Self {
            client: self.client.in_background(),
            base: self.base.clone(),
        }
    }
}

impl<T: AccessTokens> GoogleService<T> {
    /// The service at `base`, reached as `config` says; the endpoint of `config` is not used.
    ///
    /// # Errors
    ///
    /// [`GmailError::InvalidEndpoint`] for an address that is not `https` (or, in tests, not on this
    /// computer), [`GmailError::HttpClient`] when the HTTP client cannot be set up.
    pub fn new(base: Url, config: GmailConfig, tokens: T) -> Result<Self, GmailError> {
        let endpoint = crate::GmailEndpoint::at(base.clone())?;
        let base = endpoint::checked_base(base, cfg!(feature = "test-endpoints"))
            .map_err(GmailError::InvalidEndpoint)?;
        Ok(Self {
            client: GmailClient::new(config.with_endpoint(endpoint), tokens)?,
            base,
        })
    }

    /// A request of `method` for what `segments` name under the service's address. Each segment is
    /// percent-encoded, but for a colon: Google's custom methods have one (`people:createContact`).
    /// It may be repeated ([`ServiceRequest::never_twice`]).
    pub fn request<'a>(
        &self,
        method: Method,
        segments: impl IntoIterator<Item = &'a str>,
    ) -> ServiceRequest {
        let url = endpoint::under(&self.base, segments);
        ServiceRequest {
            call: Call::new(method, url, Repeat::Harmless, 1),
        }
    }

    /// Sends a request and gives its answer.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn json(&self, request: &ServiceRequest) -> Result<Value, GmailError> {
        self.client
            .json(&request.call)
            .await
            .map(|answer| answer.value)
    }

    /// Sends a request whose answer says nothing but that it was done.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn done(&self, request: &ServiceRequest) -> Result<(), GmailError> {
        self.client.done(&request.call).await
    }
}
