//! The two clients, and what both do: requests, and lists that come in pages.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use my_mail_gmail::service::{GoogleService, ServiceRequest};
use my_mail_gmail::{AccessTokens, GmailConfig, QuotaBudget, RetryPolicy};
use serde_json::{Map, Value};
use tokio::sync::Mutex;
use url::Url;

use crate::error::{GoogleError, Service};

/// The most pages of one list. A page may be nearly empty, and an account has at most a few hundred full ones.
const MAX_PAGES: usize = 10_000;

/// Where a service is and how it is reached.
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    base: Url,
    transport: GmailConfig,
}

impl ServiceConfig {
    fn new(base: &str, budget: QuotaBudget, at_once: usize) -> Self {
        Self {
            base: Url::parse(base).unwrap_or_else(|_| unreachable!("a valid constant URL")),
            transport: GmailConfig::default()
                .with_budget(budget)
                .with_max_concurrent_requests(at_once),
        }
    }

    /// The Calendar API. "Per minute per project per user: 600"
    /// (<https://developers.google.com/workspace/calendar/api/guides/quota>), a hundred of them kept for what
    /// the user does.
    #[must_use]
    pub fn calendar() -> Self {
        let budget = QuotaBudget::new(600, 100);
        Self::new("https://www.googleapis.com/calendar/v3/", budget, 4)
    }

    /// The People API. Google's pages name kinds of quota but no numbers (they stand in the console of the
    /// project): two requests a second and two at once are our own caution.
    #[must_use]
    pub fn contacts() -> Self {
        let budget = QuotaBudget::new(120, 30);
        Self::new("https://people.googleapis.com/v1/", budget, 2)
    }

    /// The same at another address, for the tests (`https` only, unless they are built with
    /// `test-endpoints`).
    #[must_use]
    pub fn at(mut self, base: Url) -> Self {
        self.base = base;
        self
    }

    /// The same with other timeouts.
    #[must_use]
    pub fn with_timeouts(mut self, connect: Duration, request: Duration) -> Self {
        self.transport = self.transport.with_timeouts(connect, request);
        self
    }

    /// The same with another retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.transport = self.transport.with_retry(retry);
        self
    }

    /// The same with another budget.
    #[must_use]
    pub fn with_budget(mut self, budget: QuotaBudget) -> Self {
        self.transport = self.transport.with_budget(budget);
        self
    }
}

/// Google's calendar for one account. Make one per account and clone it where it is needed: the clones share
/// the connections, the tokens and the budget.
pub struct CalendarClient<T> {
    pub(crate) service: GoogleService<T>,
}

/// Google's contacts for one account; to be cloned as [`CalendarClient`].
pub struct ContactsClient<T> {
    pub(crate) service: GoogleService<T>,
    /// "Mutate requests for the same user should be sent sequentially to avoid increased latency and
    /// failures" (every page of a method that changes something).
    pub(crate) writing: Arc<Mutex<()>>,
}

impl<T> Clone for CalendarClient<T> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
        }
    }
}

impl<T> Clone for ContactsClient<T> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            writing: Arc::clone(&self.writing),
        }
    }
}

impl<T> fmt::Debug for CalendarClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CalendarClient")
            .field(&self.service)
            .finish()
    }
}

impl<T> fmt::Debug for ContactsClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ContactsClient")
            .field(&self.service)
            .finish()
    }
}

impl<T> CalendarClient<T> {
    /// The same client for work nobody waits for: it leaves a part of the budget to what the user does.
    #[must_use]
    pub fn in_background(&self) -> Self {
        Self {
            service: self.service.in_background(),
        }
    }
}

impl<T> ContactsClient<T> {
    /// The same client for work nobody waits for.
    #[must_use]
    pub fn in_background(&self) -> Self {
        Self {
            service: self.service.in_background(),
            writing: Arc::clone(&self.writing),
        }
    }
}

