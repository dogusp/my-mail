//! The problems no server on this computer can cause, because a wrong certificate here is a program's
//! own (`Problem::LocalProgram`): the reason is given, everything behind it is real.

use std::io;
use std::net::Ipv4Addr;
use std::time::Duration;

use my_mail_net::{Fingerprint, Host, NetError, Reach, Trust, Untrusted};

use self::common::{Authority, Internet, Mail, Tls};
use crate::check::Stop;
use crate::{
    Discoverer, Limits, Network, Origin, Problem, Ready, Server, Settings, Side, TestNetwork, Way,
};

#[path = "../tests/common/mod.rs"]
mod common;

async fn discoverer(internet: &Internet) -> Discoverer {
    let network = TestNetwork {
        dns: internet.dns,
        ports: internet.ports.clone(),
        root: internet.root.der.clone(),
    };
    let limits = Limits {
        look: Duration::from_secs(60),
        open: Duration::from_secs(60),
        ..Limits::default()
    };
    Discoverer::for_tests(network, limits).await.unwrap()
}

fn settings(host: &str, origin: Origin) -> Settings {
    let server = |way| Server::new(Host::new(host).unwrap(), way, None);
    let mut settings = Settings::typed(server(Way::tls(993)), server(Way::start_tls(587)));
    settings.origin = origin;
    settings
}

async fn explained(
    discoverer: &Discoverer,
    settings: &Settings,
    side: Side,
    network: Network,
    error: NetError,
) -> Problem {
    let stop = Some(Stop::Net(error));
    let trouble = discoverer.explain(settings, side, network, stop).await;
    trouble.unwrap().problem
}

fn wrong_name(names: &[&str]) -> NetError {
    NetError::WrongName {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
    }
}

#[tokio::test]
async fn another_name_is_offered_only_for_the_same_server_in_the_same_domain() {
    let internet = Internet::new().await;
    internet.address("mail.example.org", [93, 184, 215, 14]);
    internet.address("host7.example.org", [93, 184, 215, 14]);
    internet.address("other.example.org", [93, 184, 215, 15]);
    internet.address("host7.example.net", [93, 184, 215, 14]);
    let discoverer = discoverer(&internet).await;
    let settings = settings("mail.example.org", Origin::Typed);
    for (names, expected) in [
        (
            &["*.example.org", "host7.example.org"][..],
            Some("host7.example.org"),
        ),
        (&["host7.example.net"], None),
        (&["other.example.org"], None),
        (&["nobody.example.org"], None),
        (&["*.example.org"], None),
        (&[], None),
    ] {
        let error = wrong_name(names);
        let problem = explained(
            &discoverer,
            &settings,
            Side::Incoming,
            Network::Unknown,
            error,
        )
        .await;
        let Problem::OtherName { offer, names: all } = problem else {
            panic!("{problem:?}");
        };
        assert_eq!(offer.as_ref().map(Host::as_str), expected);
        assert_eq!(all, names);
    }
}

#[tokio::test]
async fn an_unknown_authority_is_named() {
    let mut internet = Internet::new().await;
    let company = Authority::new("Example Ltd Root");
    let acceptor = company.server(&["mail.example.org"]);
    let imap = Mail::imap(Tls::First(acceptor.clone()));
    let smtp = Mail::smtp(Tls::Later(acceptor));
    internet.mail(993, imap.clone()).await;
    internet.mail(587, smtp.clone()).await;
    internet.here("mail.example.org");
    let discoverer = discoverer(&internet).await;
    let settings = settings("mail.example.org", Origin::Typed);
    let fingerprint = Fingerprint::of(b"x");
    let untrusted = || {
        NetError::Untrusted(Untrusted {
            fingerprint,
            can_pin: false,
        })
    };
    for side in [Side::Incoming, Side::Outgoing] {
        let problem = explained(&discoverer, &settings, side, Network::Unknown, untrusted()).await;
        let signer = Some("Example Ltd Root".to_owned());
        assert_eq!(
            problem,
            Problem::UnknownAuthority {
                signer,
                fingerprint
            }
        );
    }
    assert!(imap.sign_ins().is_empty() && smtp.sign_ins().is_empty());
    // A server that is gone by now, and one that does not get as far as a certificate.
    for tls in [Tls::Never, Tls::Injects] {
        internet.mail(587, Mail::smtp(tls)).await;
        let discoverer = self::discoverer(&internet).await;
        let problem = explained(
            &discoverer,
            &settings,
            Side::Outgoing,
            Network::Unknown,
            untrusted(),
        )
        .await;
        let signer = None;
        assert_eq!(
            problem,
            Problem::UnknownAuthority {
                signer,
                fingerprint
            }
        );
    }
}

