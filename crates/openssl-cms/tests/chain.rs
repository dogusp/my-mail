//! Certificates and those above them, and what was taken back.
#![allow(clippy::unwrap_used)]

#[path = "common/authority.rs"]
mod authority;

use authority::{Authority, DAY, Wish, now, time};
use my_mail_openssl_cms::{Certificate, Chain, End, Question, Taken, Use, judge};
use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::rsa::Rsa;

/// A root, one below it, and a person.
struct Three {
    root: Authority,
    below: Authority,
    mara: Authority,
}

fn three() -> Three {
    let root = Wish::authority("Root").alone();
    let below = Wish::authority("Below").by(&root);
    let mara = Wish::person("Mara").by(&below);
    Three { root, below, mara }
}

/// What is asked, in the simplest words.
struct Asked<'a> {
    who: &'a Authority,
    others: Vec<&'a Authority>,
    roots: Vec<&'a Authority>,
    lists: Vec<Vec<u8>>,
    answers: Vec<Vec<u8>>,
    /// When it was used, in days from today.
    day: i64,
    purpose: Use,
}

impl Three {
    fn ask(&self) -> Asked<'_> {
        Asked {
            who: &self.mara,
            others: vec![&self.below],
            roots: vec![&self.root],
            lists: vec![],
            answers: vec![],
            day: -10,
            purpose: Use::Signs,
        }
    }
}

impl Asked<'_> {
    fn judge(&self) -> Chain {
        let read = |one: &&Authority| Certificate::read(&one.der()).unwrap();
        judge(&Question {
            certificate: &read(&self.who),
            others: &self.others.iter().map(read).collect::<Vec<_>>(),
            roots: &self.roots.iter().map(read).collect::<Vec<_>>(),
            lists: &self.lists,
            answers: &self.answers,
            at: time(now() + self.day * DAY),
            now: time(now()),
            purpose: self.purpose,
        })
        .unwrap()
    }

    fn end(&self) -> End {
        let chain = self.judge();
        assert_eq!(chain.links.is_empty(), chain.end == End::Untrusted);
        chain.end
    }

    /// Whether the person's certificate was taken back.
    fn taken(&self) -> Taken {
        self.judge().links[0].taken
    }
}

#[test]
fn a_chain_ends_at_somebody_who_is_trusted() {
    let all = three();
    assert_eq!(all.ask().end(), End::Trusted);
    assert_eq!(all.ask().judge().links.len(), 2);
    let encrypts = Asked {
        purpose: Use::Encrypts,
        ..all.ask()
    };
    assert_eq!(encrypts.end(), End::Trusted);
    // Nobody is trusted for being in the message, nor for having the name of somebody who is.
    let forged = Wish::authority("Root").alone();
    for (roots, others) in [
        (vec![], vec![&all.below, &all.root]),
        (vec![&forged], vec![&all.below, &all.root]),
        (vec![&all.root], vec![]),
    ] {
        let asked = Asked {
            others,
            roots,
            ..all.ask()
        };
        assert_eq!(asked.end(), End::Untrusted);
    }
    // One that is trusted itself needs nobody above.
    let itself = Asked {
        others: vec![],
        roots: vec![&all.mara],
        ..all.ask()
    };
    let judged = itself.judge();
    assert_eq!((judged.end, judged.links.len()), (End::Trusted, 0));
    // Whom the person trusts need not be at the top.
    let lower = Asked {
        roots: vec![&all.below],
        others: vec![],
        ..all.ask()
    };
    assert_eq!(lower.end(), End::Trusted);
}

#[test]
fn times_are_those_of_the_use() {
    let all = three();
    for (day, end) in [
        (-99, End::Trusted),
        (99, End::Trusted),
        (-101, End::OutOfTime),
        (101, End::OutOfTime),
    ] {
        assert_eq!(Asked { day, ..all.ask() }.end(), end, "{day}");
    }
    // One above counts as well.
    let below = Wish::authority("Below").days(-1000, -50).by(&all.root);
    let mara = Wish::person("Mara").by(&below);
    let asked = |day| Asked {
        who: &mara,
        others: vec![&below],
        day,
        ..all.ask()
    };
    assert_eq!(asked(-60).end(), End::Trusted);
    assert_eq!(asked(-40).end(), End::OutOfTime);
}

