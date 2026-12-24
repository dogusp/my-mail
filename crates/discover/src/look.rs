//! A look at a server without telling it anything: whether a mail server answers behind a
//! certificate that is right, and who signed one that is not. No name and no password is ever sent
//! here.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_net::{Host, ServerText};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::Verifier;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::settings::{Encryption, Side, Way};

/// How long one of several addresses may take before the next one is tried.
const PER_ADDRESS: Duration = Duration::from_secs(3);
const MAX_ADDRESSES: usize = 4;
/// The longest line and the most lines read before the encryption.
const MAX_LINE: usize = 2 * 1024;
const MAX_LINES: usize = 100;

#[derive(Debug, Clone)]
pub(crate) struct Looker {
    system: Arc<dyn ServerCertVerifier>,
    provider: Arc<CryptoProvider>,
}

impl Looker {
    /// Reads the certificates this computer trusts, or takes the one authority a test believes. Called
    /// where blocking is allowed.
    pub(crate) fn new(root: Option<&[u8]>) -> Result<Self, rustls::Error> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let system: Arc<dyn ServerCertVerifier> = match root {
            None => Arc::new(Verifier::new(Arc::clone(&provider))?),
            Some(root) => {
                let mut roots = rustls::RootCertStore::empty();
                roots.add(CertificateDer::from(root.to_vec()))?;
                rustls::client::WebPkiServerVerifier::builder_with_provider(
                    Arc::new(roots),
                    Arc::clone(&provider),
                )
                .build()
                .map_err(|error| rustls::Error::General(error.to_string()))?
            }
        };
        Ok(Self { system, provider })
    }

    /// Whether a mail server greets at one of these addresses, over TLS from the first byte and with a
    /// certificate for `host`.
    pub(crate) async fn greets(
        &self,
        host: &Host,
        addresses: &[IpAddr],
        port: u16,
        side: Side,
        limit: Duration,
    ) -> bool {
        let look = async {
            let stream = connect(addresses, port).await.ok()?;
            let (stream, _) = self.handshake(host, stream).await;
            let line = line(&mut stream.ok()?).await.ok()?;
            Some(match side {
                Side::Incoming => line.starts_with(b"* OK"),
                Side::Outgoing => line.starts_with(b"220"),
            })
        };
        timeout(limit, look).await.ok().flatten().unwrap_or(false)
    }

    /// Who signed the certificate a server shows, in the certificate's words.
    pub(crate) async fn signer(
        &self,
        host: &Host,
        addresses: &[IpAddr],
        port: u16,
        (side, way): (Side, Way),
        limit: Duration,
    ) -> Option<String> {
        let look = async {
            let mut stream = connect(addresses, port).await.ok()?;
            if way.encryption == Encryption::StartTls {
                ask_for_tls(&mut stream, side).await.ok()?;
            }
            let (_, chain) = self.handshake(host, stream).await;
            signer(chain.last()?)
        };
        timeout(limit, look).await.ok().flatten()
    }

    /// The result, and the certificates that were shown whatever it is.
    async fn handshake(
        &self,
        host: &Host,
        stream: TcpStream,
    ) -> (io::Result<TlsStream<TcpStream>>, Vec<Vec<u8>>) {
        let verifier = Arc::new(Remembering {
            system: Arc::clone(&self.system),
            chain: Mutex::default(),
        });
        let result = async {
            let name = ServerName::try_from(host.as_str().to_owned()).map_err(io::Error::other)?;
            let config = ClientConfig::builder_with_provider(Arc::clone(&self.provider))
                .with_safe_default_protocol_versions()
                .map_err(io::Error::other)?
                .dangerous()
                .with_custom_certificate_verifier(
                    Arc::clone(&verifier) as Arc<dyn ServerCertVerifier>
                )
                .with_no_client_auth();
            TlsConnector::from(Arc::new(config))
                .connect(name, stream)
                .await
        }
        .await;
        let chain = std::mem::take(
            &mut *verifier
                .chain
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        (result, chain)
    }
}

