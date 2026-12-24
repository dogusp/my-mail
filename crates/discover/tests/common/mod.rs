//! A small internet on this computer: a name server, a web server and mail servers, all of them ready
//! to misbehave. Shared by the crate's own tests and those in `tests/`.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    reason = "each test program uses a part of it, and a fake that breaks fails the test"
)]

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream, UdpSocket};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

pub const PASSWORD: &str = "correct horse";

const A: u16 = 1;
const MX: u16 = 15;
const SRV: u16 = 33;

/// A certificate authority and what it signs.
pub struct Authority {
    issuer: Issuer<'static, KeyPair>,
    pub der: Vec<u8>,
}

impl Authority {
    pub fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name.push(DnType::CommonName, name);
        let key = KeyPair::generate().unwrap();
        let der = params.self_signed(&key).unwrap().der().to_vec();
        Self {
            issuer: Issuer::new(params, key),
            der,
        }
    }

    pub fn server(&self, names: &[&str]) -> TlsAcceptor {
        self.server_until(names, None)
    }

    pub fn server_until(&self, names: &[&str], end: Option<(i32, u8, u8)>) -> TlsAcceptor {
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(names).unwrap();
        if let Some((year, month, day)) = end {
            params.not_after = rcgen::date_time_ymd(year, month, day);
        }
        let certificate = params.signed_by(&key, &self.issuer).unwrap();
        let key = PrivatePkcs8KeyDer::from(key.serialize_der());
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(certificate.der().to_vec())],
                key.into(),
            )
            .unwrap();
        TlsAcceptor::from(Arc::new(config))
    }
}

/// What the web server says to one address.
#[derive(Clone)]
pub enum Page {
    File(Vec<u8>),
    Status(u16),
    To(String),
    /// To another address, but only after a while.
    SlowlyTo(String, Duration),
    /// A file without an end; counts the bytes that were taken.
    Endless(Arc<AtomicUsize>),
    /// Never an answer.
    Silent,
}

#[derive(Default)]
pub struct State {
    /// `(name, type)` to the data of its records.
    records: HashMap<(String, u16), Vec<Vec<u8>>>,
    pages: HashMap<String, Page>,
    /// Every question, as `name type`.
    pub questions: Vec<String>,
    /// Every request to the web server, whole.
    pub requests: Vec<String>,
    /// The name server is there and never answers.
    pub is_dns_silent: bool,
}

/// The name server and the web server.
#[derive(Clone)]
pub struct Internet {
    state: Arc<Mutex<State>>,
    pub dns: SocketAddr,
    pub ports: HashMap<u16, u16>,
    pub root: Arc<Authority>,
    /// Keeps the ports nobody listens at from everybody else on this computer.
    _nobody: Arc<Vec<TcpSocket>>,
}

impl Internet {
    /// Without any domain. The web server has a certificate for every name of these tests.
    pub async fn new() -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let root = Arc::new(Authority::new("The tests' root"));

        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dns = socket.local_addr().unwrap();
        tokio::spawn(answer_names(socket, Arc::clone(&state)));

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut ports = HashMap::new();
        ports.insert(443, listener.local_addr().unwrap().port());
        let acceptor = root.server(&[
            "example.org",
            "*.example.org",
            "example.net",
            "*.example.net",
            "xn--mnchen-3ya.example",
            "*.xn--mnchen-3ya.example",
            "v1.ispdb.net",
        ]);
        tokio::spawn(serve_pages(listener, acceptor, Arc::clone(&state)));

