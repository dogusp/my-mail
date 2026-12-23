//! A small internet on this computer: a name server and a web server for every name, both ready to misbehave.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    reason = "each test program uses a part of it, and a fake that breaks fails the test"
)]

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_key_lookup::{KeyLookup, TestNetwork};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

/// What the name server knows of a name. It says of any other that there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    Here,
    /// Only by the newer kind of address.
    HereByV6,
    /// It is there, without an address.
    Empty,
    /// No answer to a question for it.
    Silent,
    /// Something is wrong with the name server.
    Broken,
}

/// What the web server says to one address.
#[derive(Debug, Clone)]
pub enum Page {
    File(Vec<u8>),
    Status(u16),
    To(String),
    /// The same, after this long.
    SlowlyTo(String, Duration),
    /// More than anybody reads.
    Endless,
    Silent,
}

#[derive(Default)]
pub struct State {
    pub names: HashMap<String, Name>,
    /// `example.org/path?query` to what is there.
    pub pages: HashMap<String, Page>,
    /// Every request, with its body.
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Internet {
    pub state: Arc<Mutex<State>>,
    pub network: TestNetwork,
}

impl Internet {
    pub async fn new(names: &[(&str, Name)]) -> Self {
        let state = State {
            names: names
                .iter()
                .map(|(name, is)| ((*name).to_owned(), *is))
                .collect(),
            ..State::default()
        };
        let state = Arc::new(Mutex::new(state));
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let root = params.self_signed(&key).unwrap().der().to_vec();
        let issuer = Issuer::new(params, key);

        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dns = socket.local_addr().unwrap();
        tokio::spawn(answer_names(socket, Arc::clone(&state)));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let web = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, acceptor(&issuer), Arc::clone(&state)));
        let network = TestNetwork {
            dns,
            web,
            private: vec!["inside.example.net".into()],
            root,
        };
        Self { state, network }
    }

    /// The domain has a name for its keys.
    pub async fn usual() -> Self {
        Self::new(&[
            ("openpgpkey.example.org", Name::Here),
            ("example.org", Name::Here),
        ])
        .await
    }

    pub fn put(&self, address: &str, page: Page) {
        self.state
            .lock()
            .unwrap()
            .pages
            .insert(address.to_owned(), page);
    }

    /// Every request since the last time.
    pub fn requests(&self) -> Vec<String> {
        std::mem::take(&mut self.state.lock().unwrap().requests)
    }

    /// The first line of each, with its host.
    pub fn asked(&self) -> Vec<String> {
        let line = |request: String| {
            let host = header(&request, "host").unwrap();
            let mut words = request.split(' ');
            format!("{} {host}{}", words.next().unwrap(), words.next().unwrap())
        };
        self.requests().into_iter().map(line).collect()
    }

    pub fn lookup(&self) -> KeyLookup {
        KeyLookup::for_tests(self.network.clone(), Duration::from_secs(2)).unwrap()
    }
}

pub fn header(request: &str, name: &str) -> Option<String> {
    request.lines().skip(1).find_map(|line| {
        let (own, value) = line.split_once(": ")?;
        own.eq_ignore_ascii_case(name).then(|| value.to_owned())
    })
}

fn acceptor(issuer: &Issuer<'_, KeyPair>) -> TlsAcceptor {
    let names = [
        "example.org",
        "*.example.org",
        "*.example.net",
        "keys.openpgp.org",
    ];
    let params = CertificateParams::new(names.map(str::to_owned).to_vec()).unwrap();
    let key = KeyPair::generate().unwrap();
    let certificate = params.signed_by(&key, issuer).unwrap();
    let key = PrivatePkcs8KeyDer::from(key.serialize_der());
    let certificates = vec![CertificateDer::from(certificate.der().to_vec())];
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certificates, key.into())
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