#[tokio::test]
async fn a_network_that_wants_a_sign_in_is_recognised() {
    let internet = Internet::new().await;
    internet.address("mail.example.org", [93, 184, 215, 14]);
    let discoverer = discoverer(&internet).await;
    let typed = settings("mail.example.org", Origin::Typed);
    let explain = async |settings: &Settings, network, error| {
        explained(&discoverer, settings, Side::Incoming, network, error).await
    };
    // The desktop says so.
    for error in [
        wrong_name(&[]),
        NetError::Timeout,
        NetError::CertificateDate,
        NetError::Lookup(io::ErrorKind::NotFound.into()),
        NetError::Broken(io::ErrorKind::ConnectionReset.into()),
    ] {
        let problem = explain(&typed, Network::AsksForSignIn, error).await;
        assert_eq!(problem, Problem::NetworkSignIn);
    }
    // It does not, but a server my-mail knows shows somebody else's certificate, or is in this
    // network. For a server the user typed both are ordinary.
    let known = settings("imap.gmail.com", Origin::Table);
    internet.address("imap.gmail.com", [10, 0, 0, 1]);
    for error in [wrong_name(&["portal.example.net"]), NetError::Timeout] {
        assert_eq!(
            explain(&known, Network::Unknown, error).await,
            Problem::NetworkSignIn
        );
    }
    assert!(matches!(
        explain(
            &typed,
            Network::Unknown,
            wrong_name(&["portal.example.net"])
        )
        .await,
        Problem::OtherName { offer: None, .. }
    ));
    // A pin that changed is about the server, whatever the network.
    let fingerprint = Fingerprint::of(b"x");
    let changed = NetError::PinChanged { fingerprint };
    assert_eq!(
        explain(&typed, Network::AsksForSignIn, changed).await,
        Problem::CertificateChanged { fingerprint }
    );
}

#[tokio::test]
async fn the_other_reasons() {
    let internet = Internet::new().await;
    internet.address("mail.example.org", [93, 184, 215, 14]);
    let discoverer = discoverer(&internet).await;
    let settings = settings("mail.example.org", Origin::Typed);
    for (error, network, expected) in [
        (
            NetError::CertificateDate,
            Network::Unknown,
            Problem::CertificateDate,
        ),
        (NetError::PinNotLocal, Network::Unknown, Problem::Refused),
        (NetError::Injected, Network::Unknown, Problem::Tampered),
        (
            NetError::Unreachable(io::ErrorKind::NetworkUnreachable.into()),
            Network::Unknown,
            Problem::Offline,
        ),
        (NetError::Timeout, Network::Offline, Problem::Offline),
        (
            // The name is there, but nothing it leads to can be reached from here.
            NetError::Lookup(io::ErrorKind::NotFound.into()),
            Network::Unknown,
            Problem::NoAnswer { other: None },
        ),
    ] {
        let problem = explained(&discoverer, &settings, Side::Incoming, network, error).await;
        assert_eq!(problem, expected);
    }

    // Nobody answers a question about names either.
    internet.state().is_dns_silent = true;
    let discoverer = self::discoverer(&internet).await;
    let error = NetError::Lookup(io::ErrorKind::Other.into());
    let problem = explained(
        &discoverer,
        &settings,
        Side::Incoming,
        Network::Unknown,
        error,
    )
    .await;
    assert_eq!(problem, Problem::Offline);
}