        // Nobody is at the mail ports until a test puts a server there.
        let mut nobody = Vec::new();
        for port in [993, 143, 465, 587, 1143, 1025] {
            let socket = closed_port();
            ports.insert(port, socket.local_addr().unwrap().port());
            nobody.push(socket);
        }
        Self {
            state,
            dns,
            ports,
            root,
            _nobody: Arc::new(nobody),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn record(&self, name: &str, kind: u16, data: Vec<u8>) {
        let mut state = self.state();
        let records = state.records.entry((name.to_owned(), kind)).or_default();
        records.push(data);
    }

    pub fn address(&self, name: &str, address: [u8; 4]) {
        self.record(name, A, address.to_vec());
    }

    /// The name leads to the fake servers.
    pub fn here(&self, name: &str) {
        self.address(name, [127, 0, 0, 1]);
    }

    pub fn mail_server(&self, domain: &str, preference: u16, host: &str) {
        let mut data = preference.to_be_bytes().to_vec();
        data.extend(labels(host));
        self.record(domain, MX, data);
    }

    pub fn service(&self, name: &str, (priority, weight, port): (u16, u16, u16), host: &str) {
        let mut data = Vec::new();
        for number in [priority, weight, port] {
            data.extend(number.to_be_bytes());
        }
        data.extend(labels(host));
        self.record(name, SRV, data);
    }

    /// What the web server says to `https://<address>`; the host leads to it from then on.
    pub fn page(&self, address: &str, page: Page) {
        let host = address.split('/').next().unwrap();
        let is_known = self.state().records.contains_key(&(host.to_owned(), A));
        if !is_known {
            self.here(host);
        }
        self.state().pages.insert(address.to_owned(), page);
    }

    /// Puts a mail server at a port, for every host.
    pub async fn mail(&mut self, port: u16, server: Mail) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        self.ports
            .insert(port, listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(server.clone().serve(stream));
            }
        });
    }
}

/// A port nobody listens at, for as long as the socket is kept: one that was given back would soon belong to the server
/// of another test.
fn closed_port() -> TcpSocket {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    socket
}

fn labels(name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for label in name.split('.').filter(|label| !label.is_empty()) {
        bytes.push(u8::try_from(label.len()).unwrap());
        bytes.extend(label.as_bytes());
    }
    bytes.push(0);
    bytes
}

async fn answer_names(socket: UdpSocket, state: Arc<Mutex<State>>) {
    let mut buffer = [0; 1500];
    loop {
        let (length, from) = socket.recv_from(&mut buffer).await.unwrap();
        let question = &buffer[..length];
        let mut at = 12;
        let mut names = Vec::new();
        while question[at] != 0 {
            let end = at + 1 + usize::from(question[at]);
            names.push(String::from_utf8(question[at + 1..end].to_vec()).unwrap());
            at = end;
        }
        let name = names.join(".").to_lowercase();
        let kind = u16::from_be_bytes([question[at + 1], question[at + 2]]);
        let end = at + 5;
        let (records, exists) = {
            let mut state = state.lock().unwrap();
            state.questions.push(format!("{name} {kind}"));
            if state.is_dns_silent {
                continue;
            }
            let records = state.records.get(&(name.clone(), kind)).cloned();
            let exists = state.records.keys().any(|(known, _)| *known == name);
            (records.unwrap_or_default(), exists)
        };
        let mut answer = question[..2].to_vec();
        // An answer to a recursive question; 3 says that there is no such name.
        answer.extend([0x81, if exists { 0x80 } else { 0x83 }, 0, 1]);
        answer.extend(u16::try_from(records.len()).unwrap().to_be_bytes());
        answer.extend([0, u8::from(records.is_empty()), 0, 0]);
        answer.extend(&question[12..end]);
        for data in &records {
            answer.extend([0xc0, 12]);
            answer.extend(kind.to_be_bytes());
            answer.extend([0, 1, 0, 0, 0, 60]);
            answer.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            answer.extend(data);
        }
        if records.is_empty() {
            // The SOA record that makes a no a proper one.
            answer.extend([0, 0, 6, 0, 1, 0, 0, 0, 60, 0, 22, 0, 0]);
            answer.extend([0; 20]);
        }
        socket.send_to(&answer, from).await.unwrap();
    }
}

async fn serve_pages(listener: TcpListener, acceptor: TlsAcceptor, state: Arc<Mutex<State>>) {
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
            let request = String::from_utf8(request).unwrap();
            let path = request.split(' ').nth(1).unwrap();
            let host = request
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .strip_prefix("host: ")
                        .map(str::to_owned)
                })
                .unwrap();
            let page = {
                let mut state = state.lock().unwrap();
                let page = state.pages.get(&format!("{host}{path}")).cloned();
                state.requests.push(request);
                page
            };
            let (status, more, body) = match page {
                None => (404, String::new(), b"<html>no</html>".to_vec()),
                Some(Page::File(body)) => (200, String::new(), body),
                Some(Page::Status(status)) => (status, String::new(), Vec::new()),
                Some(Page::To(target)) => (302, format!("Location: {target}\r\n"), Vec::new()),
                Some(Page::SlowlyTo(target, wait)) => {
                    tokio::time::sleep(wait).await;
                    (302, format!("Location: {target}\r\n"), Vec::new())
                }
                Some(Page::Endless(taken)) => {
                    let head = b"HTTP/1.1 200 x\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(head).await;
                    while stream.write_all(&[b' '; 4096]).await.is_ok() {
                        taken.fetch_add(4096, Ordering::SeqCst);
                    }
                    return;
                }
                Some(Page::Silent) => {
                    tokio::time::sleep(Duration::from_mins(5)).await;
                    return;
                }
            };
            let head = format!(
                "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n{more}\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
        });
    }
}

