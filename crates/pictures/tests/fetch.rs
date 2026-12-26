//! Fetching pictures from a fake web server on this computer, over TLS.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use my_mail_pictures::{
    FetchError, Fetcher, Format, MAX_PICTURE_BYTES, PictureLoader, PictureProblem,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02";

/// A web server that answers each path with what the test says, and keeps the requests.
struct Server {
    address: SocketAddr,
    certificate: Vec<u8>,
    requests: Arc<Mutex<Vec<String>>>,
    connections: Arc<AtomicUsize>,
}

impl Server {
    async fn start(answer: fn(&str) -> Vec<u8>) -> Self {
        let names = ["a.example.com", "b.example.com"].map(str::to_owned);
        let made = rcgen::generate_simple_self_signed(names).unwrap();
        let certificate = made.cert.der().to_vec();
        let key = PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let (kept, counted) = (Arc::clone(&requests), Arc::clone(&connections));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let (acceptor, kept) = (acceptor.clone(), Arc::clone(&kept));
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = stream.read_u8().await else {
                            return;
                        };
                        request.push(byte);
                    }
                    let request = String::from_utf8(request).unwrap();
                    let path = request.split(' ').nth(1).unwrap().to_owned();
                    let is_first = {
                        let mut kept = kept.lock().unwrap();
                        kept.push(request);
                        kept.len() == 1
                    };
                    if path == "/hangs-up" || path == "/hangs-up-once" && is_first {
                        return;
                    }
                    if path == "/never" {
                        std::future::pending::<()>().await;
                    }
                    // The client may have hung up: it does on what is too large.
                    let _ = stream.write_all(&answer(&path)).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            address,
            certificate,
            requests,
            connections,
        }
    }

    fn fetcher(&self) -> Fetcher {
        let private = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), 0);
        let names = HashMap::from([
            ("a.example.com".to_owned(), vec![self.address]),
            ("b.example.com".to_owned(), vec![self.address]),
            ("other.example.com".to_owned(), vec![self.address]),
            ("router.example.com".to_owned(), vec![private]),
            ("mixed.example.com".to_owned(), vec![self.address, private]),
        ]);
        Fetcher::for_tests(names, self.address, &self.certificate).unwrap()
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn ok(body: &[u8]) -> Vec<u8> {
    let mut answer = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nset-cookie: id=1\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend(body);
    answer
}

fn redirect(to: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\nset-cookie: id=1\r\ncontent-length: 0\r\n\r\n")
        .into_bytes()
}

fn answer(path: &str) -> Vec<u8> {
    match path {
        "/a.png" => ok(PNG),
        "/page" => ok(b"<html>"),
        "/bomb" => {
            let mut bytes = PNG.to_vec();
            bytes[16..24].fill(0x7f);
            ok(&bytes)
        }
        "/moved" => redirect("/a.png"),
        "/elsewhere" => redirect("http://b.example.com/a.png"),
        "/router" => redirect("https://192.168.1.1/reboot"),
        "/named-router" => redirect("https://router.example.com/reboot"),
        "/file" => redirect("file:///etc/hostname"),
        "/loop" => redirect("/loop"),
        "/nowhere" => b"HTTP/1.1 302 Found\r\ncontent-length: 0\r\n\r\n".to_vec(),
        "/announced" => format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
            MAX_PICTURE_BYTES + 1
        )
        .into_bytes(),
        "/endless" => {
            let mut answer = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
            answer.resize(MAX_PICTURE_BYTES + 100, 0);
            answer
        }
        "/packed" => {
            b"HTTP/1.1 200 OK\r\ncontent-encoding: gzip\r\ncontent-length: 4\r\n\r\n\x1f\x8b\x08\0"
                .to_vec()
        }
        "/cut" => b"HTTP/1.1 200 OK\r\ncontent-length: 50\r\n\r\n\x89PNG".to_vec(),
        _ => b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec(),
    }
}

#[tokio::test]
async fn a_picture_comes_whole_and_the_request_says_nothing_about_the_reader() {
    let server = Server::start(answer).await;
    let fetcher = server.fetcher();
    for url in [
        "https://a.example.com/a.png",
        "http://a.example.com/a.png",
        "https://a.example.com/moved",
        "https://a.example.com/elsewhere",
    ] {
        let picture = fetcher.fetch(url).await.unwrap();
        assert_eq!((picture.format(), picture.size()), (Format::Png, (3, 2)));
        assert_eq!(picture.bytes(), PNG);
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 6);
    for request in requests {
        let request = request.to_lowercase();
        for name in ["cookie", "referer", "origin", "my-mail", "authorization"] {
            assert!(!request.contains(name), "{name} in {request}");
        }
        assert!(request.contains("\r\naccept-language: en\r\n"), "{request}");
        assert!(!request.contains("accept-encoding"), "{request}");
    }
}

