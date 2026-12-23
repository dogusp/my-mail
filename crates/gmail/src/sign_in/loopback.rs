//! The listener that receives the browser's answer (RFC 8252 §7.3), as in crates/auth, with one
//! difference: Google recommends `http://127.0.0.1:port` and warns that `localhost` "may cause
//! issues with client firewalls"
//! (<https://developers.google.com/identity/protocols/oauth2/native-app>), so it listens on
//! `127.0.0.1` alone.
//!
//! It takes exactly one valid answer ([`super::callback`]), shows a small static page, answers
//! anything else with a page that says nothing, and stops when the answer came, the sign-in was
//! stopped, or it is dropped.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use super::callback::{self, Callback, Rejection};
use super::pkce::State;

/// How many connections are served at once. A browser opens a few. When there are more, the oldest
/// has to go: any program on this computer can open some and say nothing, and must not keep the
/// browser waiting.
const MAX_CONNECTIONS: usize = 32;
/// How long a connection may take to send the head of its request.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one connection may live in all.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);
/// The most bytes of a request read.
const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// How long open connections may finish once the listener stops: the page for the answer.
const GRACE: Duration = Duration::from_secs(2);

/// A complete static page.
macro_rules! static_page {
    ($title:literal, $text:literal) => {
        concat!(
            "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
            "<title>my-mail: ",
            $title,
            "</title><style>",
            "body{font-family:sans-serif;max-width:32rem;margin:15vh auto;padding:0 1.5rem;",
            "line-height:1.5;color:#1d1f21;background:#f7f7f8}",
            "@media (prefers-color-scheme:dark){body{color:#e6e6e8;background:#1d1f21}}",
            "h1{font-size:1.5rem;font-weight:600}",
            "</style></head><body><h1>",
            $title,
            "</h1><p>",
            $text,
            "</p></body></html>\n"
        )
    };
}

/// The page for a sign-in that came back. The page has no script, no link and loads nothing.
const PAGE_DONE: &str = static_page!(
    "Signed in",
    "my-mail has your sign-in. You can close this tab and go back to my-mail."
);
/// The page for an answer with an error.
const PAGE_ERROR: &str = static_page!(
    "Sign-in didn't finish",
    "Go back to my-mail to see what happened. You can close this tab."
);
/// The page for a second answer after the first was taken.
const PAGE_ALREADY: &str = static_page!(
    "Already done",
    "This sign-in has already finished. You can close this tab."
);
/// The page for any other request.
const PAGE_OTHER: &str = static_page!(
    "Nothing here",
    "This address only receives the answer to a sign-in started in my-mail."
);

/// The Content-Security-Policy of every page: nothing may load or run; only the page's own
/// inline style applies.
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; \
                   form-action 'none'; frame-ancestors 'none'";

/// One sign-in's listener.
pub(crate) struct Loopback {
    address: SocketAddr,
    answer: oneshot::Receiver<Callback>,
    stop: CancellationToken,
}

/// The one answer still to be taken.
struct Shared {
    state: State,
    answer: Mutex<Option<oneshot::Sender<Callback>>>,
}

