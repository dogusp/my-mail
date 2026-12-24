//! Looks up whether certificates were taken back, when the person asked for it.
//!
//! **Lists first.** Who fetches a list says only that somebody wanted that list; who asks about one certificate says whom he
//! has mail from. So the second way is taken only where the issuer has no list.
//!
//! These files are signed and mostly come over plain HTTP, as the standards have it. What came is not believed because of
//! where it came from: the helper checks each.

use std::time::Duration;

use my_mail_seal::facts::Place;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Url};

use crate::Kept;

/// The largest list. Those of large issuers have a few megabytes.
const FILE: usize = 10 * 1024 * 1024;
/// How long one file may take.
const LIMIT: Duration = Duration::from_secs(15);
const REDIRECTS: usize = 3;
/// It says what asks and nothing else.
const USER_AGENT: &str = "my-mail";

/// The HTTP client could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the web client could not be started")]
pub struct LookupError;

/// What came of looking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct News {
    /// What was found, to be [added](Kept::add) to what is kept.
    pub kept: Kept,
    /// For how many certificates there is a place, and nothing came from it: no connection, or no such file.
    pub missing: usize,
}

/// Looks things up. It is made once.
#[derive(Debug, Clone)]
pub struct Lookup {
    client: Client,
    limit: Duration,
}

impl Lookup {
    /// It reads the system's certificates, so it is called where blocking is allowed.
    ///
    /// # Errors
    /// [`LookupError`] if there is no way to make connections.
    pub fn new() -> Result<Self, LookupError> {
        Self::with(LIMIT)
    }

