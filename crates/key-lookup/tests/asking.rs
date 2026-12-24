//! What goes out, and what is made of the answers of servers that do as they like. The helper that looks at keys is not here:
//! `crates/seal-helper/tests/key_lookup.rs` has whole searches with real keys.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, SystemTime};

use common::{Internet, Name, Page, header};
use my_mail_key_lookup::{Place, Problem, Publication, Search};
use my_mail_seal::Seals;
use my_mail_seal::facts::{PgpKey, WhyWithdrawn, Withdrawn};
use my_mail_seal::pgp::{Fingerprint, PublicKeys};

const ADDRESS: &str = "Joe.Doe@Example.org";
/// The address of the draft, section 3.1.
const SPECIAL: &str = "openpgpkey.example.org/.well-known/openpgpkey/example.org/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe";
const DIRECT: &str =
    "example.org/.well-known/openpgpkey/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe";
const LIST: &str = "keys.openpgp.org/vks/v1/by-email/Joe.Doe@Example.org";
const UPLOAD: &str = "keys.openpgp.org/vks/v1/upload";
const VERIFY: &str = "keys.openpgp.org/vks/v1/request-verify";

/// Runs a test that may not take longer than this, whatever hangs.
fn within(seconds: u64, test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let limit = Duration::from_secs(seconds);
    runtime
        .block_on(async { tokio::time::timeout(limit, test).await })
        .unwrap();
}

/// A search that needs no helper, as nothing it finds has the wanted address.
async fn find(internet: &Internet, address: &str) -> Search {
    let seals = Seals::at("/nonexistent");
    let lookup = internet.lookup();
    let found = lookup.find(&seals, address, SystemTime::now());
    let found = found.await.unwrap();
    assert!(found.offers.is_empty() && found.over.is_empty());
    found
}

fn get(address: &str) -> String {
    format!("GET {address}")
}

#[test]
fn the_domain_is_asked_first_and_then_the_list() {
    within(60, async {
        let internet = Internet::usual().await;
        assert_eq!(find(&internet, ADDRESS).await.problems, []);
        let requests = internet.requests();
        assert_eq!(requests.len(), 2);
        for request in &requests {
            // Who asks is not said, and nothing is remembered.
            assert_eq!(header(request, "user-agent").unwrap(), "my-mail");
            for name in [
                "cookie",
                "referer",
                "from",
                "accept-language",
                "authorization",
            ] {
                assert_eq!(header(request, name), None, "{name}");
            }
        }
        find(&internet, ADDRESS).await;
        assert_eq!(internet.asked(), [get(SPECIAL), get(LIST)]);

        // What is no address, or none of the internet, is nobody's business.
        for address in [
            "",
            "joe",
            "joe@localhost",
            "joe@nas.local",
            "joe@[192.0.2.1]",
            "a b@example.org",
        ] {
            assert_eq!(find(&internet, address).await.problems, []);
            assert_eq!(internet.requests().len(), 0, "{address}");
        }
        // Nothing in an address leads elsewhere.
        find(&internet, "a/../b?c#d%2f&l=x+y@example.org").await;
        let asked = internet.asked();
        assert!(
            asked[0].ends_with("?l=a%2F..%2Fb%3Fc%23d%252f%26l%3Dx%2By"),
            "{asked:?}"
        );
        assert!(
            asked[1].ends_with("/by-email/a%2F..%2Fb%3Fc%23d%252f&l=x+y@example.org"),
            "{asked:?}"
        );
    });
}

#[test]
fn the_web_server_of_the_domain_is_asked_only_if_there_is_no_other() {
    within(60, async {
        for (special, own, asked, is_silent) in [
            (Some(Name::Here), Some(Name::Here), Some(SPECIAL), false),
            (Some(Name::HereByV6), None, Some(SPECIAL), false),
            (None, Some(Name::Here), Some(DIRECT), false),
            (Some(Name::Empty), Some(Name::Here), Some(DIRECT), false),
            (None, None, None, false),
            (None, Some(Name::Empty), None, false),
            (Some(Name::Silent), Some(Name::Here), None, true),
            (Some(Name::Broken), Some(Name::Here), None, true),
            (None, Some(Name::Silent), None, true),
        ] {
            let names = [("openpgpkey.example.org", special), ("example.org", own)];
            let names = names.into_iter().filter_map(|(name, is)| Some((name, is?)));
            let internet = Internet::new(&names.collect::<Vec<_>>()).await;
            let found = find(&internet, ADDRESS).await;
            let silent = [(Place::Domain, Problem::NoAnswer)];
            let expected: &[_] = if is_silent { &silent } else { &[] };
            assert_eq!(found.problems, expected, "{special:?} {own:?}");
            let expected: Vec<_> = asked.into_iter().chain([LIST]).map(get).collect();
            assert_eq!(internet.asked(), expected, "{special:?} {own:?}");
        }
    });
}

