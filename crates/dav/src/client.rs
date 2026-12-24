//! The signed-in client of one service: which host sees the password, how often it is shown, what is repeated.
//!
//! | Rule | Why |
//! | --- | --- |
//! | Every address is checked against the confirmed hosts right before it is asked, redirects included | [`Service`] |
//! | Until a password was taken once, one request runs at a time; a refused one is never shown again | servers lock accounts after a few wrong ones |
//! | A `401` for one address is held against the password only when the user's own place gives one too | a calendar somebody shared can be closed to the user, and nothing else |
//! | An answer that is not the calendar server's is an error | [`genuine`](crate::genuine) |
//! | Reading is repeated after a broken connection or a busy server, a few times | it changes nothing |
//! | A change is never repeated here | [`write`](crate::write) looks first what became of it |

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use my_mail_net::{Credential, Host, ServerText};
use reqwest::Method;
use reqwest::header::{AUTHORIZATION, HeaderValue, LOCATION};
use secrecy::ExposeSecret as _;
use tokio::sync::Semaphore;
use tokio::time::Instant;
use url::Url;

use crate::answer::{Multi, Reply, problem, retry_after};
use crate::digest::{Challenge, Offer, offer, plain};
use crate::error::{BadAnswer, DavError, Network, Result};
use crate::genuine::is_genuine;
use crate::homes::Invitations;
use crate::href::Href;
use crate::http::{Answer, Call, Failure, Http, Limits};
use crate::net::Net;
use crate::service::{Kind, Service};
use crate::xml::{self, Space};

/// How many redirects are followed.
const MAX_REDIRECTS: usize = 5;
/// How often reading is tried in all.
const MAX_TRIES: u32 = 3;
/// How long the first wait is when a busy server says nothing; each further one is three times as long.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The way to sign in, and whether the server took it.
struct SignIn {
    credential: Credential,
    is_refused: bool,
    /// The server has taken it before.
    was_taken: bool,
    /// Counts the credentials, so that a late refusal of an old one says nothing of the new one.
    number: u64,
    challenge: Option<Challenge>,
}

/// What came of showing the credential.
enum Shown {
    Answer(Answer),
    /// It was not taken: why, and the number of the one that was shown.
    Refused(DavError, u64),
}

struct Inner {
    http: Http,
    service: Service,
    sign_in: Mutex<SignIn>,
    /// The server took the credential once.
    is_proven: AtomicBool,
    /// Addresses only the user is let in at, as the server named them: the one to ask first.
    own: Mutex<Vec<Href>>,
    /// Held by the first request until the credential is proven.
    first: tokio::sync::Mutex<()>,
    at_once: Semaphore,
    /// Nobody asks before this, because the server said so.
    not_before: Mutex<Option<Instant>>,
    /// It did not say who invites people when it was asked last.
    is_silent: AtomicBool,
}

/// The calendars or the contacts of one account, signed in. Cheap to clone.
///
/// Nothing in it is stored: the core keeps what it gave.
#[derive(Clone)]
pub struct Dav {
    inner: Arc<Inner>,
}

impl fmt::Debug for Dav {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Dav({:?})", self.inner.service.kind())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Dav {
    /// Makes the client. Nothing is asked yet.
    ///
    /// Calendars and contacts have a client each. They should not be asked for the first time at once: a wrong password
    /// would be shown twice.
    ///
    /// # Errors
    /// [`DavError::NoClient`].
    pub async fn new(service: Service, credential: Credential, limits: Limits) -> Result<Self> {
        Self::over(Net::default(), service, credential, limits).await
    }

    /// The same over a network of a test's own.
    ///
    /// # Errors
    /// [`DavError::NoClient`].
    #[cfg(feature = "test-endpoints")]
    pub async fn for_tests(
        network: crate::net::TestNetwork,
        service: Service,
        credential: Credential,
        limits: Limits,
    ) -> Result<Self> {
        Self::over(Net::for_tests(network), service, credential, limits).await
    }

