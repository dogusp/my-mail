//! TLS against servers on this computer: the right certificate, and every wrong one.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use my_mail_net::{
    Fingerprint, Host, NetError, PlainStream, Reach, SecureStream, TlsClient, Trust,
};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, date_time_ymd};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

struct Server {
    address: SocketAddr,
    root: Vec<u8>,
    certificate: Vec<u8>,
}

/// A TLS server that echoes four bytes, with a certificate for `name` made as `change` wants.
async fn server(name: &str, change: impl FnOnce(&mut CertificateParams)) -> Server {
    let mut authority = CertificateParams::new(Vec::new()).unwrap();
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority = CertifiedIssuer::self_signed(authority, KeyPair::generate().unwrap()).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
    change(&mut params);
    let certificate = params.signed_by(&key, &authority).unwrap();
    let der: CertificateDer<'static> = certificate.der().clone();
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![der.clone()],
        PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            if let Ok(mut stream) = acceptor.accept(stream).await {
                let mut word = [0; 4];
                if stream.read_exact(&mut word).await.is_ok() {
                    let _ = stream.write_all(&word).await;
                    let _ = stream.shutdown().await;
                }
            }
        }
    });
    Server {
        address,
        root: authority.der().to_vec(),
        certificate: der.to_vec(),
    }
}

async fn echo(mut stream: SecureStream) {
    stream.write_all(b"ping").await.unwrap();
    stream.flush().await.unwrap();
    let mut word = [0; 4];
    stream.read_exact(&mut word).await.unwrap();
    assert_eq!(&word, b"ping");
}

fn local() -> Host {
    Host::new("127.0.0.1").unwrap()
}

#[tokio::test]
async fn a_good_certificate_is_accepted() {
    let server = server("127.0.0.1", |_| {}).await;
    let client = TlsClient::trusting(&server.root).unwrap();
    echo(
        client
            .connect(
                &local(),
                server.address.port(),
                &Reach::Anywhere,
                Trust::System,
            )
            .await
            .unwrap(),
    )
    .await;
    // After STARTTLS, with nothing left unread.
    let plain = PlainStream::connect(&local(), server.address.port(), &Reach::Anywhere)
        .await
        .unwrap();
    assert!(plain.is_local());
    echo(client.upgrade(plain, b"", Trust::System).await.unwrap()).await;
}

#[tokio::test]
async fn bytes_behind_the_yes_to_starttls_end_it() {
    let server = server("127.0.0.1", |_| {}).await;
    let client = TlsClient::trusting(&server.root).unwrap();
    let plain = PlainStream::connect(&local(), server.address.port(), &Reach::Anywhere)
        .await
        .unwrap();
    let error = client
        .upgrade(plain, b"* CAPABILITY", Trust::System)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::Injected), "{error:?}");
}

#[tokio::test]
async fn an_unknown_certificate_can_be_pinned_on_this_computer() {
    let server = server("127.0.0.1", |_| {}).await;
    let client = TlsClient::load().await.unwrap();
    let port = server.address.port();
    let seen = Fingerprint::of(&server.certificate);
    let error = client
        .connect(&local(), port, &Reach::Anywhere, Trust::System)
        .await
        .unwrap_err();
    let NetError::Untrusted(untrusted) = &error else {
        panic!("{error:?}");
    };
    assert_eq!((untrusted.fingerprint, untrusted.can_pin), (seen, true));
    assert!(!error.is_offline());
    echo(
        client
            .connect(&local(), port, &Reach::Anywhere, Trust::Pinned(seen))
            .await
            .unwrap(),
    )
    .await;

    // Another certificate than the pinned one, even one the system would trust.
    let other = Trust::Pinned(Fingerprint::of(b"another"));
    let error = TlsClient::trusting(&server.root)
        .unwrap()
        .connect(&local(), port, &Reach::Anywhere, other)
        .await
        .unwrap_err();
    assert!(
        matches!(error, NetError::PinChanged { fingerprint } if fingerprint == seen),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_wrong_name_or_date_is_never_accepted() {
    for change in [
        |_: &mut CertificateParams| {},
        |params: &mut CertificateParams| {
            params.not_before = date_time_ymd(2001, 1, 1);
            params.not_after = date_time_ymd(2002, 1, 1);
        },
    ] {
        let server = server("mail.example.org", change).await;
        let client = TlsClient::trusting(&server.root).unwrap();
        // On this computer every problem of a certificate is offered as a pin.
        let error = client
            .connect(
                &local(),
                server.address.port(),
                &Reach::Anywhere,
                Trust::System,
            )
            .await
            .unwrap_err();
        assert!(matches!(error, NetError::Untrusted(_)), "{error:?}");
    }
}

#[tokio::test]
async fn a_server_that_speaks_no_tls_and_one_that_is_not_there() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.write_all(b"* OK IMAP4rev1 ready\r\n").await.unwrap();
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest).await;
    });
    let client = TlsClient::load().await.unwrap();
    let error = client
        .connect(&local(), port, &Reach::Anywhere, Trust::System)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::Handshake(_)), "{error:?}");
    task.await.unwrap();
    let error = client
        .connect(&local(), port, &Reach::Anywhere, Trust::System)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::Unreachable(_)), "{error:?}");
    assert!(error.is_offline());
}