#[tokio::test]
async fn what_is_no_picture_or_too_large_is_refused() {
    let server = Server::start(answer).await;
    let fetcher = server.fetcher();
    for (path, error) in [
        ("missing", FetchError::Status(404)),
        ("page", FetchError::Picture(PictureProblem::Unknown)),
        ("bomb", FetchError::Picture(PictureProblem::TooLarge)),
        ("packed", FetchError::Picture(PictureProblem::Unknown)),
        ("announced", FetchError::TooLarge),
        ("endless", FetchError::TooLarge),
        ("nowhere", FetchError::Status(302)),
        ("loop", FetchError::Redirects),
        ("cut", FetchError::Unreachable),
    ] {
        let url = format!("https://a.example.com/{path}");
        assert_eq!(fetcher.fetch(&url).await, Err(error), "{path}");
    }
}

#[tokio::test]
async fn the_users_own_network_is_never_asked() {
    let server = Server::start(answer).await;
    let fetcher = server.fetcher();
    for (url, error) in [
        ("https://127.0.0.1/a.png", FetchError::Address),
        ("https://router.lan/a.png", FetchError::Address),
        ("https://user:x@a.example.com/a.png", FetchError::Address),
        ("ftp://a.example.com/a.png", FetchError::Address),
        ("my-mail-cid:a", FetchError::Address),
        ("https://router.example.com/", FetchError::PrivateServer),
        ("https://mixed.example.com/", FetchError::PrivateServer),
    ] {
        assert_eq!(fetcher.fetch(url).await, Err(error), "{url}");
    }
    assert_eq!(server.connections.load(Ordering::SeqCst), 0);
    for (path, error) in [
        ("router", FetchError::Address),
        ("file", FetchError::Address),
        ("named-router", FetchError::PrivateServer),
    ] {
        let url = format!("https://a.example.com/{path}");
        assert_eq!(fetcher.fetch(&url).await, Err(error), "{path}");
    }
}

#[tokio::test]
async fn a_server_that_cannot_be_trusted_or_reached_gives_nothing() {
    let server = Server::start(answer).await;
    let fetcher = server.fetcher();
    // The certificate is not for this name; the other name does not exist.
    for host in ["other.example.com", "unknown.example.com"] {
        let url = format!("https://{host}/a.png");
        assert_eq!(fetcher.fetch(&url).await, Err(FetchError::Unreachable));
    }
    assert_eq!(server.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_server_that_never_answers_is_given_up() {
    let server = Server::start(answer).await;
    let fetcher = server.fetcher();
    fetcher.fetch("https://a.example.com/a.png").await.unwrap();
    let waiting = tokio::spawn(async move { fetcher.fetch("https://a.example.com/never").await });
    while server.requests().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::pause();
    assert_eq!(waiting.await.unwrap(), Err(FetchError::Timeout));
}

/// A server closes a connection it kept open whenever it likes, also just when it is asked again.
#[tokio::test]
async fn a_server_that_hangs_up_is_asked_once_more() {
    for (path, expected) in [
        ("hangs-up-once", Err(FetchError::Status(404))),
        ("hangs-up", Err(FetchError::Unreachable)),
    ] {
        let server = Server::start(answer).await;
        let url = format!("https://a.example.com/{path}");
        let result = server.fetcher().fetch(&url).await.map(|_| ());
        assert_eq!((result, server.requests().len()), (expected, 2), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_loader_answers_on_its_own_thread_until_it_is_told_not_to() {
    let server = Server::start(answer).await;
    let loader = PictureLoader::new(server.fetcher());
    let (sender, results) = mpsc::channel();
    let load = |path: &str| {
        let sender = sender.clone();
        loader
            .load(format!("https://a.example.com/{path}"), move |result| {
                let name = std::thread::current().name().map(str::to_owned);
                sender.send((name, result.map(|p| p.size()))).unwrap();
            })
            .unwrap()
    };
    let first = load("a.png");
    let wait = Duration::from_secs(10);
    let name = Some("my-mail-pictures".to_owned());
    assert_eq!(
        results.recv_timeout(wait).unwrap(),
        (name.clone(), Ok((3, 2)))
    );
    drop(first);

    let cancelled = load("never");
    let end = Instant::now() + wait;
    while server.requests().len() < 2 {
        let told = results.try_recv();
        assert!(told.is_err() && Instant::now() < end, "{told:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(cancelled);
    let failed = load("missing");
    assert_eq!(
        results.recv_timeout(wait).unwrap(),
        (name, Err(FetchError::Status(404)))
    );
    drop(failed);

    // The thread ends with the loader, and what was on its way reports nothing.
    let _pending = load("never");
    drop(loader);
    drop(sender);
    assert_eq!(
        results.recv_timeout(wait),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn the_apps_own_fetcher_can_be_made() {
    let fetcher = Fetcher::new().unwrap();
    assert!(!format!("{fetcher:?}").contains("example"));
}