#[test]
fn a_redirect_goes_only_to_the_public_internet() {
    within(60, async {
        let internet = Internet::usual().await;
        let problem = async |page: Page| {
            internet.put(SPECIAL, page);
            let found = find(&internet, ADDRESS).await;
            found.problems.first().map(|(_, problem)| *problem)
        };
        // Five are followed, and no sixth.
        for at in 0..6 {
            let next = format!("https://www.example.net/{}", at + 1);
            internet.put(&format!("www.example.net/{at}"), Page::To(next));
        }
        internet.put("www.example.net/6", Page::Status(404));
        let to = |target: &str| Page::To(target.to_owned());
        assert_eq!(problem(to("https://www.example.net/2")).await, None);
        assert_eq!(internet.asked().len(), 7);
        assert_eq!(
            problem(to("https://www.example.net/1")).await,
            Some(Problem::Unexpected)
        );
        internet.requests();
        // In the same place, by a short address.
        assert_eq!(problem(to("/elsewhere")).await, None);
        assert_eq!(internet.asked()[1], "GET openpgpkey.example.org/elsewhere");
        for target in [
            "http://www.example.net/6",
            "https://www.example.net:8443/6",
            "https://joe@www.example.net/6",
            "https://127.0.0.1/",
            "https://router.local/",
            "https://localhost/",
            "file:///etc/passwd",
            "https://",
        ] {
            assert_eq!(
                problem(to(target)).await,
                Some(Problem::Unexpected),
                "{target}"
            );
            assert_eq!(internet.asked(), [get(SPECIAL), get(LIST)], "{target}");
        }
        // The time is for all of them together.
        let wait = Duration::from_millis(700);
        for at in 10..14 {
            let next = format!("https://www.example.net/{}", at + 1);
            internet.put(&format!("www.example.net/{at}"), Page::SlowlyTo(next, wait));
        }
        assert_eq!(
            problem(to("https://www.example.net/10")).await,
            Some(Problem::NoAnswer)
        );
        internet.requests();
        // A public name that leads into the person's own network.
        let inside = to("https://inside.example.net/");
        assert_eq!(problem(inside).await, Some(Problem::NoAnswer));
        assert_eq!(internet.asked(), [get(SPECIAL), get(LIST)]);
    });
}

#[test]
fn what_is_no_answer_is_said() {
    within(60, async {
        let internet = Internet::usual().await;
        for (page, domain, list) in [
            (Page::Status(410), None, None),
            (
                Page::Status(401),
                Some(Problem::Unexpected),
                Some(Problem::Unexpected),
            ),
            (
                Page::Status(500),
                Some(Problem::Unexpected),
                Some(Problem::Unexpected),
            ),
            (
                Page::Status(204),
                Some(Problem::Unexpected),
                Some(Problem::Unexpected),
            ),
            (
                Page::Status(302),
                Some(Problem::Unexpected),
                Some(Problem::Unexpected),
            ),
            (Page::Status(429), Some(Problem::Busy), Some(Problem::Busy)),
            (
                Page::Endless,
                Some(Problem::Unexpected),
                Some(Problem::Unexpected),
            ),
            (
                Page::Silent,
                Some(Problem::NoAnswer),
                Some(Problem::NoAnswer),
            ),
            // A web server with a page for everything has no key; the list has no such page.
            (
                Page::File(b"<html>Welcome</html>".to_vec()),
                None,
                Some(Problem::Unexpected),
            ),
            // The list sends nobody elsewhere.
            (
                Page::To("https://www.example.net/".into()),
                None,
                Some(Problem::Unexpected),
            ),
        ] {
            internet.put(SPECIAL, page.clone());
            internet.put(LIST, page.clone());
            let domain = domain.map(|problem| (Place::Domain, problem));
            let list = list.map(|problem| (Place::PublicList, problem));
            let expected: Vec<_> = domain.into_iter().chain(list).collect();
            assert_eq!(
                find(&internet, ADDRESS).await.problems,
                expected,
                "{page:?}"
            );
        }
    });
}

#[test]
fn a_key_for_others_is_not_even_looked_at() {
    within(60, async {
        let internet = Internet::usual().await;
        internet.put(SPECIAL, Page::File(key("Eve <eve@example.org>")));
        // The helper would be missing.
        assert_eq!(find(&internet, ADDRESS).await.problems, []);
        assert_eq!(internet.asked(), [get(SPECIAL), get(LIST)]);
        internet.put(SPECIAL, Page::File(key("Joe <joe.doe@example.org>")));
        let seals = Seals::at("/nonexistent");
        let found = internet
            .lookup()
            .find(&seals, ADDRESS, SystemTime::now())
            .await;
        assert!(found.is_err());
    });
}

/// A key as far as it is read here.
fn key(name: &str) -> Vec<u8> {
    let length = u8::try_from(name.len()).unwrap();
    [
        &[0xc6, 7, 4, 0, 0, 0, 0, 27, 1, 0xcd, length][..],
        name.as_bytes(),
    ]
    .concat()
}

