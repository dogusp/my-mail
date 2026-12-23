//! The loopback listener that receives the browser's answer (RFC 8252 §7.3).
//!
//! It listens on `127.0.0.1` at a port the operating system picks, and on `[::1]` at the same
//! port, so the browser reaches it whichever address it resolves `localhost` to. When that port is
//! taken on `[::1]` by another program, it picks another port (another program answering the
//! browser there would receive the sign-in's code); only a computer without IPv6 gets the IPv4
//! listener alone. It
//! takes exactly one valid answer ([`crate::callback`]), shows the browser a small static page,
//! answers anything else (a favicon request, another program probing the port) with a page that
//! says nothing and changes nothing, and stops when the answer arrived, when the sign-in is
//! stopped, or when it is dropped. It waits for the user as long as needed: no timeout.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use crate::callback::{self, Callback, Rejection};
use crate::pkce::State;

/// How many connections are served at once. A browser opens a few. When there are more, the oldest
/// has to go: any program on this computer can open some and say nothing, and must not keep the
/// browser waiting.
const MAX_CONNECTIONS: usize = 32;
/// How long a connection may take to send its request head.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one connection may live in total.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);
/// The most bytes of a request read (hyper's smallest allowed buffer is 8 KiB). Microsoft's
/// answer is a request line of a few kilobytes.
const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// How long connections already open may finish (the page for the answer) once the listener
/// stops.
const GRACE: Duration = Duration::from_secs(2);
/// How many ports are tried for one free on both loopback addresses. A port free on `127.0.0.1`
/// but taken on `[::1]` is rare; sixteen in a row means something is taking them on purpose.
const MAX_BIND_ATTEMPTS: usize = 16;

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
    port: u16,
    answer: oneshot::Receiver<Callback>,
    stop: CancellationToken,
}

/// The listener's shared state: the one answer still to be taken.
struct Shared {
    state: State,
    answer: Mutex<Option<oneshot::Sender<Callback>>>,
}

impl Loopback {
    /// Opens the listener. Must run inside a Tokio runtime: it spawns the task that accepts
    /// connections.
    pub(crate) async fn open(state: State) -> io::Result<Self> {
        let (v4, v6) = bind([0; MAX_BIND_ATTEMPTS]).await?;
        let port = v4.local_addr()?.port();
        let (sender, answer) = oneshot::channel();
        let shared = Arc::new(Shared {
            state,
            answer: Mutex::new(Some(sender)),
        });
        let stop = CancellationToken::new();
        tokio::spawn(serve(v4, v6, shared, stop.clone()));
        Ok(Self { port, answer, stop })
    }

    /// The port the operating system picked.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// The redirect URI: `http://localhost:<port>`. Entra matches loopback redirect URIs without
    /// their port, so the registration's `http://localhost` covers it.
    pub(crate) fn redirect_uri(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    /// Waits for the answer, or until `stop` is cancelled (`None`). The listener stops either way.
    pub(crate) async fn answer(mut self, stop: &CancellationToken) -> io::Result<Option<Callback>> {
        let result = tokio::select! {
            biased;
            () = stop.cancelled() => Ok(None),
            answer = &mut self.answer => answer
                .map(Some)
                .map_err(|_| io::Error::other("the loopback listener stopped")),
        };
        self.stop.cancel();
        result
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// Binds `127.0.0.1` and `[::1]` at one port, trying each of `ports` in turn (`0`: one the
/// operating system picks). `[::1]` is left out only when the computer has no IPv6 loopback.
async fn bind<const N: usize>(ports: [u16; N]) -> io::Result<(TcpListener, Option<TcpListener>)> {
    for port in ports {
        let v4 = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
        let port = v4.local_addr()?.port();
        match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).await {
            Ok(v6) => return Ok((v4, Some(v6))),
            Err(error) if no_ipv6(&error) => {
                tracing::debug!(%error, "no IPv6 loopback; listening on 127.0.0.1 only");
                return Ok((v4, None));
            }
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                tracing::debug!(port, "the port is taken on [::1]; trying another");
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "no port is free on both 127.0.0.1 and [::1]",
    ))
}

/// Whether binding `[::1]` failed because this computer has no IPv6 loopback: IPv6 is disabled
/// (`EADDRNOTAVAIL`) or not built in (`EAFNOSUPPORT`).
fn no_ipv6(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EADDRNOTAVAIL | libc::EAFNOSUPPORT)
    )
}