#[tokio::test(start_paused = true)]
async fn a_server_that_says_nothing_runs_out_of_time() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let plain = PlainStream::connect(&local(), port, &Reach::Anywhere)
        .await
        .unwrap();
    let client = TlsClient::load().await.unwrap();
    let error = client.upgrade(plain, b"", Trust::System).await.unwrap_err();
    assert!(matches!(error, NetError::Timeout), "{error:?}");
}

/// Shows a certificate and signs with another key, as somebody would who only copied it.
#[derive(Debug)]
struct Impostor(Arc<rustls::sign::CertifiedKey>);

impl rustls::server::ResolvesServerCert for Impostor {
    fn resolve(
        &self,
        _: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

#[tokio::test]
async fn a_certificate_without_its_key_proves_nothing() {
    let real = server("127.0.0.1", |_| {}).await;
    let other = KeyPair::generate().unwrap();
    let other = PrivateKeyDer::try_from(other.serialize_der()).unwrap();
    let key = rustls::crypto::aws_lc_rs::sign::any_supported_type(&other).unwrap();
    let certificate = CertificateDer::from(real.certificate.clone());
    let shown = Arc::new(rustls::sign::CertifiedKey::new(vec![certificate], key));
    for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
        let config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Impostor(Arc::clone(&shown))));
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = acceptor.accept(stream).await;
            }
        });
        let pinned = Trust::Pinned(Fingerprint::of(&real.certificate));
        for trust in [Trust::System, pinned] {
            let client = TlsClient::trusting(&real.root).unwrap();
            let error = client
                .connect(&local(), port, &Reach::Anywhere, trust)
                .await
                .unwrap_err();
            // Not `Untrusted`: confirming the certificate would not help.
            assert!(
                matches!(error, NetError::Handshake(_)),
                "{version:?} {trust:?}: {error:?}"
            );
        }
    }
}

fn here() -> Reach {
    Reach::Checked(vec![Ipv4Addr::LOCALHOST.into()])
}

/// The addresses were looked at by the caller, and the name is not asked for again: these names lead
/// nowhere. The certificate is still held against the name.
#[tokio::test]
async fn checked_addresses_are_connected_to_and_the_certificate_is_for_the_name() {
    let server = server("mail.example.invalid", |_| {}).await;
    let client = TlsClient::trusting(&server.root).unwrap();
    let port = server.address.port();
    let host = Host::new("mail.example.invalid").unwrap();
    // The first one does not answer.
    let two = Reach::Checked(vec![
        Ipv4Addr::new(127, 0, 0, 2).into(),
        Ipv4Addr::LOCALHOST.into(),
    ]);
    for reach in [here(), two] {
        echo(
            client
                .connect(&host, port, &reach, Trust::System)
                .await
                .unwrap(),
        )
        .await;
        let plain = PlainStream::connect(&host, port, &reach).await.unwrap();
        echo(client.upgrade(plain, b"", Trust::System).await.unwrap()).await;
    }
    let other = Host::new("other.example.invalid").unwrap();
    let error = client
        .connect(&other, port, &here(), Trust::System)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::WrongName { .. }), "{error:?}");
    let nowhere = Reach::Checked(Vec::new());
    let error = PlainStream::connect(&host, port, &nowhere)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::Lookup(_)), "{error:?}");
}

/// Whoever owns a name can point it at this computer. That makes it no program the user spoke of: no
/// certificate is offered for confirming, and one that was confirmed counts for nothing.
#[tokio::test]
async fn a_name_that_leads_here_is_not_this_computer() {
    let server = server("mail.example.invalid", |_| {}).await;
    let client = TlsClient::load().await.unwrap();
    let port = server.address.port();
    let host = Host::new("mail.example.invalid").unwrap();
    let error = client
        .connect(&host, port, &here(), Trust::System)
        .await
        .unwrap_err();
    let NetError::Untrusted(untrusted) = &error else {
        panic!("{error:?}");
    };
    assert!(!untrusted.can_pin);
    let pinned = Trust::Pinned(untrusted.fingerprint);
    let error = client
        .connect(&host, port, &here(), pinned)
        .await
        .unwrap_err();
    assert!(matches!(error, NetError::PinNotLocal), "{error:?}");
}

#[tokio::test]
async fn a_server_that_has_to_be_on_the_internet_is_not_looked_for_here() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let client = TlsClient::load().await.unwrap();
    for host in ["localhost", "127.0.0.1"] {
        let host = Host::new(host).unwrap();
        let error = client
            .connect(&host, port, &Reach::Internet, Trust::System)
            .await
            .unwrap_err();
        assert!(matches!(error, NetError::NotPublic), "{error:?}");
    }
    let waited = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
    assert!(waited.is_err(), "something was connected to");
}