impl<T: AccessTokens> CalendarClient<T> {
    /// A client for the account whose access tokens `tokens` gives
    /// ([`GoogleSession`](my_mail_gmail::sign_in::GoogleSession)).
    ///
    /// # Errors
    ///
    /// For an address that cannot be used, and when the HTTP client cannot be set up.
    pub fn new(config: ServiceConfig, tokens: T) -> Result<Self, GoogleError> {
        let service = GoogleService::new(config.base, config.transport, tokens)
            .map_err(GoogleError::request(Service::Calendar))?;
        Ok(Self { service })
    }

    pub(crate) async fn json(&self, request: ServiceRequest) -> Result<Value, GoogleError> {
        let answer = self.service.json(&request).await;
        answer.map_err(GoogleError::request(Service::Calendar))
    }

    pub(crate) async fn done(&self, request: ServiceRequest) -> Result<(), GoogleError> {
        let answer = self.service.done(&request).await;
        answer.map_err(GoogleError::request(Service::Calendar))
    }
}

impl<T: AccessTokens> ContactsClient<T> {
    /// A client for the account whose access tokens `tokens` gives.
    ///
    /// # Errors
    ///
    /// As [`CalendarClient::new`].
    pub fn new(config: ServiceConfig, tokens: T) -> Result<Self, GoogleError> {
        let service = GoogleService::new(config.base, config.transport, tokens)
            .map_err(GoogleError::request(Service::Contacts))?;
        Ok(Self {
            service,
            writing: Arc::default(),
        })
    }

    pub(crate) async fn json(&self, request: ServiceRequest) -> Result<Value, GoogleError> {
        let answer = self.service.json(&request).await;
        answer.map_err(GoogleError::request(Service::Contacts))
    }
}

/// `None` instead of an error that says that it is not there.
pub(crate) fn if_there<R>(answer: Result<R, GoogleError>) -> Result<Option<R>, GoogleError> {
    match answer {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == my_mail_gmail::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// An answer that is an object.
pub(crate) fn object(service: Service, answer: Value) -> Result<Map<String, Value>, GoogleError> {
    match answer {
        Value::Object(object) => Ok(object),
        _ => Err(GoogleError::UnexpectedAnswer {
            service,
            problem: "the answer is no object",
        }),
    }
}

/// Asks for one page after the other until there is none after it, and gives each to `each`. A page with
/// nothing on it is no end: "the number of events in the resulting page may be less than this value, or none
/// at all, even if there are more" (`events/list`). Gives the last page.
///
/// `ask` gets the token of the page, and has to ask with the same parameters every time.
pub(crate) async fn all_pages<F: Future<Output = Result<Value, GoogleError>>>(
    service: Service,
    ask: impl Fn(Option<String>) -> F,
    mut each: impl FnMut(&mut Map<String, Value>) -> Result<(), GoogleError>,
) -> Result<Map<String, Value>, GoogleError> {
    let mut seen = HashSet::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut page = object(service, ask(token.take()).await?)?;
        each(&mut page)?;
        match page.get("nextPageToken") {
            None | Some(Value::Null) => return Ok(page),
            Some(Value::String(next)) if next.is_empty() => return Ok(page),
            Some(Value::String(next)) => {
                if !seen.insert(next.clone()) {
                    return Err(GoogleError::EndlessList(service));
                }
                token = Some(next.clone());
            }
            Some(_) => {
                return Err(GoogleError::UnexpectedAnswer {
                    service,
                    problem: "the next page has no usable name",
                });
            }
        }
    }
    Err(GoogleError::EndlessList(service))
}

/// The entries of a list, taken out of its page. A list that is not there is an empty one; something else in
/// its place is not.
pub(crate) fn take_list(
    service: Service,
    page: &mut Map<String, Value>,
    name: &str,
) -> Result<Vec<Value>, GoogleError> {
    match page.remove(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(GoogleError::UnexpectedAnswer {
            service,
            problem: "a list is none",
        }),
    }
}