    fn with(limit: Duration) -> Result<Self, LookupError> {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .referer(false)
            .redirect(Policy::custom(|attempt| {
                let from = attempt.previous().first();
                let is_same = from.is_some_and(|from| from.host_str() == attempt.url().host_str());
                // Whoever sits on the way of plain HTTP must not send us around in the person's own network.
                let is_fine = is_same || attempt.url().scheme() == "https";
                if attempt.previous().len() <= REDIRECTS && is_fine {
                    #[cfg(feature = "test-endpoints")]
                    my_mail_auth::guard::local_only(attempt.url());
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            // A packed body could unpack to anything.
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .timeout(limit)
            .build()
            .map_err(|_| LookupError)?;
        Ok(Self { client, limit })
    }

    /// Looks up these places, which are those of [`Certified::places`](crate::Certified::places) only.
    pub async fn ask(&self, places: &[Place]) -> News {
        let mut news = News::default();
        for place in places {
            if place.lists.is_empty() {
                let Some((address, question)) = &place.ask else {
                    continue;
                };
                match self.answer(address, question).await {
                    Some(answer) => {
                        news.kept
                            .put_answer(address.clone(), question.clone(), answer);
                    }
                    None => news.missing += 1,
                }
                continue;
            }
            let mut found = false;
            // Each has all of it, or a part by the reason; so all of them are fetched.
            for address in &place.lists {
                if news.kept.lists().any(|(at, _)| at == address) {
                    found = true;
                } else if let Some(list) = self.list(address).await {
                    news.kept.put_list(address.clone(), list);
                    found = true;
                }
            }
            news.missing += usize::from(!found);
        }
        tracing::debug!(
            places = places.len(),
            missing = news.missing,
            "looked up whether certificates were taken back"
        );
        news
    }

    async fn list(&self, address: &str) -> Option<Vec<u8>> {
        self.fetch(self.client.get(url(address)?)).await
    }

    async fn answer(&self, address: &str, question: &[u8]) -> Option<Vec<u8>> {
        let request = self
            .client
            .post(url(address)?)
            .header(CONTENT_TYPE, "application/ocsp-request")
            .header(ACCEPT, "application/ocsp-response")
            .body(question.to_vec());
        self.fetch(request).await
    }

    async fn fetch(&self, request: RequestBuilder) -> Option<Vec<u8>> {
        let read = async {
            let mut response = request.send().await.ok()?;
            if response.status() != reqwest::StatusCode::OK {
                return None;
            }
            let mut file = Vec::new();
            while let Some(piece) = response.chunk().await.ok()? {
                if file.len() + piece.len() > FILE {
                    return None;
                }
                file.extend_from_slice(&piece);
            }
            // Both are a sequence. The page of a hotel's network is not, and must not take the place of a good list.
            (file.first() == Some(&0x30)).then_some(file)
        };
        tokio::time::timeout(self.limit, read).await.ok()?
    }
}

fn url(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    let is_plain = url.username().is_empty() && url.password().is_none();
    let is_fine = matches!(url.scheme(), "http" | "https") && is_plain;
    #[cfg(feature = "test-endpoints")]
    if is_fine {
        my_mail_auth::guard::local_only(&url);
    }
    is_fine.then_some(url)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use wiremock::matchers::{body_bytes, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const LIST: &[u8] = &[0x30, 1, 1];

    fn lookup() -> Lookup {
        Lookup::with(Duration::from_millis(500)).unwrap()
    }

    async fn serve(server: &MockServer, at: &str, with: ResponseTemplate) {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(with)
            .mount(server)
            .await;
    }

    fn place(lists: Vec<String>, ask: Option<String>) -> Place {
        Place {
            lists,
            ask: ask.map(|at| (at, vec![0x30, 9])),
        }
    }

    #[tokio::test]
    async fn lists_are_fetched_and_nobody_is_named() {
        let server = MockServer::start().await;
        serve(
            &server,
            "/list",
            ResponseTemplate::new(200).set_body_bytes(LIST),
        )
        .await;
        let at = format!("{}/list", server.uri());
        let ask = Some(format!("{}/ask", server.uri()));
        let gone = format!("{}/gone", server.uri());
        // The same list for two certificates, one of them with a second address that has nothing.
        let places = [
            place(vec![at.clone(), gone.clone()], ask),
            place(vec![at.clone()], None),
        ];
        let news = lookup().ask(&places).await;
        assert_eq!(news.kept.lists().collect::<Vec<_>>(), [(&at[..], LIST)]);
        assert_eq!((news.missing, news.kept.answers().count()), (0, 0));
        let seen = server.received_requests().await.unwrap();
        assert_eq!(seen.len(), 2);
        for request in seen {
            assert_eq!(request.headers.get("user-agent").unwrap(), "my-mail");
            for name in ["referer", "cookie", "authorization", "accept-language"] {
                assert!(!request.headers.contains_key(name), "{name}");
            }
        }
        assert_eq!(lookup().ask(&[place(vec![gone], None)]).await.missing, 1);
        // A certificate that says nowhere to look is not missing.
        assert_eq!(lookup().ask(&[place(vec![], None)]).await, News::default());
    }

    #[tokio::test]
    async fn where_there_is_no_list_one_can_ask() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ask"))
            .and(header("content-type", "application/ocsp-request"))
            .and(body_bytes([0x30, 9]))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(LIST))
            .mount(&server)
            .await;
        let at = format!("{}/ask", server.uri());
        let news = lookup().ask(&[place(vec![], Some(at.clone()))]).await;
        let answers: Vec<_> = news.kept.answers().collect();
        assert_eq!(answers, [(&at[..], &[0x30, 9][..], LIST)]);
        let nowhere = format!("{}/other", server.uri());
        let news = lookup().ask(&[place(vec![], Some(nowhere))]).await;
        assert_eq!((news.missing, news.kept.is_empty()), (1, true));
    }

    #[tokio::test]
    async fn what_is_no_list_is_not_kept() {
        let server = MockServer::start().await;
        let ok = || ResponseTemplate::new(200);
        let to = |at: &str| ResponseTemplate::new(302).insert_header("location", at);
        let large = [&[0x30][..], &vec![0; FILE]].concat();
        serve(&server, "/page", ok().set_body_string("<html>")).await;
        serve(&server, "/empty", ok()).await;
        serve(&server, "/large", ok().set_body_bytes(large)).await;
        let slow = ok().set_body_bytes(LIST).set_delay(Duration::from_secs(5));
        serve(&server, "/slow", slow).await;
        serve(
            &server,
            "/error",
            ResponseTemplate::new(500).set_body_bytes(LIST),
        )
        .await;
        serve(&server, "/round", to("/round")).await;
        // Another server, over plain HTTP.
        let other = MockServer::start().await;
        serve(&other, "/list", ok().set_body_bytes(LIST)).await;
        let away = format!("http://localhost:{}/list", other.address().port());
        serve(&server, "/away", to(&away)).await;
        for at in [
            "/page", "/empty", "/large", "/slow", "/error", "/round", "/away",
        ] {
            let at = format!("{}{at}", server.uri());
            let news = lookup().ask(&[place(vec![at.clone()], None)]).await;
            assert_eq!((news.missing, news.kept.is_empty()), (1, true), "{at}");
        }
        assert_eq!(other.received_requests().await.unwrap().len(), 0);
        let seen = server.received_requests().await.unwrap();
        let round = seen.iter().filter(|one| one.url.path() == "/round");
        assert_eq!(round.count(), REDIRECTS + 1);
        serve(&server, "/list", ok().set_body_bytes(LIST)).await;
        serve(&server, "/moved", to("/list")).await;
        let moved = format!("{}/moved", server.uri());
        assert_eq!(lookup().ask(&[place(vec![moved], None)]).await.missing, 0);
        for at in [
            "ftp://example.org/list",
            "http://a:b@example.org/",
            "list",
            "",
        ] {
            assert_eq!(url(at), None);
        }
    }
}