/// Verifies as the system does, and remembers what it was shown.
#[derive(Debug)]
struct Remembering {
    system: Arc<dyn ServerCertVerifier>,
    chain: Mutex<Vec<Vec<u8>>>,
}

impl ServerCertVerifier for Remembering {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.chain.lock().unwrap_or_else(PoisonError::into_inner) = std::iter::once(end_entity)
            .chain(intermediates)
            .map(|certificate| certificate.to_vec())
            .collect();
        self.system
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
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

async fn connect(addresses: &[IpAddr], port: u16) -> io::Result<TcpStream> {
    let mut last = io::ErrorKind::NotFound.into();
    for address in addresses.iter().take(MAX_ADDRESSES) {
        let address = SocketAddr::new(*address, port);
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_address(address.ip());
        match timeout(PER_ADDRESS, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => last = error,
            Err(_) => last = io::ErrorKind::TimedOut.into(),
        }
    }
    Err(last)
}

/// The few words before `STARTTLS`.
async fn ask_for_tls(stream: &mut TcpStream, side: Side) -> io::Result<()> {
    match side {
        Side::Incoming => {
            line(stream).await?;
            stream.write_all(b"a STARTTLS\r\n").await?;
            for _ in 0..MAX_LINES {
                let line = line(stream).await?;
                if line.starts_with(b"a OK") {
                    return Ok(());
                }
                if line.starts_with(b"a ") {
                    break;
                }
            }
        }
        Side::Outgoing => {
            answer(stream, b"220").await?;
            stream.write_all(b"EHLO [127.0.0.1]\r\n").await?;
            answer(stream, b"250").await?;
            stream.write_all(b"STARTTLS\r\n").await?;
            return answer(stream, b"220").await;
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

/// Reads one whole answer of an SMTP server.
async fn answer(stream: &mut TcpStream, code: &[u8]) -> io::Result<()> {
    for _ in 0..MAX_LINES {
        let line = line(stream).await?;
        if !line.starts_with(code) {
            break;
        }
        if line.get(3) != Some(&b'-') {
            return Ok(());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

/// One line, byte by byte, so that nothing behind it is taken from the handshake.
async fn line(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    while line.len() < MAX_LINE {
        match stream.read_u8().await? {
            b'\n' => return Ok(line),
            byte => line.push(byte),
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

/// The name of the signer of a certificate (its common name, else its organisation), cleaned. It is a
/// stranger's text about themselves and proves nothing.
pub(crate) fn signer(certificate: &[u8]) -> Option<String> {
    const COMMON_NAME: &[u8] = &[0x55, 4, 3];
    const ORGANISATION: &[u8] = &[0x55, 4, 10];

    let (certificate, _) = expect(certificate, SEQUENCE)?;
    let (mut inner, _) = expect(certificate, SEQUENCE)?;
    // The version is there in every certificate of our time, but not in the first ones.
    if let Some((_, rest)) = expect(inner, 0xa0) {
        inner = rest;
    }
    let (_serial, inner) = expect(inner, 0x02)?;
    let (_algorithm, inner) = expect(inner, SEQUENCE)?;
    let (mut names, _) = expect(inner, SEQUENCE)?;
    let mut organisation = None;
    while let Some((set, rest)) = expect(names, 0x31) {
        names = rest;
        let Some((pair, _)) = expect(set, SEQUENCE) else {
            continue;
        };
        let Some((kind, value)) = expect(pair, 0x06) else {
            continue;
        };
        if kind == COMMON_NAME
            && let Some(name) = text(value)
        {
            return Some(name);
        }
        if kind == ORGANISATION && organisation.is_none() {
            organisation = text(value);
        }
    }
    organisation
}

const SEQUENCE: u8 = 0x30;

/// The contents of the DER element at the start, if it is of this kind, and what follows it.
fn expect(bytes: &[u8], kind: u8) -> Option<(&[u8], &[u8])> {
    let (found, contents, rest) = element(bytes)?;
    (found == kind).then_some((contents, rest))
}

fn element(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&kind, bytes) = bytes.split_first()?;
    let (&first, mut bytes) = bytes.split_first()?;
    let length = match first {
        0..=0x7f => usize::from(first),
        // Three bytes of length are more than any certificate has.
        0x81..=0x83 => {
            let (digits, rest) = bytes.split_at_checked(usize::from(first & 0x7f))?;
            bytes = rest;
            digits
                .iter()
                .fold(0, |length, digit| (length << 8) | usize::from(*digit))
        }
        _ => return None,
    };
    let (contents, rest) = bytes.split_at_checked(length)?;
    Some((kind, contents, rest))
}

fn text(value: &[u8]) -> Option<String> {
    let (kind, contents, _) = element(value)?;
    let text = match kind {
        // UTF-8, printable, teletex, IA5: ASCII in practice.
        0x0c | 0x13 | 0x14 | 0x16 => ServerText::new(contents),
        // Two bytes a character.
        0x1e => {
            let units = contents
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair));
            let text: String = char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .take(1024)
                .collect();
            ServerText::new(text.as_bytes())
        }
        _ => return None,
    };
    (!text.is_empty()).then(|| text.for_user().to_owned())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rcgen::{BasicConstraints, CertificateParams, DnType, DnValue, IsCa, Issuer, KeyPair};

    use super::*;

    fn signed_by(names: &[(DnType, DnValue)]) -> Vec<u8> {
        let mut authority = CertificateParams::new(Vec::new()).unwrap();
        authority.distinguished_name = rcgen::DistinguishedName::new();
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        for (kind, value) in names {
            authority
                .distinguished_name
                .push(kind.clone(), value.clone());
        }
        let issuer = Issuer::new(authority, KeyPair::generate().unwrap());
        let key = KeyPair::generate().unwrap();
        CertificateParams::new(vec!["mail.example.org".to_owned()])
            .unwrap()
            .signed_by(&key, &issuer)
            .unwrap()
            .der()
            .to_vec()
    }

    #[test]
    fn the_signer_is_named() {
        let utf8 = |text: &str| DnValue::Utf8String(text.to_owned());
        let common = signed_by(&[
            (DnType::OrganizationName, utf8("Example Ltd")),
            (DnType::CommonName, utf8("Example\u{202e} Ltd\nRoot")),
        ]);
        assert_eq!(signer(&common).as_deref(), Some("Example Ltd Root"));
        let organisation = signed_by(&[(DnType::OrganizationName, utf8("Example Ltd"))]);
        assert_eq!(signer(&organisation).as_deref(), Some("Example Ltd"));
        let wide = signed_by(&[(
            DnType::CommonName,
            DnValue::BmpString("Kök Sertifika".try_into().unwrap()),
        )]);
        assert_eq!(signer(&wide).as_deref(), Some("Kök Sertifika"));
        assert_eq!(
            signer(&signed_by(&[(DnType::CountryName, utf8("DE"))])),
            None
        );
        // Cut anywhere, it is no certificate, and that is all.
        for end in 0..common.len() {
            let _ = signer(&common[..end]);
        }
        assert_eq!(signer(&[SEQUENCE, 0x84, 0, 0, 0, 1, 0]), None);
    }

    proptest! {
        #[test]
        fn any_bytes_are_survived(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
            let _ = signer(&bytes);
        }

        #[test]
        fn changed_certificates_are_survived(at in 0..400_usize, byte: u8) {
            let mut bytes = signed_by(&[(DnType::CommonName, DnValue::Utf8String("Root".to_owned()))]);
            if let Some(place) = bytes.get_mut(at) {
                *place = byte;
            }
            let _ = signer(&bytes);
        }
    }

    #[tokio::test]
    async fn lines_have_a_limit() {
        let mut long: &[u8] = &vec![b'a'; MAX_LINE + 1];
        assert!(line(&mut long).await.is_err());
        let mut two: &[u8] = b"a\r\nb\n";
        assert_eq!(line(&mut two).await.unwrap(), b"a\r");
        assert_eq!(line(&mut two).await.unwrap(), b"b");
        assert!(line(&mut two).await.is_err());
    }
}