/// What the helper would say of it.
fn facts(public: &PublicKeys) -> PgpKey {
    PgpKey {
        name: public.names()[0].unwrap(),
        names: vec![],
        addresses: vec![],
        made: 0,
        ended: None,
        withdrawn: None,
        signs: true,
        encrypts: true,
        encrypts_until: None,
        said: None,
        is_unclear: false,
        subkeys: vec![],
    }
}

#[test]
fn our_own_key_is_published_with_one_address() {
    within(60, async {
        let internet = Internet::usual().await;
        let names = [
            &key("Joe <joe.doe@example.org>")[..],
            &key("Joe <joe@example.net>")[9..],
        ];
        let public = PublicKeys::read(&names.concat()).unwrap();
        let own = facts(&public);
        let hex = own.name.to_string();
        let answer = |key: &str, address: &str, state: &str| {
            let text = format!(
                "{{\"token\":\"t\",\"key_fpr\":\"{key}\",\"status\":{{\"{address}\":\"{state}\"}},\"new\":1}}"
            );
            Page::File(text.into_bytes())
        };
        let publish = async |upload: Page, verify: Page| {
            internet.put(UPLOAD, upload);
            internet.put(VERIFY, verify);
            internet.lookup().publish(ADDRESS, &public, &own).await
        };
        let good = |state| answer(&hex, "joe.doe@example.org", state);
        let done = publish(good("unpublished"), good("pending")).await;
        assert_eq!(done, Ok(Publication::Asked));
        let requests = internet.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            header(&requests[0], "content-type").unwrap(),
            "application/json"
        );
        let body = requests[0].split_once("\r\n\r\n").unwrap().1;
        let text = body
            .strip_prefix("{\"keytext\":\"")
            .unwrap()
            .strip_suffix("\"}")
            .unwrap();
        let sent = PublicKeys::read(text.replace("\\n", "\n").as_bytes()).unwrap();
        assert_eq!(
            sent,
            PublicKeys::read(&key("Joe <joe.doe@example.org>")).unwrap()
        );
        assert!(requests[1].ends_with("{\"token\":\"t\",\"addresses\":[\"Joe.Doe@Example.org\"]}"));

        assert_eq!(
            publish(good("published"), Page::Silent).await,
            Ok(Publication::Shown)
        );
        assert_eq!(internet.requests().len(), 1);
        assert_eq!(
            publish(good("pending"), good("published")).await,
            Ok(Publication::Shown)
        );
        let other = answer(&"CD".repeat(20), "joe.doe@example.org", "published");
        for (upload, verify, problem) in [
            (good("revoked"), Page::Silent, Problem::Unexpected),
            (other, Page::Silent, Problem::Unexpected),
            (
                answer(&hex, "eve@example.org", "published"),
                Page::Silent,
                Problem::Unexpected,
            ),
            (
                Page::File(b"{}".to_vec()),
                Page::Silent,
                Problem::Unexpected,
            ),
            (Page::Status(400), Page::Silent, Problem::Unexpected),
            (Page::Status(429), Page::Silent, Problem::Busy),
            (
                Page::To("https://www.example.net/".into()),
                Page::Silent,
                Problem::Unexpected,
            ),
            (
                good("unpublished"),
                good("unpublished"),
                Problem::Unexpected,
            ),
            (good("unpublished"), Page::Silent, Problem::NoAnswer),
        ] {
            assert_eq!(publish(upload, verify).await, Err(problem));
        }
        // A key without this address, and several at once.
        internet.requests();
        let lookup = internet.lookup();
        assert_eq!(
            lookup.publish("eve@example.org", &public, &own).await,
            Err(Problem::Unexpected)
        );
        let two = PublicKeys::read(&key("joe.doe@example.org").repeat(2)).unwrap();
        assert_eq!(
            lookup.publish(ADDRESS, &two, &own).await,
            Err(Problem::Unexpected)
        );
        assert_eq!(internet.requests().len(), 0);
    });
}

#[test]
fn another_key_than_the_one_that_was_meant_never_goes_out() {
    within(60, async {
        let internet = Internet::usual().await;
        let public = PublicKeys::read(&key("Joe <joe.doe@example.org>")).unwrap();
        let mut other = facts(&public);
        other.name = Fingerprint::V4([0xab; 20]);
        // One that mail for it cannot be read with here, and the same after it was taken back.
        let mut closed = facts(&public);
        closed.encrypts = false;
        let mut back = closed.clone();
        back.withdrawn = Some(Withdrawn {
            when: None,
            why: WhyWithdrawn::Unsafe,
        });
        for (own, sent) in [(other, 0), (closed, 0), (back, 1)] {
            let done = internet.lookup().publish(ADDRESS, &public, &own).await;
            assert_eq!(done, Err(Problem::Unexpected));
            assert_eq!(internet.requests().len(), sent);
        }
    });
}
