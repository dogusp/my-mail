//! The way to a server: TCP, then TLS that verifies who is there.
//!
//! [`TlsClient::connect`] speaks TLS from the first byte (ports 993 and 465). For `STARTTLS` the
//! protocol's own client starts on a [`PlainStream`] and hands it to [`TlsClient::upgrade`]; a
//! `PlainStream` is no [`SecureStream`], and only that one signs in. There is no way to go on
//! without encryption and none past a certificate that does not match.

use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::Verifier;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::error::NetError;
use crate::host::Host;
use crate::reach::Reach;

/// How long making the TCP connection may take, all of the server's addresses together.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the TLS handshake may take.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// After how long the next address is tried beside the one that has not answered (RFC 8305).
const NEXT_ADDRESS_AFTER: Duration = Duration::from_millis(250);
/// The most addresses of one name that are tried.
const MAX_ADDRESSES: usize = 10;

/// The SHA-256 of a certificate, written as `AB:CD:…`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// The fingerprint of a certificate in DER.
    #[must_use]
    pub fn of(certificate: &[u8]) -> Self {
        Self(Sha256::digest(certificate).into())
    }

    /// A fingerprint that was kept as its bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Its bytes, to keep them.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, byte) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(":")?;
            }
            write!(f, "{byte:02X}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A text that is no fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a certificate fingerprint")]
pub struct InvalidFingerprint;

impl FromStr for Fingerprint {
    type Err = InvalidFingerprint;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut bytes = [0; 32];
        let mut parts = text.split(':');
        for byte in &mut bytes {
            let part = parts.next().ok_or(InvalidFingerprint)?;
            if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(InvalidFingerprint);
            }
            *byte = u8::from_str_radix(part, 16).map_err(|_| InvalidFingerprint)?;
        }
        if parts.next().is_some() {
            return Err(InvalidFingerprint);
        }
        Ok(Self(bytes))
    }
}

/// Whom the client believes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trust {
    /// The certificates this computer trusts, and the host's name in the certificate.
    #[default]
    System,
    /// Exactly this certificate, on this computer only (Proton Bridge makes its own), and only for a
    /// host that names this computer ([`Host::is_this_computer`]). The user saw the fingerprint and
    /// confirmed it once.
    Pinned(Fingerprint),
}

/// Makes secure connections. Cheap to clone.
#[derive(Clone)]
pub struct TlsClient {
    system: Arc<dyn ServerCertVerifier>,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for TlsClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsClient")
    }
}

impl TlsClient {
    /// Reads the certificates this computer trusts.
    ///
    /// # Errors
    ///
    /// [`NetError::NoRoots`] when there are none.
    pub async fn load() -> Result<Self, NetError> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let crypto = Arc::clone(&provider);
        // Reads a directory of files.
        let verifier = tokio::task::spawn_blocking(move || Verifier::new(crypto))
            .await
            .map_err(|_| NetError::NoRoots(rustls::Error::General("cancelled".to_owned())))?
            .map_err(NetError::NoRoots)?;
        Ok(Self {
            system: Arc::new(verifier),
            provider,
        })
    }

    /// Believes one certificate authority of the tests, and nobody else.
    ///
    /// # Errors
    ///
    /// [`NetError::NoRoots`] when it is no certificate.
    #[cfg(feature = "test-endpoints")]
    pub fn trusting(root: &[u8]) -> Result<Self, NetError> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from(root.to_vec()))
            .map_err(NetError::NoRoots)?;
        let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            Arc::clone(&provider),
        )
        .build()
        .map_err(|_| NetError::NoRoots(rustls::Error::General("no verifier".to_owned())))?;
        Ok(Self {
            system: verifier,
            provider,
        })
    }

    /// Connects and speaks TLS from the first byte. `reach` says which addresses the name may lead to;
    /// the certificate has to be for the name, whichever of them answers.
    ///
    /// # Errors
    ///
    /// Every [`NetError`] but the two of `STARTTLS`.
    pub async fn connect(
        &self,
        host: &Host,
        port: u16,
        reach: &Reach,
        trust: Trust,
    ) -> Result<SecureStream, NetError> {
        let plain = PlainStream::connect(host, port, reach).await?;
        self.handshake(plain, trust).await
    }

    /// Speaks TLS on a connection whose server answered `STARTTLS` with its yes.
    ///
    /// `unread` is what was already read behind that answer. A server says nothing there, so
    /// anything at all is an attack and ends the connection. Whatever was learned before (the
    /// greeting, the capabilities) has to be forgotten by the caller.
    ///
    /// # Errors
    ///
    /// [`NetError::Injected`], or what the handshake said.
    pub async fn upgrade(
        &self,
        plain: PlainStream,
        unread: &[u8],
        trust: Trust,
    ) -> Result<SecureStream, NetError> {
        if !unread.is_empty() {
            return Err(NetError::Injected);
        }
        self.handshake(plain, trust).await
    }

    async fn handshake(&self, plain: PlainStream, trust: Trust) -> Result<SecureStream, NetError> {
        // Both: a name that leads here all of a sudden is no program the user spoke of.
        let local = plain.host.is_this_computer() && plain.is_local();
        let pin = match trust {
            Trust::System => None,
            Trust::Pinned(_) if !local => return Err(NetError::PinNotLocal),
            Trust::Pinned(fingerprint) => Some(fingerprint),
        };
        let name = plain.host.server_name()?;
        let verifier = Arc::new(Recording {
            system: Arc::clone(&self.system),
            pin,
            seen: Mutex::new(None),
        });
        let config = ClientConfig::builder_with_provider(Arc::clone(&self.provider))
            // TLS 1.2 and 1.3.
            .with_safe_default_protocol_versions()
            .map_err(|error| NetError::Handshake(io::Error::other(error)))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::clone(&verifier) as Arc<dyn ServerCertVerifier>)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));
        match timeout(HANDSHAKE_TIMEOUT, connector.connect(name, plain.stream)).await {
            Err(_) => Err(NetError::Timeout),
            Ok(Ok(stream)) => {
                tracing::debug!(pinned = pin.is_some(), "a secure connection was made");
                Ok(SecureStream(Inner::Tls(Box::new(stream))))
            }
            Ok(Err(error)) => {
                let seen = verifier
                    .seen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                Err(NetError::from_handshake(error, seen, pin.is_some(), local))
            }
        }
    }
}