#[test]
fn everybody_in_it_has_to_be_allowed_there() {
    let all = three();
    let end = |who: &Authority, others| {
        let asked = Asked {
            who,
            others,
            ..all.ask()
        };
        asked.end()
    };
    let web = Wish::person("Mara").says("extendedKeyUsage", "serverAuth");
    assert_eq!(end(&web.by(&all.below), vec![&all.below]), End::Untrusted);
    let wraps = Wish::person("Mara").says("keyUsage", "keyEncipherment");
    assert_eq!(end(&wraps.by(&all.below), vec![&all.below]), End::Untrusted);
    // A person cannot make certificates.
    let by_mara = Wish::person("Oskar").by(&all.mara);
    let others = vec![&all.mara, &all.below];
    assert_eq!(end(&by_mara, others), End::Untrusted);
    // Somebody who may make them only for one company.
    let only = Wish::authority("Only").says("nameConstraints", "permitted;email:example.com");
    let only = only.by(&all.root);
    let mara = Wish::person("Mara").by(&only);
    assert_eq!(end(&mara, vec![&only]), End::Untrusted);
    // Only for web servers.
    let web = Wish::authority("Web").says("extendedKeyUsage", "serverAuth");
    let web = web.by(&all.root);
    let mara = Wish::person("Mara").by(&web);
    assert_eq!(end(&mara, vec![&web]), End::Untrusted);
}

#[test]
fn weak_certificates_prove_nothing() {
    let all = three();
    let short = Wish {
        key: PKey::from_rsa(Rsa::generate(1024).unwrap()).unwrap(),
        ..Wish::person("Mara")
    };
    let old = Wish {
        hash: MessageDigest::sha1(),
        ..Wish::person("Mara")
    };
    for wish in [short, old] {
        // Fedora's library makes no SHA-1; the one we ship does, and the tests run on both.
        let Some(mara) = wish.try_by(&all.below) else {
            continue;
        };
        let asked = Asked {
            who: &mara,
            ..all.ask()
        };
        assert_eq!(asked.end(), End::Untrusted);
    }
}

#[test]
fn a_chain_is_not_endless() {
    let all = three();
    for (between, end) in [(6, End::Trusted), (7, End::Untrusted)] {
        let mut chain = vec![all.root.clone()];
        for at in 0..between {
            let next = Wish::authority(&format!("Below {at}")).by(&chain[at]);
            chain.push(next);
        }
        let mara = Wish::person("Mara").by(&chain[between]);
        let asked = Asked {
            who: &mara,
            others: chain[1..].iter().collect(),
            ..all.ask()
        };
        assert_eq!(asked.end(), end, "{between}");
    }
}

#[test]
fn a_list_says_who_was_taken_back() {
    let all = three();
    let now = now();
    let taken = |list: Vec<u8>| {
        let asked = Asked {
            lists: vec![b"no list".to_vec(), list],
            ..all.ask()
        };
        asked.taken()
    };
    let new = |entries: &[authority::Entry<'_>]| {
        taken(all.below.list(now - DAY, Some(now + DAY), entries))
    };
    assert_eq!(all.ask().taken(), Taken::Unknown);
    assert_eq!(new(&[]), Taken::No);
    assert_eq!(new(&[(&all.root, now, None)]), Taken::No);
    // Used 10 days ago. Whoever has the key can write any date.
    for reason in [None, Some(0), Some(1), Some(2), Some(6), Some(9)] {
        for when in [now - 20 * DAY, now - 5 * DAY] {
            let back = Taken::Back {
                when: Some(when),
                is_retired: false,
            };
            assert_eq!(new(&[(&all.mara, when, reason)]), back, "{reason:?}");
        }
    }
    for reason in [3, 4, 5] {
        let when = now - 20 * DAY;
        let back = Taken::Back {
            when: Some(when),
            is_retired: true,
        };
        assert_eq!(new(&[(&all.mara, when, Some(reason))]), back);
        let later = (&all.mara, now - 5 * DAY, Some(reason));
        assert_eq!(new(&[later]), Taken::No);
    }
}

