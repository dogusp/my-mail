//! Bringing old mail into an account at Microsoft: a permission of its own, asked for when it is first used, and a mail server beside
//! Microsoft Graph.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_imap::{ImapServer, Security};
use my_mail_model::{AccountId, EmailAddress};
use my_mail_net::{Host, TlsClient};
use my_mail_provider::imap::ImapMailbox;
use tokio::io::{AsyncRead, AsyncWrite, duplex, split};
use tokio::net::TcpListener;

use super::gmail_imap::each_line;
use super::imap_server::{Fake, PASSWORD, USER};
use super::internet::Authority;
use super::permission::{allow, allowed, further, of, shown};
use super::support::{Bench, FakeVault, Person, Refresh, Visit, error_body};
use crate::Command;
use crate::accounts::tokens::{Shared, TokenError, TokenService};
use crate::accounts::{Permission, PermissionCommand, PermissionState, SignInFailure, SignInState};
use crate::mail::clients::Clients;

const IMAP: &str = my_mail_auth::IMAP_PERMISSION;
/// What the server says of itself, with the one way to sign in that Microsoft left.
const OUTLOOK: &str =
    "IMAP4rev1 AUTH=XOAUTH2 SASL-IR UIDPLUS MOVE ID UNSELECT IDLE NAMESPACE LITERAL+";
const ADDRESS: &str = "person1@example.com";

/// Outlook's mail server on this computer. It takes any access token that was given out for it but those in `refused`.
#[derive(Clone)]
struct Outlook {
    fake: Fake,
    /// The tokens it was signed in to with.
    given: Arc<std::sync::Mutex<Vec<String>>>,
    refused: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Outlook {
    /// Puts it behind TLS on a port of this computer.
    async fn put_up(root: &Authority) -> (Self, ImapServer) {
        let outlook = Self {
            fake: Fake::new(OUTLOOK),
            given: Arc::default(),
            refused: Arc::default(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let acceptor = root.server(&["localhost"]);
        let served = outlook.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, outlook) = (acceptor.clone(), served.clone());
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(stream).await {
                        outlook.serve(stream).await;
                    }
                });
            }
        });
        let host = Host::new("localhost").unwrap();
        (outlook, ImapServer::new(host, port, Security::Implicit))
    }

    async fn serve(self, stream: impl AsyncRead + AsyncWrite + Send + 'static) {
        let (near, far) = duplex(1 << 16);
        let served = tokio::spawn(self.fake.clone().serve(far));
        let (from_client, to_client) = split(stream);
        let (from_server, to_server) = split(near);
        tokio::select! {
            () = each_line(from_client, to_server, |line| self.said_by_client(line)) => {}
            () = each_line(from_server, to_client, |line| line) => {}
        }
        served.await.unwrap();
    }

    /// The server behind this knows passwords only.
    fn said_by_client(&self, line: Vec<u8>) -> Vec<u8> {
        let text = String::from_utf8_lossy(&line);
        let Some((before, words)) = text.trim_end().split_once("AUTHENTICATE XOAUTH2 ") else {
            return line;
        };
        let given = String::from_utf8(STANDARD.decode(words).unwrap()).unwrap();
        let token = given
            .strip_prefix(&format!("user={ADDRESS}\x01auth=Bearer "))
            .and_then(|rest| rest.strip_suffix("\x01\x01"))
            .expect("the account's own address and a token");
        self.given.lock().unwrap().push(token.to_owned());
        let is_refused = self.refused.lock().unwrap().iter().any(|one| one == token);
        let is_right = token.starts_with("FAKE-IMAP-TOKEN-") && !is_refused;
        let password = if is_right { PASSWORD } else { "wrong" };
        let words = STANDARD.encode(format!("\0{USER}\0{password}"));
        format!("{before}AUTHENTICATE PLAIN {words}\r\n").into_bytes()
    }

    fn given(&self) -> Vec<String> {
        std::mem::take(&mut *self.given.lock().unwrap())
    }
}

fn prepare(shared: &Shared<Arc<FakeVault>>, root: &Authority, server: &ImapServer) {
    let tls = TlsClient::trusting(&root.der).unwrap();
    assert!(shared.tls.set(tls).is_ok());
    assert!(shared.outlook.set(server.clone()).is_ok());
}

async fn mailbox(tokens: &TokenService<Arc<FakeVault>>) -> Option<ImapMailbox> {
    let address = ADDRESS.parse::<EmailAddress>().unwrap();
    Clients::imap_beside_graph(tokens, &address).await
}

/// An account that allowed it, and the mail server.
async fn with_outlook() -> (Bench, AccountId, Outlook, ImapServer, Authority) {
    let mut bench = Bench::start().await;
    let root = Authority::new("Outlook");
    let (outlook, server) = Outlook::put_up(&root).await;
    prepare(&bench.shared, &root, &server);
    let account = bench.add(&Person::work(1)).await.id;
    assert!(mailbox(&bench.tokens(account)).await.is_none());
    let asked = allowed(&mut bench, account, Permission::OldMail).await;
    assert_eq!(asked, [IMAP]);
    (bench, account, outlook, server, root)
}

