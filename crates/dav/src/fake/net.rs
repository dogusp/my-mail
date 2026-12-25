//! The network of the fake server: a name server, a certificate authority, and HTTP over TLS.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

const A: u16 = 1;
const TXT: u16 = 16;
const SRV: u16 = 33;

type Records = Arc<Mutex<HashMap<(String, u16), Vec<Vec<u8>>>>>;

/// The names of the tests' internet.
#[derive(Clone)]
pub(super) struct Names {
    records: Records,
    pub(super) address: SocketAddr,
}

impl Names {
    /// They are answered for as long as `tasks` runs.
    pub(super) async fn start(tasks: &mut JoinSet<()>) -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = socket.local_addr().unwrap();
        let records = Records::default();
        tasks.spawn(answer(socket, Arc::clone(&records)));
        Self { records, address }
    }

    fn add(&self, name: &str, kind: u16, data: Vec<u8>) {
        let mut records = self.records.lock().unwrap_or_else(PoisonError::into_inner);
        records
            .entry((name.to_owned(), kind))
            .or_default()
            .push(data);
    }

    pub(super) fn host(&self, name: &str, address: [u8; 4]) {
        self.records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(name.to_owned(), A));
        self.add(name, A, address.to_vec());
    }

    pub(super) fn service(&self, name: &str, port: u16, host: &str) {
        let mut data = vec![0, 1, 0, 1];
        data.extend(port.to_be_bytes());
        data.extend(labels(host));
        self.add(name, SRV, data);
    }

    pub(super) fn text(&self, name: &str, text: &str) {
        let mut data = vec![u8::try_from(text.len()).unwrap()];
        data.extend(text.as_bytes());
        self.add(name, TXT, data);
    }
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

async fn answer(socket: UdpSocket, records: Records) {
    let mut buffer = [0; 1500];
    while let Ok((length, from)) = socket.recv_from(&mut buffer).await {
        let question = &buffer[..length];
        let mut at = 12;
        let mut names = Vec::new();
        while question[at] != 0 {
            let end = at + 1 + usize::from(question[at]);
            names.push(String::from_utf8_lossy(&question[at + 1..end]).into_owned());
            at = end;
        }
        let name = names.join(".").to_lowercase();
        let kind = u16::from_be_bytes([question[at + 1], question[at + 2]]);
        let end = at + 5;
        let (found, exists) = {
            let records = records.lock().unwrap_or_else(PoisonError::into_inner);
            let found = records.get(&(name.clone(), kind)).cloned();
            (
                found.unwrap_or_default(),
                records.keys().any(|(known, _)| *known == name),
            )
        };
        let mut reply = question[..2].to_vec();
        // An answer to a recursive question; 3 says that there is no such name.
        reply.extend([0x81, if exists { 0x80 } else { 0x83 }, 0, 1]);
        reply.extend(u16::try_from(found.len()).unwrap().to_be_bytes());
        reply.extend([0, u8::from(found.is_empty()), 0, 0]);
        reply.extend(&question[12..end]);
        for data in &found {
            reply.extend([0xc0, 12]);
            reply.extend(kind.to_be_bytes());
            reply.extend([0, 1, 0, 0, 0, 60]);
            reply.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            reply.extend(data);
        }
        if found.is_empty() {
            // How long "no" counts (SOA).
            let mut data = vec![0, 0];
            data.extend([0; 16]);
            data.extend(60_u32.to_be_bytes());
            reply.extend([0, 0, 6, 0, 1, 0, 0, 0, 60]);
            reply.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            reply.extend(data);
        }
        let _ = socket.send_to(&reply, from).await;
    }
}

/// A certificate authority with a server that has `names`. With it: the authority's certificate.
pub(super) fn certificate(names: &[&str]) -> (TlsAcceptor, Vec<u8>) {
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "The tests' root");
    let key = KeyPair::generate().unwrap();
    let root = params.self_signed(&key).unwrap().der().to_vec();
    let issuer = Issuer::new(params, key);

    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    let key = KeyPair::generate().unwrap();
    let own = CertificateParams::new(names)
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let key = PrivatePkcs8KeyDer::from(key.serialize_der());
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(own.der().to_vec())], key.into())
        .unwrap();
    (TlsAcceptor::from(Arc::new(config)), root)
}

