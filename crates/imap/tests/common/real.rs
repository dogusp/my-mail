//! A real server on this computer, which a script started. It has made-up mail only.

use std::time::Duration;

use my_mail_imap::{CredentialUnavailable, Credentials, Greeted, ImapError, ImapServer, Security};
use my_mail_net::{Credential, Host, NetError, TlsClient, Trust};

pub(crate) fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("run the script beside this test: {name}"))
}

/// The server, as soon as it answers.
pub(crate) async fn server() -> (ImapServer, TlsClient) {
    let port = var("MY_MAIL_IMAP_PORT").parse().unwrap();
    let host = Host::new("127.0.0.1").unwrap();
    let mut server = ImapServer::new(host, port, Security::Implicit);
    let tls = TlsClient::load().await.unwrap();
    let mut tries = 0;
    loop {
        match Greeted::connect(&server, &tls).await {
            Ok(_) => return (server, tls),
            // Its own certificate, which nobody signed: pinned, as the user would.
            Err(ImapError::Net(NetError::Untrusted(untrusted))) => {
                server.trust = Trust::Pinned(untrusted.fingerprint);
            }
            Err(error) => {
                tries += 1;
                assert!(tries < 150, "no server: {error:?}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// One password, for good.
pub(crate) struct Fixed(Credential);

impl Fixed {
    pub(crate) fn of(user: &str) -> Self {
        let password = var("MY_MAIL_IMAP_PASSWORD").into();
        Self(Credential::password(user, password).unwrap())
    }
}

impl Credentials for Fixed {
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send {
        std::future::ready(Ok(self.0.clone()))
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
}