/// Verifies as the system does, or against one pinned certificate, and remembers the fingerprint
/// it refused. Handshake signatures are always checked: a certificate alone proves nothing.
#[derive(Debug)]
struct Recording {
    system: Arc<dyn ServerCertVerifier>,
    pin: Option<Fingerprint>,
    seen: Mutex<Option<Fingerprint>>,
}

impl ServerCertVerifier for Recording {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fingerprint = Fingerprint::of(end_entity);
        let result = match self.pin {
            Some(pin) if pin == fingerprint => Ok(ServerCertVerified::assertion()),
            Some(_) => Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            )),
            None => self.system.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            ),
        };
        if result.is_err() {
            *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(fingerprint);
        }
        result
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.system.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.system.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.system.supported_verify_schemes()
    }
}

/// A connection without encryption, for the few words before `STARTTLS`. It cannot sign in.
pub struct PlainStream {
    stream: TcpStream,
    host: Host,
    peer: SocketAddr,
}

impl fmt::Debug for PlainStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlainStream")
    }
}

impl PlainStream {
    /// Connects to the first of the server's addresses that answers. `reach` says which ones the name
    /// may lead to. One time limit counts for all of them together.
    ///
    /// # Errors
    ///
    /// [`NetError::Lookup`], [`NetError::NotPublic`], [`NetError::Unreachable`] or
    /// [`NetError::Timeout`].
    pub async fn connect(host: &Host, port: u16, reach: &Reach) -> Result<Self, NetError> {
        let connected = async {
            let addresses = reach.addresses(host, port, look_up).await?;
            first_of(addresses).await
        };
        let (stream, peer) = timeout(CONNECT_TIMEOUT, connected)
            .await
            .map_err(|_| NetError::Timeout)??;
        // Commands are small and waited for.
        stream.set_nodelay(true).map_err(NetError::Unreachable)?;
        Ok(Self {
            stream,
            host: host.clone(),
            peer,
        })
    }

    /// Whether the server is on this computer.
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.peer.ip().to_canonical().is_loopback()
    }
}

/// The addresses of a name, asked of the system.
async fn look_up(name: String) -> io::Result<Vec<IpAddr>> {
    #[cfg(feature = "test-endpoints")]
    my_mail_auth::guard::local_name(&name)?;
    let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
    Ok(found.map(|address| address.ip()).collect())
}

/// The first address that answers, each tried a moment after the one before it.
async fn first_of(found: Vec<SocketAddr>) -> Result<(TcpStream, SocketAddr), NetError> {
    let mut addresses = in_turns(found).into_iter();
    let mut attempts = JoinSet::new();
    let mut last = None;
    loop {
        if let Some(address) = addresses.next() {
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_address(address.ip());
            attempts.spawn(async move { Ok((TcpStream::connect(address).await?, address)) });
        }
        let more = addresses.len() > 0;
        tokio::select! {
            ended = attempts.join_next() => match ended {
                Some(Ok(Ok(connected))) => return Ok(connected),
                Some(Ok(Err(error))) => last = Some(error),
                Some(Err(_)) => {}
                None => {
                    return Err(match last {
                        Some(error) => NetError::Unreachable(error),
                        None => NetError::Lookup(io::ErrorKind::NotFound.into()),
                    });
                }
            },
            () = sleep(NEXT_ADDRESS_AFTER), if more => {}
        }
    }
}