/// Accepts connections until stopped, then gives open connections a moment to finish.
async fn serve(
    v4: TcpListener,
    v6: Option<TcpListener>,
    shared: Arc<Shared>,
    stop: CancellationToken,
) {
    let mut connections = JoinSet::new();
    // The same connections, oldest first.
    let mut open: VecDeque<AbortHandle> = VecDeque::new();
    loop {
        let accepted = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            accepted = accept(&v4, v6.as_ref()) => accepted,
            Some(_) = connections.join_next(), if !connections.is_empty() => continue,
        };
        let stream = match accepted {
            Ok(stream) => stream,
            Err(error) => {
                // Running out of file descriptors and the like pass; the listener keeps going.
                tracing::warn!(%error, "the loopback listener could not accept a connection");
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
            match tokio::time::timeout(CONNECTION_TIMEOUT, connection).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::debug!(%error, "a loopback connection failed"),
                Err(_) => tracing::debug!("a loopback connection took too long"),
            }
        }));
    }
    drop(v4);
    drop(v6);
    let finished = tokio::time::timeout(GRACE, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    if finished.is_err() {
        connections.abort_all();
    }
}

async fn accept(v4: &TcpListener, v6: Option<&TcpListener>) -> io::Result<TcpStream> {
    match v6 {
        Some(v6) => tokio::select! {
            accepted = v4.accept() => accepted.map(|(stream, _)| stream),
            accepted = v6.accept() => accepted.map(|(stream, _)| stream),
        },
        None => v4.accept().await.map(|(stream, _)| stream),
    }
}