/// The connection goes to the addresses that were looked at: asked again, a name could lead to this
/// computer by then.
#[tokio::test]
async fn a_name_from_outside_needs_public_addresses_at_the_check() {
    let internet = Internet::new().await;
    internet.here("mail.example.org");
    internet.address("nas.example.org", [192, 168, 1, 1]);
    let discoverer = discoverer(&internet).await;
    for (host, origin, expected) in [
        ("mail.example.org", Origin::Website, "checked"),
        ("nas.example.org", Origin::Website, "private"),
        ("nobody.example.org", Origin::Website, "no address"),
        ("localhost", Origin::Dns, "private"),
        ("nas.example.org", Origin::Typed, "anywhere"),
        ("nobody.example.org", Origin::Typed, "anywhere"),
    ] {
        let settings = settings(host, origin);
        let result = match discoverer
            .allow(&settings.incoming, settings.imap_server().reach)
            .await
        {
            Ok(Reach::Checked(addresses)) if addresses == [Ipv4Addr::LOCALHOST] => "checked",
            Ok(Reach::Anywhere) => "anywhere",
            Err(Stop::Private) => "private",
            Err(Stop::Net(NetError::Lookup(_))) => "no address",
            Ok(_) | Err(_) => "something else",
        };
        assert_eq!(result, expected, "{host} {origin:?}");
    }
}

/// One private address among public ones is enough, wherever it stands.
#[tokio::test]
async fn every_address_of_a_name_from_outside_has_to_be_public() {
    let internet = Internet::new().await;
    for (name, addresses) in [
        ("first.example.org", [[127, 0, 0, 1], [192, 168, 1, 1]]),
        ("last.example.org", [[192, 168, 1, 1], [127, 0, 0, 1]]),
    ] {
        for address in addresses {
            internet.address(name, address);
        }
        let host = Host::new(name).unwrap();
        let found = discoverer(&internet)
            .await
            .net
            .public_addresses(&host)
            .await;
        assert_eq!(found, Err(crate::net::Unreachable::Private), "{name}");
    }
}

/// The certificate of a server on this computer may be trusted by hand. A name that was led here must
/// not get that offer.
#[tokio::test]
async fn only_what_was_typed_as_this_computer_is_a_local_program() {
    let internet = Internet::new().await;
    internet.here("mail.example.org");
    let discoverer = discoverer(&internet).await;
    let fingerprint = Fingerprint::of(b"x");
    for (host, origin, is_local) in [
        ("localhost", Origin::Typed, true),
        ("127.0.0.1", Origin::Typed, true),
        ("::1", Origin::Table, true),
        ("mail.example.org", Origin::Typed, false),
        ("mail.example.org", Origin::Website, false),
        ("localhost", Origin::Website, false),
    ] {
        let error = NetError::Untrusted(Untrusted {
            fingerprint,
            can_pin: true,
        });
        let settings = settings(host, origin);
        let problem = explained(
            &discoverer,
            &settings,
            Side::Incoming,
            Network::Unknown,
            error,
        )
        .await;
        let expected = if is_local {
            Problem::LocalProgram { fingerprint }
        } else {
            Problem::UnknownAuthority {
                signer: None,
                fingerprint,
            }
        };
        assert_eq!(problem, expected, "{host} {origin:?}");
    }
}

#[test]
fn a_confirmed_certificate_counts_only_on_this_computer() {
    let pin = Trust::Pinned(Fingerprint::of(b"x"));
    for (host, origin, expected) in [
        ("127.0.0.1", Origin::Typed, pin),
        ("mail.example.org", Origin::Typed, Trust::System),
        ("mail.example.org", Origin::Website, Trust::System),
    ] {
        let settings = settings(host, origin).with_trust(Side::Outgoing, pin);
        assert_eq!(settings.incoming.trust, Trust::System);
        assert_eq!(settings.smtp_server().trust, expected, "{host}");
    }
}

/// Later connections of the account ask for the name anew. For a stranger's they are bound to the
/// internet for good, whether the settings come from the look-up or from the kept account.
#[test]
fn an_account_from_outside_stays_bound_to_the_internet() {
    for (origin, expected) in [
        (Origin::Table, Reach::Anywhere),
        (Origin::Typed, Reach::Anywhere),
        (Origin::MailServer, Reach::Internet),
        (Origin::Dns, Reach::Internet),
        (Origin::Website, Reach::Internet),
        (Origin::Guess, Reach::Internet),
        (Origin::Thunderbird, Reach::Internet),
    ] {
        let found = settings("mail.example.org", origin);
        let kept = Ready::of_account(found.incoming.clone(), found.outgoing.clone(), origin);
        for settings in [&found, &*kept] {
            let (incoming, outgoing) = (settings.imap_server(), settings.smtp_server());
            assert_eq!(incoming.reach, expected, "{origin:?}");
            assert_eq!(outgoing.reach, expected, "{origin:?}");
            assert_eq!((incoming.port, outgoing.port), (993, 587));
        }
    }
}
