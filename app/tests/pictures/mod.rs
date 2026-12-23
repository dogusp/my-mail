//! A server for remote pictures, on this computer: TLS with a certificate of its own, for one name.
//! The application asks it, and nothing else, when [`my_mail::TEST_PICTURES_VAR`] names it.

use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

/// Its name, for the addresses in messages.
pub(crate) const HOST: &str = "pictures.example.com";

/// A PNG of one blue pixel.
const PICTURE: [u8; 69] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x90, 0x8b, 0x3a, 0x01,
    0x00, 0x01, 0xda, 0x01, 0x41, 0xa2, 0xce, 0xa8, 0x2a, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The server; it is gone with its runtime.
pub(crate) struct Pictures {
    /// What the application's environment says of it.
    pub(crate) setting: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Pictures {
    /// Starts it; its certificate is written to `folder`.
    pub(crate) fn start(runtime: &tokio::runtime::Runtime, folder: &Path) -> Self {
        let made = rcgen::generate_simple_self_signed([HOST.to_owned()]).unwrap();
        let file = folder.join("pictures.der");
        std::fs::write(&file, made.cert.der()).unwrap();
        let key = PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&requests);
        runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, kept) = (acceptor.clone(), Arc::clone(&kept));
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        kept.lock().unwrap().push("no TLS".to_owned());
                        return;
                    };
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = stream.read_u8().await else {
                            return;
                        };
                        request.push(byte);
                    }
                    let line = String::from_utf8_lossy(&request);
                    let line = line.lines().next().unwrap_or_default().to_owned();
                    kept.lock().unwrap().push(line);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\n\r\n",
                        PICTURE.len()
                    );
                    // The application may have hung up.
                    let _ = stream
                        .write_all(&[head.as_bytes(), &PICTURE].concat())
                        .await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            setting: format!("{HOST}@{address}@{}", file.display()),
            requests,
        }
    }

    /// The first lines of what it was asked.
    pub(crate) fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}