/// The addresses with the two families in turns, the resolver's first one first, so that a network
/// where one family leads nowhere costs a moment only.
fn in_turns(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let Some(first) = addresses.first() else {
        return Vec::new();
    };
    let first_is_v6 = first.is_ipv6();
    let (first, second): (Vec<_>, Vec<_>) = addresses
        .into_iter()
        .partition(|address| address.is_ipv6() == first_is_v6);
    let mut second = second.into_iter();
    let mut turns = Vec::new();
    for address in first {
        turns.push(address);
        turns.extend(second.next());
    }
    turns.extend(second);
    turns.truncate(MAX_ADDRESSES);
    turns
}

impl AsyncRead for PlainStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for PlainStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// A connection whose server was verified. Only this type signs in.
pub struct SecureStream(Inner);

enum Inner {
    Tls(Box<TlsStream<TcpStream>>),
    #[cfg(feature = "test-endpoints")]
    Test(TcpStream),
    #[cfg(feature = "test-endpoints")]
    Pipe(tokio::io::DuplexStream),
}

impl fmt::Debug for SecureStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecureStream")
    }
}

impl SecureStream {
    /// Takes a connection to a fake server on this computer for a secure one. For tests only.
    ///
    /// # Errors
    ///
    /// [`NetError::NoStartTls`] when the server is not on this computer.
    #[cfg(feature = "test-endpoints")]
    pub fn pretend(plain: PlainStream) -> Result<Self, NetError> {
        if plain.is_local() {
            Ok(Self(Inner::Test(plain.stream)))
        } else {
            Err(NetError::NoStartTls)
        }
    }

    /// Takes a pipe inside this process for a secure connection. For tests only.
    #[cfg(feature = "test-endpoints")]
    #[must_use]
    pub fn pipe(pipe: tokio::io::DuplexStream) -> Self {
        Self(Inner::Pipe(pipe))
    }
}

impl AsyncRead for SecureStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut self.0 {
            Inner::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
            #[cfg(feature = "test-endpoints")]
            Inner::Test(stream) => Pin::new(stream).poll_read(cx, buf),
            #[cfg(feature = "test-endpoints")]
            Inner::Pipe(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for SecureStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut self.0 {
            Inner::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
            #[cfg(feature = "test-endpoints")]
            Inner::Test(stream) => Pin::new(stream).poll_write(cx, buf),
            #[cfg(feature = "test-endpoints")]
            Inner::Pipe(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.0 {
            Inner::Tls(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(feature = "test-endpoints")]
            Inner::Test(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(feature = "test-endpoints")]
            Inner::Pipe(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.0 {
            Inner::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(feature = "test-endpoints")]
            Inner::Test(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(feature = "test-endpoints")]
            Inner::Pipe(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_are_written_and_read() {
        let fingerprint = Fingerprint::of(b"certificate");
        let text = fingerprint.to_string();
        assert_eq!(text.len(), 95);
        assert_eq!(text.parse(), Ok(fingerprint));
        assert_eq!(text.to_lowercase().parse(), Ok(fingerprint));
        for wrong in [
            "",
            "AB",
            &text[3..],
            &format!("{text}:00"),
            &text.replace(':', "+"),
        ] {
            assert_eq!(wrong.parse::<Fingerprint>(), Err(InvalidFingerprint));
        }
    }

    /// A pin is for a server on this computer: elsewhere it would switch the whole verification off.
    #[tokio::test]
    async fn a_pin_is_not_used_for_a_server_elsewhere() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = Host::new("127.0.0.1").unwrap();
        let mut plain = PlainStream::connect(&host, port, &Reach::Anywhere)
            .await
            .unwrap();
        plain.peer = SocketAddr::from(([192, 0, 2, 1], 993));
        assert!(!plain.is_local());
        let (mut theirs, _) = listener.accept().await.unwrap();
        let pinned = Trust::Pinned(Fingerprint::of(b"certificate"));
        let client = TlsClient::load().await.unwrap();
        let error = client.upgrade(plain, b"", pinned).await.unwrap_err();
        assert!(matches!(error, NetError::PinNotLocal), "{error:?}");
        // Not a byte was said.
        let mut heard = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut theirs, &mut heard)
            .await
            .unwrap();
        assert_eq!(heard, [0_u8; 0]);
    }

    #[test]
    fn address_families_take_turns() {
        let v4 = |n: u8| SocketAddr::from(([192, 0, 2, n], 993));
        let v6 = |n: u16| SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, n], 993));
        assert_eq!(
            in_turns(vec![v6(1), v6(2), v6(3), v4(1)]),
            [v6(1), v4(1), v6(2), v6(3)]
        );
        assert_eq!(in_turns(vec![v4(1), v6(1), v6(2)]), [v4(1), v6(1), v6(2)]);
        assert_eq!(in_turns((0..200).map(v4).collect()).len(), MAX_ADDRESSES);
        assert_eq!(in_turns(Vec::new()), []);
    }
}