impl Loopback {
    /// Opens the listener at a port the operating system picks. Must run inside a Tokio runtime.
    pub(crate) async fn open(state: State) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
        let address = listener.local_addr()?;
        let (sender, answer) = oneshot::channel();
        let shared = Arc::new(Shared {
            state,
            answer: Mutex::new(Some(sender)),
        });
        let stop = CancellationToken::new();
        tokio::spawn(serve(listener, shared, stop.clone()));
        Ok(Self {
            address,
            answer,
            stop,
        })
    }

    /// Where Google sends the browser back to. Any port is allowed for a desktop client.
    pub(crate) fn redirect_uri(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Waits for the answer, or until `stop` is cancelled (`None`). The listener stops either way.
    pub(crate) async fn answer(mut self, stop: &CancellationToken) -> io::Result<Option<Callback>> {
        tokio::select! {
            biased;
            () = stop.cancelled() => Ok(None),
            answer = &mut self.answer => answer
                .map(Some)
                .map_err(|_| io::Error::other("the listener stopped")),
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// Accepts connections until stopped, then gives open ones a moment to finish.
async fn serve(listener: TcpListener, shared: Arc<Shared>, stop: CancellationToken) {
    let mut connections = JoinSet::new();
    let mut open: VecDeque<AbortHandle> = VecDeque::new();
    loop {
        let accepted = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        while connections.try_join_next().is_some() {}
        let stream = match accepted {
            Ok((stream, _)) => stream,
            Err(error) => {
                // Running out of file descriptors and the like pass.
                tracing::warn!(%error, "the sign-in's listener could not accept a connection");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        open.retain(|connection| !connection.is_finished());
        if open.len() == MAX_CONNECTIONS
            && let Some(oldest) = open.pop_front()
        {
            oldest.abort();
        }
        let shared = Arc::clone(&shared);
        open.push_back(connections.spawn(async move {
            let service = service_fn(move |request| {
                let shared = Arc::clone(&shared);
                async move { Ok::<_, Infallible>(respond(&shared, &request)) }
            });
            let connection = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_TIMEOUT)
                .max_buf_size(MAX_REQUEST_BYTES)
                .keep_alive(false)
                .serve_connection(TokioIo::new(stream), service);
            if !matches!(
                tokio::time::timeout(CONNECTION_TIMEOUT, connection).await,
                Ok(Ok(()))
            ) {
                tracing::debug!("a connection to the sign-in's listener failed");
            }
        }));
    }
    drop(listener);
    let finished = tokio::time::timeout(GRACE, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    if finished.is_err() {
        connections.abort_all();
    }
}

fn respond<B>(shared: &Shared, request: &Request<B>) -> Response<Full<Bytes>> {
    if request.method() != Method::GET {
        return page(StatusCode::METHOD_NOT_ALLOWED, PAGE_OTHER);
    }
    let uri = request.uri();
    let answer = match callback::parse(uri.path(), uri.query(), &shared.state) {
        Ok(answer) => answer,
        Err(Rejection::OtherPath) => return page(StatusCode::NOT_FOUND, PAGE_OTHER),
        Err(Rejection::NotOurs) => return page(StatusCode::BAD_REQUEST, PAGE_OTHER),
    };
    let body = match answer {
        Callback::Code(_) => PAGE_DONE,
        Callback::Error(_) => PAGE_ERROR,
    };
    let sender = shared
        .answer
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(sender) = sender else {
        return page(StatusCode::OK, PAGE_ALREADY);
    };
    // If no one waits any more the sign-in was stopped; the page is still right.
    let _ = sender.send(answer);
    page(StatusCode::OK, body)
}

fn page(status: StatusCode, body: &'static str) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from_static(body.as_bytes())));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // The address holds the code; it must not leave this page in a Referer.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt as _;

    use super::*;

    const STATE: &str = "c3RhdGUtb2YtdGhpcy1zaWduLWluLWZvci10ZXN0czAx";

    async fn ask(shared: &Shared, method: Method, target: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(target)
            .body(())
            .unwrap();
        let response = respond(shared, &request);
        assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], CSP);
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    /// It is closed at once. Were it left to the time a request head may take, the others would be closed
    /// with it.
    #[tokio::test]
    async fn the_oldest_connection_gives_way() {
        use tokio::io::AsyncReadExt as _;
        use tokio::net::TcpStream;

        let loopback = Loopback::open(State::from_value(STATE)).await.unwrap();
        let address = loopback.address;
        let mut oldest = TcpStream::connect(address).await.unwrap();
        let mut others = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            others.push(TcpStream::connect(address).await.unwrap());
        }
        assert!(oldest.read_u8().await.is_err());
        let second = others[0].read_u8();
        let waited = tokio::time::timeout(Duration::from_millis(500), second).await;
        assert!(waited.is_err(), "the next one was closed too");
    }

    #[tokio::test]
    async fn one_answer_is_taken_and_nothing_else() {
        let (sender, mut answer) = oneshot::channel();
        let shared = Shared {
            state: State::from_value(STATE),
            answer: Mutex::new(Some(sender)),
        };
        let good = format!("/?code=abc&state={STATE}");
        for (method, target, status) in [
            (Method::POST, good.as_str(), StatusCode::METHOD_NOT_ALLOWED),
            (Method::GET, "/favicon.ico", StatusCode::NOT_FOUND),
            (Method::GET, "/?code=abc&state=x", StatusCode::BAD_REQUEST),
        ] {
            let (got, page) = ask(&shared, method, target).await;
            assert_eq!((got, page.as_str()), (status, PAGE_OTHER));
        }
        assert!(answer.try_recv().is_err());
        assert_eq!(ask(&shared, Method::GET, &good).await.1, PAGE_DONE);
        assert!(matches!(answer.try_recv(), Ok(Callback::Code(_))));
        assert_eq!(ask(&shared, Method::GET, &good).await.1, PAGE_ALREADY);
    }

    #[tokio::test]
    async fn an_error_has_a_page_of_its_own() {
        let (sender, answer) = oneshot::channel();
        drop(answer);
        let shared = Shared {
            state: State::from_value(STATE),
            answer: Mutex::new(Some(sender)),
        };
        let target = format!("/?error=access_denied&state={STATE}");
        assert_eq!(ask(&shared, Method::GET, &target).await.1, PAGE_ERROR);
    }

    #[test]
    fn the_pages_load_nothing() {
        for body in [PAGE_DONE, PAGE_ERROR, PAGE_ALREADY, PAGE_OTHER] {
            for forbidden in ["<script", "<a ", "<img", "<link", "src=", "url(", "http"] {
                assert!(!body.contains(forbidden), "{forbidden} in {body}");
            }
        }
    }

    #[tokio::test]
    async fn it_listens_on_this_computer_and_stops() {
        let loopback = Loopback::open(State::from_value(STATE)).await.unwrap();
        let address = loopback.address;
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
        assert_eq!(
            loopback.redirect_uri(),
            format!("http://127.0.0.1:{}", address.port())
        );
        drop(tokio::net::TcpStream::connect(address).await.unwrap());
        let stop = CancellationToken::new();
        stop.cancel();
        assert!(loopback.answer(&stop).await.unwrap().is_none());
        // The port is free again once the listener's task has ended.
        for _ in 0..100 {
            if TcpListener::bind(address).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the listener still holds its port");
    }
}