    async fn over(
        net: Net,
        service: Service,
        credential: Credential,
        limits: Limits,
    ) -> Result<Self> {
        let at_once = Semaphore::new(limits.at_once.max(1));
        let http = Http::load(net, limits).await?;
        Ok(Self {
            inner: Arc::new(Inner {
                http,
                service,
                sign_in: Mutex::new(SignIn {
                    credential,
                    is_refused: false,
                    was_taken: false,
                    number: 0,
                    challenge: None,
                }),
                is_proven: AtomicBool::new(false),
                own: Mutex::default(),
                first: tokio::sync::Mutex::new(()),
                at_once,
                not_before: Mutex::new(None),
                is_silent: AtomicBool::new(false),
            }),
        })
    }

    /// Calendars or contacts.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.inner.service.kind()
    }

    /// The service it was made for.
    #[must_use]
    pub fn service(&self) -> &Service {
        &self.inner.service
    }

    /// Another password or a renewed token. Only this makes my-mail try again after [`DavError::SignInRefused`]; one
    /// that was refused must not be given again.
    pub fn replace_credential(&self, credential: Credential) {
        let mut sign_in = lock(&self.inner.sign_in);
        sign_in.credential = credential;
        sign_in.is_refused = false;
        sign_in.was_taken = false;
        sign_in.number += 1;
        sign_in.challenge = None;
        self.inner.is_proven.store(false, Ordering::Release);
    }

    /// Who invites people, after the server was asked for it: not to say it a second time leaves it to the user.
    pub(crate) fn settled(&self, said: Invitations) -> Invitations {
        let is_unknown = said == Invitations::Unknown;
        let was_unknown = self.inner.is_silent.swap(is_unknown, Ordering::AcqRel);
        if is_unknown && was_unknown {
            Invitations::Undecided
        } else {
            said
        }
    }

    pub(crate) fn limits(&self) -> &Limits {
        self.inner.http.limits()
    }

    /// An address from an answer that came from `base`, if its host is confirmed.
    pub(crate) fn resolve(&self, base: &Url, href: &str) -> Result<Href> {
        let url = base
            .join(href)
            .map_err(|_| DavError::from(BadAnswer::SomethingElse))?;
        self.inner.service.check(url).map(|(url, _)| Href::new(url))
    }

    /// Reads: repeated when the network or the server had a bad moment. The answer may be any but a refusal of the
    /// sign-in, a redirect or "busy".
    pub(crate) async fn ask(&self, call: Call) -> Result<Answer> {
        let mut wait = FIRST_WAIT;
        let mut tries = 1;
        loop {
            let error = match self.once(call.clone()).await {
                Ok(answer) => return Ok(answer),
                Err(failure) => failure.error,
            };
            let pause = match &error {
                DavError::Busy { retry_after } => retry_after.unwrap_or(wait),
                DavError::Offline(Network::Broken) => Duration::ZERO,
                _ => return Err(error),
            };
            if tries == MAX_TRIES || pause > self.limits().patience {
                return Err(error);
            }
            tries += 1;
            wait *= 3;
            tokio::time::sleep(pause).await;
        }
    }

    /// Reads a listing.
    pub(crate) async fn listing(&self, call: Call) -> Result<Multi> {
        let answer = self.ask(call).await?;
        if !answer.is_success() {
            return Err(problem(&answer));
        }
        // A long list takes a while to read.
        tokio::task::spawn_blocking(move || Multi::read(&answer))
            .await
            .map_err(|_| DavError::from(BadAnswer::Malformed))?
    }

    /// Sends it once, wherever its redirects lead among the confirmed hosts.
    pub(crate) async fn once(&self, mut call: Call) -> std::result::Result<Answer, Failure> {
        self.wait_for_the_server().await.map_err(Failure::before)?;
        // Nobody closes it.
        let _permit = self.inner.at_once.acquire().await;
        for hop in 0..=MAX_REDIRECTS {
            let (url, host) = self
                .inner
                .service
                .check(call.url.clone())
                .map_err(Failure::before)?;
            call.url = url;
            let answer = self.signed_in(&call, &host).await?;
            match answer.status {
                301 | 302 | 307 | 308 => {
                    // It was not done there, so nothing is done twice.
                    call.url = answer
                        .header(LOCATION.as_str())
                        .and_then(|location| call.url.join(location).ok())
                        .ok_or(Failure::before(BadAnswer::SomethingElse.into()))?;
                }
                429 | 503 => {
                    let retry_after = retry_after(&answer);
                    if let Some(wait) = retry_after.filter(|_| !call.is_lone) {
                        *lock(&self.inner.not_before) = Instant::now().checked_add(wait);
                    }
                    return Err(Failure {
                        error: DavError::Busy { retry_after },
                        // 503 is also what a proxy says when the server behind it broke off.
                        was_sent: answer.status == 503,
                    });
                }
                _ if is_genuine(&call.method, &answer, hop > 0) => return Ok(answer),
                _ => {
                    tracing::debug!("something else than a calendar server answered");
                    return Err(Failure {
                        error: BadAnswer::SomethingElse.into(),
                        was_sent: true,
                    });
                }
            }
        }
        Err(Failure::before(BadAnswer::Circle.into()))
    }

    async fn wait_for_the_server(&self) -> Result<()> {
        let not_before = *lock(&self.inner.not_before);
        let wait = not_before.map_or(Duration::ZERO, |at| {
            at.saturating_duration_since(Instant::now())
        });
        if wait > self.limits().patience {
            return Err(DavError::Busy {
                retry_after: Some(wait),
            });
        }
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        Ok(())
    }

    /// Remembers the places that are the user's own: what is said about the password there is said about all.
    pub(crate) fn set_own_places(&self, places: Vec<Href>) {
        *lock(&self.inner.own) = places;
    }

    /// Sends it with the sign-in. A refused one is shown once.
    async fn signed_in(&self, call: &Call, host: &Host) -> std::result::Result<Answer, Failure> {
        // The first request goes alone. Others wait for what it finds out.
        let is_proven = || self.inner.is_proven.load(Ordering::Acquire);
        let first = if is_proven() {
            None
        } else {
            Some(self.inner.first.lock().await)
        };
        let mut first = first.filter(|_| !is_proven());
        let (refusal, number) = match self.show(call, host).await? {
            Shown::Answer(answer) => return Ok(answer),
            Shown::Refused(refusal, number) => (refusal, number),
        };
        let own = lock(&self.inner.own).clone();
        if let Some(place) = own.first()
            && !own.iter().any(|own| *own.url() == call.url)
            && self.was_taken(number)
        {
            // It was good before. Is it still, and only this address closed? Meanwhile nobody else shows it.
            self.inner.is_proven.store(false, Ordering::Release);
            if first.is_none() {
                first = Some(self.inner.first.lock().await);
            }
            if self.is_taken_at(place).await? {
                self.inner.is_proven.store(true, Ordering::Release);
                tracing::debug!("one address at a calendar server is closed to the user");
                return Err(Failure::before(DavError::Forbidden(ServerText::default())));
            }
        }
        let mut sign_in = lock(&self.inner.sign_in);
        if sign_in.number == number {
            sign_in.is_refused = true;
        }
        drop(sign_in);
        drop(first);
        tracing::debug!("a calendar server refused the sign-in");
        Err(Failure::before(refusal))
    }

    fn was_taken(&self, number: u64) -> bool {
        let sign_in = lock(&self.inner.sign_in);
        sign_in.was_taken && !sign_in.is_refused && sign_in.number == number
    }

    /// Whether the server takes the sign-in at a place of the user's own.
    async fn is_taken_at(&self, place: &Href) -> std::result::Result<bool, Failure> {
        let call = Call::new("PROPFIND", place.url())
            .depth("0")
            .xml(xml::document(
                "D:propfind",
                "<D:prop><D:current-user-principal/></D:prop>",
            ));
        let (url, host) = self
            .inner
            .service
            .check(call.url.clone())
            .map_err(Failure::before)?;
        let call = Call { url, ..call };
        let Shown::Answer(answer) = self.show(&call, &host).await? else {
            return Ok(false);
        };
        // A server that lets everybody in says so (RFC 5397 3).
        let is_unknown = |reply: &Reply| {
            reply
                .property(Space::Dav, "current-user-principal")
                .is_some_and(|who| who.has(Space::Dav, "unauthenticated"))
        };
        match Multi::read(&answer) {
            Ok(multi) => Ok(!multi.replies.iter().any(is_unknown)),
            // It says nothing about the password, so nothing is held against it.
            Err(_) => Err(Failure::before(problem(&answer))),
        }
    }

    /// Shows the credential, in the way the server wants it.
    async fn show(&self, call: &Call, host: &Host) -> std::result::Result<Shown, Failure> {
        // Basic, the digest the server asked for instead, and that again with a fresh nonce.
        let mut has_fresh_nonce = false;
        let mut shown = 0;
        for _ in 0..3 {
            let (header, number, used_digest) =
                self.authorization(call).map_err(Failure::before)?;
            shown = number;
            let mut signed = call.clone();
            signed.headers.insert(AUTHORIZATION, header);
            let answer = self
                .inner
                .http
                .send(signed, host, self.inner.service.only_public())
                .await?;
            let mut sign_in = lock(&self.inner.sign_in);
            if answer.status != 401 {
                // Where it goes on elsewhere, or nobody looked, nothing was said about the password.
                if (answer.is_success() && is_genuine(&call.method, &answer, false))
                    || matches!(answer.status, 403..=422)
                {
                    sign_in.was_taken |= sign_in.number == number;
                    self.inner.is_proven.store(true, Ordering::Release);
                }
                return Ok(Shown::Answer(answer));
            }
            if sign_in.number != number {
                // It was about an older one.
                continue;
            }
            let is_password = matches!(sign_in.credential, Credential::Password { .. });
            match offer(&answer.headers) {
                Offer::Digest(challenge)
                    if is_password
                        && (!used_digest || (challenge.is_stale && !has_fresh_nonce)) =>
                {
                    has_fresh_nonce = used_digest;
                    sign_in.challenge = Some(*challenge);
                }
                Offer::Bearer | Offer::Other if is_password && !used_digest => {
                    // It was not looked at, but showing it again would not help either.
                    return Ok(Shown::Refused(DavError::NoWayToSignIn, number));
                }
                _ => break,
            }
        }
        Ok(Shown::Refused(DavError::SignInRefused, shown))
    }

    fn authorization(&self, call: &Call) -> Result<(HeaderValue, u64, bool)> {
        let mut sign_in = lock(&self.inner.sign_in);
        if sign_in.is_refused {
            return Err(DavError::SignInRefused);
        }
        let number = sign_in.number;
        let SignIn {
            credential,
            challenge,
            ..
        } = &mut *sign_in;
        if let (Some(challenge), Credential::Password { user, password }) =
            (challenge.as_mut(), &*credential)
        {
            let mut own = [0; 16];
            getrandom::fill(&mut own).map_err(|_| DavError::NoClient)?;
            let own = own.map(|byte| format!("{byte:02x}")).concat();
            let path = &call.url[url::Position::BeforePath..url::Position::AfterQuery];
            return challenge
                .answer(
                    user,
                    password.expose_secret(),
                    call.method.as_str(),
                    path,
                    &own,
                )
                .map(|header| (header, number, true))
                .ok_or(DavError::NoWayToSignIn);
        }
        plain(credential)
            .map(|header| (header, number, false))
            .ok_or(DavError::NoWayToSignIn)
    }

    /// What the server can do at an address (`OPTIONS`): the words of its `DAV` header, in small letters.
    pub(crate) async fn abilities(&self, at: &Href) -> Result<Vec<String>> {
        let mut call = Call::new("OPTIONS", at.url());
        call.method = Method::OPTIONS;
        let answer = self.ask(call).await?;
        if !answer.is_success() {
            return Err(problem(&answer));
        }
        Ok(answer
            .headers
            .get_all("dav")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(|word| word.trim().to_ascii_lowercase())
            .filter(|word| !word.is_empty())
            .take(100)
            .collect())
    }
}