/// Answers one request.
fn respond<B>(shared: &Shared, request: &Request<B>) -> Response<Full<Bytes>> {
    if request.method() != Method::GET {
        return page(StatusCode::METHOD_NOT_ALLOWED, PAGE_OTHER);
    }
    let uri = request.uri();
    match callback::parse(uri.path(), uri.query(), &shared.state) {
        Ok(answer) => {
            let body = match answer {
                Callback::Code(_) => PAGE_DONE,
                Callback::Error(_) => PAGE_ERROR,
            };
            let sender = shared
                .answer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            match sender {
                Some(sender) => {
                    // If no one waits any more the sign-in was stopped; the page is still right.
                    let _ = sender.send(answer);
                    page(StatusCode::OK, body)
                }
                None => page(StatusCode::OK, PAGE_ALREADY),
            }
        }
        Err(Rejection::OtherPath) => page(StatusCode::NOT_FOUND, PAGE_OTHER),
        Err(Rejection::WrongState | Rejection::Repeated | Rejection::Malformed) => {
            page(StatusCode::BAD_REQUEST, PAGE_OTHER)
        }
    }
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

    fn shared() -> (Shared, oneshot::Receiver<Callback>) {
        let (sender, receiver) = oneshot::channel();
        (
            Shared {
                state: State::from_value(STATE),
                answer: Mutex::new(Some(sender)),
            },
            receiver,
        )
    }

    fn get(target: &str) -> Request<()> {
        Request::get(target).body(()).unwrap()
    }

    async fn body(response: Response<Full<Bytes>>) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    /// A port another program holds on `[::1]` while it is free on `127.0.0.1`.
    async fn taken_on_ipv6_only() -> (TcpListener, u16) {
        loop {
            let other = TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, 0)))
                .await
                .expect("the tests need an IPv6 loopback");
            let port = other.local_addr().unwrap().port();
            if std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
                return (other, port);
            }
        }
    }

    #[tokio::test]
    async fn both_loopback_addresses_listen_on_one_port() {
        let (v4, v6) = bind([0; MAX_BIND_ATTEMPTS]).await.unwrap();
        let v6 = v6.expect("an IPv6 listener");
        assert_eq!(
            v4.local_addr().unwrap().port(),
            v6.local_addr().unwrap().port()
        );
        assert!(v4.local_addr().unwrap().ip().is_loopback());
        assert!(v6.local_addr().unwrap().ip().is_loopback());
    }

    #[tokio::test]
    async fn a_port_taken_on_ipv6_is_given_up_for_another() {
        let (other, taken) = taken_on_ipv6_only().await;
        let mut ports = [0; MAX_BIND_ATTEMPTS];
        ports[0] = taken;
        let (v4, v6) = bind(ports).await.unwrap();
        let port = v4.local_addr().unwrap().port();
        assert_ne!(port, taken);
        assert_eq!(
            v6.expect("an IPv6 listener").local_addr().unwrap().port(),
            port
        );
        // The IPv4 listener of the taken port was closed again.
        assert!(std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, taken)).is_ok());
        drop(other);
    }

    #[tokio::test]
    async fn sixteen_taken_ports_give_up() {
        let (other, taken) = taken_on_ipv6_only().await;
        let error = bind([taken; MAX_BIND_ATTEMPTS]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(
            error.to_string(),
            "no port is free on both 127.0.0.1 and [::1]"
        );
        drop(other);
    }

    #[tokio::test]
    async fn an_ipv4_port_that_is_taken_fails_at_once() {
        let other = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .unwrap();
        let taken = other.local_addr().unwrap().port();
        let error = bind([taken]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn only_a_missing_ipv6_loopback_is_passed_over() {
        assert!(no_ipv6(&io::Error::from_raw_os_error(libc::EADDRNOTAVAIL)));
        assert!(no_ipv6(&io::Error::from_raw_os_error(libc::EAFNOSUPPORT)));
        for other in [libc::EADDRINUSE, libc::EACCES, libc::EPERM, libc::EMFILE] {
            assert!(!no_ipv6(&io::Error::from_raw_os_error(other)), "{other}");
        }
        assert!(!no_ipv6(&io::Error::other("no errno")));
    }

    #[tokio::test]
    async fn the_answer_is_taken_once_and_a_second_one_is_told_it_is_done() {
        let (shared, mut receiver) = shared();
        let first = respond(&shared, &get(&format!("/?code=abc&state={STATE}")));
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(body(first).await, PAGE_DONE);
        assert_eq!(receiver.try_recv().unwrap().code(), Some("abc"));
        let second = respond(&shared, &get(&format!("/?code=xyz&state={STATE}")));
        assert_eq!(second.status(), StatusCode::OK);
        assert_eq!(body(second).await, PAGE_ALREADY);
    }

    #[tokio::test]
    async fn idle_connections_do_not_keep_the_browser_waiting() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let loopback = Loopback::open(State::from_value(STATE)).await.unwrap();
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, loopback.port()));
        let mut idle = Vec::new();
        for _ in 0..70 {
            idle.push(TcpStream::connect(address).await.unwrap());
        }
        let page = async {
            let mut browser = TcpStream::connect(address).await.unwrap();
            let request =
                format!("GET /?code=abc&state={STATE} HTTP/1.1\r\nHost: localhost\r\n\r\n");
            browser.write_all(request.as_bytes()).await.unwrap();
            let mut page = String::new();
            browser.read_to_string(&mut page).await.unwrap();
            page
        };
        let never = CancellationToken::new();
        let (page, answer) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(page, loopback.answer(&never))
        })
        .await
        .expect("the browser is answered at once");
        assert!(page.ends_with(PAGE_DONE), "{page}");
        assert_eq!(answer.unwrap().unwrap().code(), Some("abc"));
        drop(idle);
    }

    /// It is closed at once. Were it left to the time a request head may take, the others would be closed
    /// with it.
    #[tokio::test]
    async fn the_oldest_connection_gives_way() {
        use tokio::io::AsyncReadExt as _;

        let loopback = Loopback::open(State::from_value(STATE)).await.unwrap();
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, loopback.port()));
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
    async fn an_error_answer_gets_the_error_page() {
        let (shared, mut receiver) = shared();
        let response = respond(
            &shared,
            &get(&format!("/?error=access_denied&state={STATE}")),
        );
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, PAGE_ERROR);
        assert!(matches!(receiver.try_recv().unwrap(), Callback::Error(_)));
    }

    #[tokio::test]
    async fn an_answer_nobody_waits_for_still_gets_its_page() {
        let (shared, receiver) = shared();
        drop(receiver);
        let response = respond(&shared, &get(&format!("/?code=abc&state={STATE}")));
        assert_eq!(body(response).await, PAGE_DONE);
    }

    #[tokio::test]
    async fn other_requests_change_nothing() {
        let (shared, mut receiver) = shared();
        let cases = [
            (
                Method::POST,
                format!("/?code=abc&state={STATE}"),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::HEAD,
                format!("/?code=abc&state={STATE}"),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::GET,
                "/favicon.ico".to_owned(),
                StatusCode::NOT_FOUND,
            ),
            (
                Method::GET,
                "/?code=abc&state=wrong".to_owned(),
                StatusCode::BAD_REQUEST,
            ),
            (
                Method::GET,
                format!("/?code=a&code=b&state={STATE}"),
                StatusCode::BAD_REQUEST,
            ),
            (
                Method::GET,
                format!("/?state={STATE}"),
                StatusCode::BAD_REQUEST,
            ),
        ];
        for (method, target, status) in cases {
            let request = Request::builder()
                .method(method.clone())
                .uri(&target)
                .body(())
                .unwrap();
            let response = respond(&shared, &request);
            assert_eq!(response.status(), status, "{method} {target}");
            assert_eq!(body(response).await, PAGE_OTHER);
        }
        assert!(
            receiver.try_recv().is_err(),
            "nothing was taken as the answer"
        );
    }

    #[test]
    fn every_page_is_static_english_html_that_loads_nothing() {
        for body in [PAGE_DONE, PAGE_ERROR, PAGE_ALREADY, PAGE_OTHER] {
            assert!(body.starts_with("<!DOCTYPE html>"));
            assert!(body.contains("<html lang=\"en\">"));
            for forbidden in [
                "<script", "<a ", "<img", "<link", "src=", "href=", "url(", "@import", "http",
            ] {
                assert!(!body.contains(forbidden), "{forbidden} in {body}");
            }
        }
    }

    #[test]
    fn every_page_is_sent_with_protective_headers() {
        let response = page(StatusCode::OK, PAGE_DONE);
        let headers = response.headers();
        assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], CSP);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(headers[header::CONNECTION], "close");
    }
}