async fn answer_names(socket: UdpSocket, state: Arc<Mutex<State>>) {
    let mut buffer = [0; 1500];
    loop {
        let (length, from): (usize, SocketAddr) = socket.recv_from(&mut buffer).await.unwrap();
        let question = &buffer[..length];
        let (mut at, mut labels) = (12, Vec::new());
        while question[at] != 0 {
            let end = at + 1 + usize::from(question[at]);
            labels.push(String::from_utf8(question[at + 1..end].to_vec()).unwrap());
            at = end;
        }
        let kind = question[at + 2];
        let name = state.lock().unwrap().names.get(&labels.join(".")).copied();
        let (code, data): (u8, &[u8]) = match (name, kind) {
            (Some(Name::Silent), _) => continue,
            (Some(Name::Broken), _) => (2, &[]),
            (Some(Name::Here), 1) => (0, &[127, 0, 0, 1]),
            (Some(Name::HereByV6), 28) => (0, &[0; 16]),
            (Some(_), _) => (0, &[]),
            (None, _) => (3, &[]),
        };
        let count = u8::from(!data.is_empty());
        let is_no = u8::from(data.is_empty() && code != 2);
        let mut answer = question[..2].to_vec();
        answer.extend([0x81, 0x80 | code, 0, 1, 0, count, 0, is_no, 0, 0]);
        answer.extend(&question[12..at + 5]);
        if count == 1 {
            let length = u8::try_from(data.len()).unwrap();
            answer.extend([0xc0, 12, 0, kind, 0, 1, 0, 0, 0, 60, 0, length]);
            answer.extend(data);
        }
        if is_no == 1 {
            // The SOA record that makes a no a proper one.
            answer.extend([0, 0, 6, 0, 1, 0, 0, 0, 60, 0, 22, 0, 0]);
            answer.extend([0; 20]);
        }
        socket.send_to(&answer, from).await.unwrap();
    }
}

async fn serve(listener: TcpListener, acceptor: TlsAcceptor, state: Arc<Mutex<State>>) {
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (acceptor, state) = (acceptor.clone(), Arc::clone(&state));
        tokio::spawn(async move {
            let Ok(mut stream) = acceptor.accept(stream).await else {
                return;
            };
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                match stream.read_u8().await {
                    Ok(byte) => request.push(byte),
                    Err(_) => return,
                }
            }
            let mut request = String::from_utf8(request).unwrap();
            let length = header(&request, "content-length").map_or(0, |one| one.parse().unwrap());
            let mut body = vec![0; length];
            stream.read_exact(&mut body).await.unwrap();
            request.push_str(&String::from_utf8(body).unwrap());
            let host = header(&request, "host").unwrap();
            let address = format!("{host}{}", request.split(' ').nth(1).unwrap());
            let page = {
                let mut state = state.lock().unwrap();
                state.requests.push(request);
                state.pages.get(&address).cloned()
            };
            let (status, more, body) = match page {
                None => (404, String::new(), b"no".to_vec()),
                Some(Page::File(body)) => (200, String::new(), body),
                Some(Page::Status(status)) => (status, String::new(), Vec::new()),
                Some(Page::To(target)) => (302, format!("Location: {target}\r\n"), Vec::new()),
                Some(Page::SlowlyTo(target, wait)) => {
                    tokio::time::sleep(wait).await;
                    (302, format!("Location: {target}\r\n"), Vec::new())
                }
                Some(Page::Endless) => {
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 x\r\nConnection: close\r\n\r\n")
                        .await;
                    while stream.write_all(&[0xc6; 4096]).await.is_ok() {}
                    return;
                }
                Some(Page::Silent) => {
                    tokio::time::sleep(Duration::from_mins(5)).await;
                    return;
                }
            };
            let length = body.len();
            let head = format!(
                "HTTP/1.1 {status} x\r\nContent-Length: {length}\r\nConnection: close\r\nSet-Cookie: a=b\r\n{more}\r\n"
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
        });
    }
}