#[test]
fn only_the_right_list_counts_and_only_while_it_is_new() {
    let all = three();
    let now = now();
    let taken = |lists: &[Vec<u8>]| {
        let asked = Asked {
            lists: lists.to_vec(),
            ..all.ask()
        };
        asked.taken()
    };
    let old = all.below.list(now - 9 * DAY, Some(now - DAY), &[]);
    let coming = all.below.list(now + DAY, Some(now + 9 * DAY), &[]);
    let endless = all.below.list(now - DAY, None, &[]);
    let others = all.root.list(now - DAY, Some(now + DAY), &[]);
    let forged = Wish::authority("Below").alone();
    let forged = forged.list(now - DAY, Some(now + DAY), &[(&all.mara, now, None)]);
    for list in [&old, &coming, &endless, &others, &forged] {
        assert_eq!(taken(std::slice::from_ref(list)), Taken::Unknown);
    }
    // Who was taken back stays so, also in an old list, and whatever others say.
    let back = [(&all.mara, now - 10 * DAY, Some(1))];
    let old = all.below.list(now - 9 * DAY, Some(now - DAY), &back);
    let new = all.below.list(now - DAY, Some(now + DAY), &[]);
    for lists in [
        vec![old.clone()],
        vec![old.clone(), new.clone()],
        vec![new, old],
    ] {
        assert!(matches!(
            taken(&lists),
            Taken::Back {
                is_retired: false,
                ..
            }
        ));
    }
}

/// Certificates that have ended are left out of the lists.
#[test]
fn for_one_that_ended_the_last_list_before_that_counts() {
    let all = three();
    let mara = Wish::person("Mara").days(-100, -30).by(&all.below);
    let now = now();
    let taken = |made, until| {
        let asked = Asked {
            who: &mara,
            lists: vec![
                all.below
                    .list(now + made * DAY, Some(now + until * DAY), &[]),
            ],
            day: -50,
            ..all.ask()
        };
        asked.taken()
    };
    assert_eq!(taken(-31, -24), Taken::No);
    assert_eq!(taken(-40, -33), Taken::Unknown);
    assert_eq!(taken(-1, 6), Taken::Unknown);
}

#[test]
fn those_above_can_be_taken_back_too() {
    let all = three();
    let now = now();
    let back = [(&all.below, now - 20 * DAY, Some(1))];
    let asked = Asked {
        lists: vec![
            all.below.list(now - DAY, Some(now + DAY), &[]),
            all.root.list(now - DAY, Some(now + DAY), &back),
        ],
        ..all.ask()
    };
    let links = asked.judge().links;
    assert_eq!(links[0].taken, Taken::No);
    assert!(matches!(
        links[1].taken,
        Taken::Back {
            is_retired: false,
            ..
        }
    ));
}

#[test]
fn an_answer_about_one_certificate_counts_as_a_list_does() {
    let all = three();
    let now = now();
    let taken = |answers: Vec<Vec<u8>>| {
        Asked {
            answers,
            ..all.ask()
        }
        .taken()
    };
    let new = (&all.mara, now - DAY, Some(now + DAY));
    let good = all.below.answer(&all.below, new, None);
    assert_eq!(taken(vec![b"no answer".to_vec(), good]), Taken::No);
    let when = now - 20 * DAY;
    for (reason, is_retired) in [(1, false), (4, true)] {
        let back = all.below.answer(&all.below, new, Some((when, reason)));
        let expected = Taken::Back {
            when: Some(when),
            is_retired,
        };
        assert_eq!(taken(vec![back]), expected);
    }
    // Without an end it counts for a day.
    let short = |hours: i64| {
        let made = (&all.mara, now - hours * 3600, None);
        taken(vec![all.below.answer(&all.below, made, None)])
    };
    assert_eq!((short(23), short(25)), (Taken::No, Taken::Unknown));
    // Old, about somebody else, and by somebody who may not say it.
    let old = (&all.mara, now - 9 * DAY, Some(now - DAY));
    let other = (&all.below, now - DAY, Some(now + DAY));
    for answer in [
        all.below.answer(&all.below, old, None),
        all.below.answer(&all.below, other, None),
        all.mara.answer(&all.below, new, None),
        all.root.answer(&all.below, new, None),
    ] {
        assert_eq!(taken(vec![answer]), Taken::Unknown);
    }
    let chosen = Wish::person("Answers").says("extendedKeyUsage", "OCSPSigning");
    let chosen = chosen.by(&all.below);
    let answer = chosen.answer(&all.below, new, None);
    assert_eq!(taken(vec![answer]), Taken::No);
}

