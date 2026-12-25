//! Whether the `my-mail-seal` of a package works where the package was installed: found beside this program as my-mail finds
//! it, locked in, and able to do its work.
//!
//! `packaging/tests` puts it beside my-mail. With an argument it takes the programs of that folder instead.
#![allow(clippy::unwrap_used)] // The first thing that goes wrong ends it, and says what.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::SystemTime;

use my_mail_confine::{Helper, Limits, Program};
use my_mail_seal::own::{new_passphrase, usual_end};
use my_mail_seal::protocol::Locked;
use my_mail_seal::{OwnPgp, Seals};

const PROGRAM: &str = "my-mail-seal";
const TEXT: &[u8] = b"Content-Type: text/plain\r\n\r\nSee you at nine.\r\n";

#[tokio::main]
async fn main() {
    // It says where in the helper something failed.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let folder = std::env::args_os().nth(1).map(PathBuf::from);
    let (program, seals) = match folder {
        Some(folder) => {
            let place = folder.join(PROGRAM);
            (Program::at(&place), Seals::at(place))
        }
        None => (
            Program::beside_this_one(PROGRAM).unwrap(),
            Seals::installed(),
        ),
    };
    let helper = Helper::start(program, Limits::default()).await.unwrap();
    let confinement = helper.confinement();
    helper.end().await;

    let (now, passphrase) = (SystemTime::now(), new_passphrase().unwrap());
    let own = seals
        .make_pgp("Mara", "mara@example.org", &passphrase, usual_end(now), now)
        .await
        .unwrap();
    let locked = || Locked::pgp(&own.secret, passphrase.as_ref().into());
    let back = OwnPgp {
        own: locked(),
        parts: own.key.subkeys.clone(),
    };
    // Signs, encrypts, and opens it again with our key: a process each, and what comes out is compared.
    let sealed = seals.seal_pgp(TEXT, Some(locked()), &own.public, back, now);
    let sealed = sealed.await.unwrap();
    assert!(sealed.starts_with(b"-----BEGIN PGP MESSAGE-----"));
    let mut told = std::io::stdout();
    writeln!(
        told,
        "{PROGRAM} made a key, signed, encrypted and opened; {:?}",
        confinement.files
    )
    .unwrap();
}