/// A settings file with these servers.
pub fn settings_file(incoming: &str, outgoing: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\"?><clientConfig version=\"1.1\"><emailProvider id=\"x\">\
         <incomingServer type=\"imap\"><hostname>{incoming}</hostname><port>993</port>\
         <socketType>SSL</socketType><username>%EMAILLOCALPART%</username>\
         <authentication>password-cleartext</authentication></incomingServer>\
         <outgoingServer type=\"smtp\"><hostname>{outgoing}</hostname><port>587</port>\
         <socketType>STARTTLS</socketType><username>%EMAILADDRESS%</username>\
         <authentication>password-cleartext</authentication></outgoingServer>\
         </emailProvider></clientConfig>"
    )
    .into_bytes()
}

/// How a mail server speaks TLS.
#[derive(Clone)]
pub enum Tls {
    /// From the first byte.
    First(TlsAcceptor),
    /// After `STARTTLS`.
    Later(TlsAcceptor),
    /// Not at all; `STARTTLS` is not offered.
    Never,
    /// It says yes to `STARTTLS` and more behind it, before the encryption.
    Injects,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Imap,
    Smtp,
}

/// What a mail server heard, with the encryption it was in.
#[derive(Default)]
pub struct Heard {
    /// Every line, and whether it came encrypted.
    pub lines: Vec<(String, bool)>,
    /// Every user name and password that was tried.
    pub sign_ins: Vec<(String, String)>,
}

/// A mail server that knows how to greet and to let in, or not.
#[derive(Clone)]
pub struct Mail {
    protocol: Protocol,
    pub tls: Tls,
    pub greeting: &'static str,
    /// What it says to a user and a password that are not the right ones. `None`: nothing, ever.
    pub refusal: Option<&'static str>,
    /// The only user it knows.
    pub user: &'static str,
    /// Its password.
    pub password: &'static str,
    /// The ways to sign in it offers.
    pub mechanisms: &'static str,
    /// What `LIST` says, without the line that ends it.
    pub folders: &'static str,
    pub heard: Arc<Mutex<Heard>>,
}

impl Mail {
    pub fn imap(tls: Tls) -> Self {
        Self {
            protocol: Protocol::Imap,
            tls,
            greeting: "* OK ready\r\n",
            refusal: Some("NO [AUTHENTICATIONFAILED] Authentication failed"),
            user: "ann@example.org",
            password: PASSWORD,
            mechanisms: "AUTH=PLAIN SASL-IR",
            folders: "* LIST () \"/\" INBOX\r\n",
            heard: Arc::default(),
        }
    }

    pub fn smtp(tls: Tls) -> Self {
        Self {
            protocol: Protocol::Smtp,
            greeting: "220 mail.example.org ready\r\n",
            refusal: Some("535 5.7.8 Authentication failed"),
            mechanisms: "AUTH PLAIN",
            ..Self::imap(tls)
        }
    }

    pub fn refusing(mut self, refusal: &'static str) -> Self {
        self.refusal = Some(refusal);
        self
    }

    pub fn sign_ins(&self) -> Vec<(String, String)> {
        self.heard.lock().unwrap().sign_ins.clone()
    }

    pub async fn serve(self, mut stream: TcpStream) {
        match &self.tls {
            Tls::First(acceptor) => {
                if let Ok(stream) = acceptor.accept(stream).await {
                    self.talk(stream, true, true).await;
                }
            }
            Tls::Later(acceptor) => {
                if self.talk(&mut stream, false, true).await
                    && let Ok(stream) = acceptor.accept(stream).await
                {
                    self.talk(stream, true, false).await;
                }
            }
            Tls::Never | Tls::Injects => {
                self.talk(stream, false, true).await;
            }
        }
    }