#[tokio::test]
async fn once_allowed_the_mail_server_takes_the_accounts_token() {
    let (bench, account, outlook, server, root) = with_outlook().await;
    let tokens = bench.tokens(account);
    mailbox(&tokens)
        .await
        .unwrap()
        .folder_round(None)
        .await
        .unwrap();
    let first = outlook.given();
    assert_eq!(first.len(), 1);
    // Refused there, it is renewed once, and the import goes on.
    outlook.refused.lock().unwrap().extend(first.clone());
    mailbox(&tokens)
        .await
        .unwrap()
        .folder_round(None)
        .await
        .unwrap();
    let given = outlook.given();
    assert_eq!(given.len(), 2);
    assert_eq!(given[0], first[0]);
    assert_ne!(given[1], first[0]);
    tokens.access_token().await.unwrap();
    assert!(!tokens.needs_sign_in());

    // It is still allowed after a new start.
    let bench = bench
        .restart_prepared(|shared| prepare(shared, &root, &server))
        .await;
    let tokens = bench.tokens(account);
    mailbox(&tokens)
        .await
        .unwrap()
        .folder_round(None)
        .await
        .unwrap();
    tokens.access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn taken_back_at_microsoft_it_is_needed_again_and_the_mail_goes_on() {
    let (mut bench, account, outlook, ..) = with_outlook().await;
    allowed(&mut bench, account, Permission::Contacts).await;
    let text = "The user or administrator has not consented to use the application.";
    let error = error_body("invalid_grant", 65001, text);
    bench.platform.script.lock().unwrap().old_mail_error = Some(error);
    let tokens = bench.tokens(account);
    let open = mailbox(&tokens).await.unwrap();
    open.folder_round(None).await.unwrap_err();
    assert_eq!(outlook.given(), Vec::<String>::new());
    let told = bench.permission_told().await;
    assert_eq!(
        of(&told, PermissionState::Needed).last(),
        Some(&Permission::OldMail)
    );
    assert_eq!(told.state(Permission::Contacts), PermissionState::Allowed);
    assert!(mailbox(&tokens).await.is_none());
    assert!(!tokens.needs_sign_in());
    tokens.access_token().await.unwrap();

    // Allowed once more, it works at once.
    bench.platform.script.lock().unwrap().old_mail_error = None;
    allowed(&mut bench, account, Permission::OldMail).await;
    let open = mailbox(&bench.tokens(account)).await.unwrap();
    open.folder_round(None).await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn a_dead_sign_in_is_no_missing_permission() {
    let (mut bench, account, ..) = with_outlook().await;
    let tokens = bench.tokens(account);
    bench.platform.refreshes(Refresh::Refuse);
    mailbox(&tokens)
        .await
        .unwrap()
        .folder_round(None)
        .await
        .unwrap_err();
    assert!(tokens.needs_sign_in());
    let now = shown(&mut bench, account).await;
    assert_eq!(now.state(Permission::OldMail), PermissionState::Allowed);
    bench.stop().await;
}

#[tokio::test]
async fn a_no_an_administrator_and_a_block_are_told_apart() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    let before = bench.vault.token(&Person::work(1).key());

    bench.browser.will(&[Visit::Deny]);
    allow(&bench, account, Permission::OldMail);
    assert_eq!(further(bench.state().await).0, [IMAP]);
    let end = bench.state().await;
    assert_eq!(end, SignInState::Failed(SignInFailure::Cancelled));

    let approval = error_body("invalid_grant", 90094, "Needs administrator approval.");
    let blocked = error_body("invalid_grant", 53003, "Blocked by Conditional Access.");
    for (error, is_approval) in [(approval, true), (blocked, false)] {
        // The page said yes to both; it is the token for the mail server that is refused.
        bench.platform.script.lock().unwrap().old_mail_error = Some(error);
        allow(&bench, account, Permission::OldMail);
        further(bench.state().await);
        let end = loop {
            match bench.state().await {
                SignInState::Finishing => {}
                end => break end,
            }
        };
        let SignInState::Failed(failure) = end else {
            panic!("expected a failure, got {end:?}");
        };
        assert!(
            match failure {
                SignInFailure::AdminApprovalNeeded { .. } => is_approval,
                SignInFailure::Blocked { .. } => !is_approval,
                _ => false,
            },
            "{failure:?}"
        );
        let now = shown(&mut bench, account).await;
        assert_eq!(now.state(Permission::OldMail), PermissionState::Needed);
        assert_eq!(bench.vault.token(&Person::work(1).key()), before);
    }
    let tokens = bench.tokens(account);
    assert!(matches!(
        tokens.imap_token().await,
        Err(TokenError::NotAllowed)
    ));
    tokens.access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn the_user_can_end_it() {
    let (mut bench, account, ..) = with_outlook().await;
    allowed(&mut bench, account, Permission::Contacts).await;
    let open = mailbox(&bench.tokens(account)).await.unwrap();
    bench.send(Command::Permission(PermissionCommand::ForgetOldMail {
        account,
    }));
    let told = bench.permission_told().await;
    assert_eq!(told.state(Permission::OldMail), PermissionState::Needed);
    assert_eq!(told.state(Permission::Contacts), PermissionState::Allowed);
    // Also for an import that has its mailbox already.
    open.folder_round(None).await.unwrap_err();
    assert!(mailbox(&bench.tokens(account)).await.is_none());
    let mut bench = bench.restart().await;
    let now = shown(&mut bench, account).await;
    assert_eq!(now.state(Permission::OldMail), PermissionState::Needed);
    bench.stop().await;
}