#[test]
fn it_says_where_one_could_ask() {
    let all = three();
    let places = "URI:http://lists.example.org/1.crl,URI:ldap://example.org/x";
    let mara = Wish::person("Mara")
        .says("crlDistributionPoints", places)
        .says("authorityInfoAccess", "OCSP;URI:http://ask.example.org/")
        .by(&all.below);
    let asked = Asked {
        who: &mara,
        ..all.ask()
    };
    let links = asked.judge().links;
    assert_eq!(links[0].lists, ["http://lists.example.org/1.crl"]);
    let (address, question) = links[0].ask.as_ref().unwrap();
    assert_eq!(address, "http://ask.example.org/");
    assert!(openssl::ocsp::OcspRequest::from_der(question).is_ok());
    assert!(links[1].lists.is_empty() && links[1].ask.is_none());
}

/// One with the name and the key of `like`, by somebody else.
fn twin<'a>(like: &Authority, name: &'a str) -> Wish<'a> {
    let key = like.key.clone();
    Wish {
        key,
        ..Wish::authority(name)
    }
}

#[test]
fn a_certificate_of_the_same_name_does_not_stand_in_the_way() {
    let all = three();
    let stranger = Wish::authority("Root").alone();
    let web = twin(&all.below, "Below").says("extendedKeyUsage", "serverAuth");
    let ended = twin(&all.below, "Below").days(-1000, -500);
    let bad = [
        // Signed by a stranger with the root's name, not for mail, over, and by nobody at all.
        twin(&all.below, "Below").by(&stranger),
        web.by(&all.root),
        ended.by(&all.root),
        twin(&all.below, "Below").alone(),
        // The name alone, with another key.
        Wish::authority("Below").by(&all.root),
    ];
    let bad: Vec<_> = bad.iter().collect();
    for others in [
        [&bad[..], &[&all.below]].concat(),
        [&[&all.below], &bad[..]].concat(),
    ] {
        let judged = Asked {
            others,
            ..all.ask()
        }
        .judge();
        assert_eq!((judged.end, judged.links.len()), (End::Trusted, 2));
    }
    for one in &bad {
        let others = vec![*one, &all.below];
        assert_eq!(
            Asked {
                others,
                ..all.ask()
            }
            .end(),
            End::Trusted
        );
    }
    // Without the right one there is only the one that is over.
    let only = Asked {
        others: bad,
        ..all.ask()
    };
    assert_eq!(only.end(), End::OutOfTime);
}

#[test]
fn the_way_up_is_found_also_past_a_second_storey() {
    let all = three();
    let stranger = Wish::authority("Middle").alone();
    let middle = Wish::authority("Middle").by(&all.root);
    let below = Wish::authority("Below").by(&middle);
    let mara = Wish::person("Mara").by(&below);
    let web = twin(&below, "Below").says("extendedKeyUsage", "serverAuth");
    let web = web.by(&middle);
    let wrong = twin(&below, "Below").by(&stranger);
    let asked = Asked {
        who: &mara,
        others: vec![&stranger, &wrong, &web, &middle, &below],
        ..all.ask()
    };
    let judged = asked.judge();
    assert_eq!((judged.end, judged.links.len()), (End::Trusted, 3));
}

#[test]
fn many_of_one_name_come_to_an_end() {
    let all = three();
    // Each signs each other.
    let one = Wish::authority("Below").alone();
    let ring: Vec<_> = (0..300).map(|_| twin(&one, "Below").by(&one)).collect();
    let mut others: Vec<_> = ring.iter().collect();
    others.push(&all.below);
    let started = std::time::Instant::now();
    let asked = Asked {
        others,
        ..all.ask()
    };
    assert_eq!(asked.end(), End::Trusted);
    let mara = Wish::person("Mara").by(&one);
    let lost = Asked {
        who: &mara,
        others: ring.iter().collect(),
        ..all.ask()
    };
    assert_eq!(lost.end(), End::Untrusted);
    assert!(started.elapsed().as_secs() < 10);
}