/// A request as it arrived.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// `PUT`.
    pub method: String,
    /// The host that was meant.
    pub host: String,
    /// The path, as it was sent.
    pub path: String,
    /// The headers, with their names in small letters.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: String,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} {}{}", self.method, self.host, self.path)
    }
}

impl Request {
    /// A header by its name in small letters.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find_map(|(known, value)| (known == name).then_some(&**value))
    }
}

/// What is sent back.
#[derive(Debug, Clone, Default)]
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
    /// Send only as many bytes of it all, then end the connection.
    pub(super) cut: Option<usize>,
    pub(super) wait: Duration,
}

/// Serves until it is ended from outside.
pub(super) async fn serve<F>(listener: TcpListener, acceptor: TlsAcceptor, handle: F)
where
    F: Fn(Request) -> Option<Response> + Clone + Send + Sync + 'static,
{
    while let Ok((stream, _)) = listener.accept().await {
        let (acceptor, handle) = (acceptor.clone(), handle.clone());
        tokio::spawn(async move {
            if let Ok(stream) = acceptor.accept(stream).await {
                let _ = talk(stream, handle).await;
            }
        });
    }
}

/// Puts encryption in front of a server that has none: all that arrives goes to `port` of this computer, as it is.
pub(super) async fn pass_on(listener: TcpListener, acceptor: TlsAcceptor, port: u16) {
    while let Ok((stream, _)) = listener.accept().await {
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let (Ok(mut outside), Ok(mut inside)) = tokio::join!(
                acceptor.accept(stream),
                TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            ) else {
                return;
            };
            let _ = tokio::io::copy_bidirectional(&mut outside, &mut inside).await;
        });
    }
}

async fn talk<S, F>(mut stream: S, handle: F) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(Request) -> Option<Response>,
{
    let mut buffer = Vec::new();
    loop {
        let end = loop {
            if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                break at;
            }
            if stream.read_buf(&mut buffer).await? == 0 {
                return Ok(());
            }
        };
        let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
        buffer.drain(..end + 4);
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, path) = (first.next(), first.next());
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        let header = |name: &str| {
            headers
                .iter()
                .find_map(|(known, value)| (known == name).then(|| value.clone()))
        };
        let length: usize = header("content-length")
            .and_then(|length| length.parse().ok())
            .unwrap_or(0);
        while buffer.len() < length {
            if stream.read_buf(&mut buffer).await? == 0 {
                return Ok(());
            }
        }
        let body = buffer.drain(..length).collect::<Vec<u8>>();
        let request = Request {
            method: method.unwrap_or_default().to_owned(),
            host: header("host")
                .unwrap_or_default()
                .split(':')
                .next()
                .unwrap_or_default()
                .to_owned(),
            path: path.unwrap_or_default().to_owned(),
            body: String::from_utf8_lossy(&body).into_owned(),
            headers,
        };
        // Without a response the connection ends.
        let Some(response) = handle(request) else {
            return Ok(());
        };
        tokio::time::sleep(response.wait).await;
        let mut bytes = format!("HTTP/1.1 {} Fake\r\n", response.status).into_bytes();
        for (name, value) in &response.headers {
            bytes.extend(format!("{name}: {value}\r\n").bytes());
        }
        bytes.extend(format!("content-length: {}\r\n\r\n", response.body.len()).bytes());
        bytes.extend(&response.body);
        if let Some(cut) = response.cut {
            stream.write_all(&bytes[..cut.min(bytes.len())]).await?;
            stream.flush().await?;
            return stream.shutdown().await;
        }
        stream.write_all(&bytes).await?;
        stream.flush().await?;
    }
}