    fn features(&self, is_encrypted: bool) -> String {
        let more = match (&self.tls, is_encrypted) {
            (Tls::Later(_) | Tls::Injects, false) => "STARTTLS",
            (_, true) => self.mechanisms,
            _ => "",
        };
        match self.protocol {
            Protocol::Imap => format!("* CAPABILITY IMAP4rev1 {more}\r\n"),
            Protocol::Smtp if more.is_empty() => "250-mail.example.org\r\n".to_owned(),
            Protocol::Smtp => format!("250-mail.example.org\r\n250-{more}\r\n"),
        }
    }

    /// Whether `STARTTLS` was agreed on.
    async fn talk(
        &self,
        mut stream: impl AsyncRead + AsyncWrite + Unpin,
        is_encrypted: bool,
        greets: bool,
    ) -> bool {
        if greets && stream.write_all(self.greeting.as_bytes()).await.is_err() {
            return false;
        }
        while let Some(line) = line(&mut stream).await {
            self.heard
                .lock()
                .unwrap()
                .lines
                .push((line.clone(), is_encrypted));
            let (tag, command) = match self.protocol {
                Protocol::Imap => line.split_once(' ').unwrap(),
                Protocol::Smtp => ("", line.as_str()),
            };
            let word = command.split(' ').next().unwrap();
            let ok = match self.protocol {
                Protocol::Imap => format!("{tag} OK done\r\n"),
                Protocol::Smtp => "250 ok\r\n".to_owned(),
            };
            let answer = match word {
                "CAPABILITY" | "EHLO" => self.features(is_encrypted) + &ok,
                "STARTTLS" => {
                    let mut yes = match self.protocol {
                        Protocol::Imap => ok,
                        Protocol::Smtp => "220 go\r\n".to_owned(),
                    };
                    let injects = matches!(self.tls, Tls::Injects);
                    if injects {
                        yes.push_str("* OK [CAPABILITY AUTH=PLAIN] from the way\r\n");
                    }
                    if stream.write_all(yes.as_bytes()).await.is_err() {
                        return false;
                    }
                    if injects {
                        continue;
                    }
                    return true;
                }
                "AUTHENTICATE" | "AUTH" => match self.sign_in(command) {
                    None => {
                        tokio::time::sleep(Duration::from_mins(5)).await;
                        return false;
                    }
                    Some(answer) if self.protocol == Protocol::Imap => {
                        format!("{tag} {answer}\r\n")
                    }
                    Some(answer) => format!("{answer}\r\n"),
                },
                "LIST" => self.folders.to_owned() + &ok,
                "QUIT" => "221 bye\r\n".to_owned(),
                _ => ok,
            };
            if stream.write_all(answer.as_bytes()).await.is_err() {
                return false;
            }
        }
        false
    }

    /// `PLAIN` with everything in the first line.
    fn sign_in(&self, command: &str) -> Option<&'static str> {
        let words = command.rsplit(' ').next().unwrap();
        let words = String::from_utf8(BASE64.decode(words).unwrap()).unwrap();
        let mut words = words.split('\0').skip(1).map(str::to_owned);
        let (user, password) = (words.next().unwrap(), words.next().unwrap());
        let is_right = user == self.user && password == self.password;
        self.heard.lock().unwrap().sign_ins.push((user, password));
        match (is_right, self.protocol) {
            (true, Protocol::Imap) => Some("OK [CAPABILITY IMAP4rev1] welcome"),
            (true, Protocol::Smtp) => Some("235 2.7.0 welcome"),
            (false, _) => self.refusal,
        }
    }
}

async fn line(stream: &mut (impl AsyncRead + Unpin)) -> Option<String> {
    let mut line = Vec::new();
    loop {
        match stream.read_u8().await.ok()? {
            b'\n' => break,
            byte => line.push(byte),
        }
        // A handshake where words are expected.
        if line.len() > 10_000 {
            return None;
        }
    }
    let line = String::from_utf8(line).ok()?;
    line.contains(' ')
        .then(|| line.trim_end().to_owned())
        .or_else(|| Some(line.trim_end().to_owned()).filter(|line| line.is_ascii()))
        .filter(|line| !line.is_empty())
}
