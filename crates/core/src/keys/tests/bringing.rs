//! Bringing in keys: what is taken from a file, what is told of the rest, and who writes with it afterwards.

use my_mail_store::AskPassphrase;

use super::bench::{DAY, ME, Made, Step, WORDS, World, file, named, ring, secret, today};
use crate::keys::own::{BroughtIn, Came, NotDone, addresses};
use crate::keys::workshop::{Fault, LeftOut};

impl World {
    /// Brings in a file with these keys. All of it works.
    pub(super) async fn bring(&self, keys: &[Made]) -> BroughtIn {
        let (file, words) = (file(WORDS, keys), secret(WORDS));
        let mine = addresses([ME]);
        let came = self.keys.bring_in(&file, &words, None, &mine);
        came.await.unwrap()
    }
}

fn here(came: &BroughtIn) -> Vec<my_mail_store::OwnKeyId> {
    let one = |one: &Came| match one {
        Came::Here(key) => Some(*key),
        _ => None,
    };
    came.keys.iter().filter_map(one).collect()
}

#[tokio::test]
async fn every_key_of_a_file_comes_in_with_a_passphrase_of_its_own() {
    let world = World::new().await;
    world.work.will_leave_out(LeftOut::NoCertificate);
    let came = world.bring(&[Made::pgp(1), Made::smime(2)]).await;
    assert_eq!(came.left_out, [LeftOut::NoCertificate]);
    let keys = here(&came);
    assert_eq!(keys.len(), 2);
    for key in keys {
        assert!(world.opens(key).await);
        assert!(world.writes(key).await, "one of each way");
        assert!(!world.one(key).await.choices.is_made_here);
        assert_ne!(
            world.stored(key).await.2,
            WORDS,
            "that of the file is not kept"
        );
    }
}

#[tokio::test]
async fn the_users_own_passphrase_is_for_the_key_here() {
    let world = World::new().await;
    world
        .keys
        .store
        .ask_for_passphrase(AskPassphrase::AtStart)
        .await
        .unwrap();
    let (file, words) = (file(WORDS, &[Made::pgp(1)]), secret(WORDS));
    let mine = secret("a passphrase of mine");
    let none = world.keys.bring_in(&file, &words, None, &[]).await;
    assert!(matches!(none, Err(NotDone::NoWords)));
    let came = world.keys.bring_in(&file, &words, Some(&mine), &[]).await;
    let key = here(&came.unwrap())[0];
    assert_eq!(world.stored(key).await.2, "a passphrase of mine");
    assert!(!world.writes(key).await, "no account has that address");
}

#[tokio::test]
async fn a_wrong_password_is_asked_for_again_and_nothing_came_in() {
    let world = World::new().await;
    let empty = secret("");
    let one = file(WORDS, &[Made::pgp(1)]);
    let wrong = |why| matches!(why, Err(NotDone::Fault(Fault::WrongPassphrase)));
    assert!(wrong(world.keys.bring_in(&one, &empty, None, &[]).await));
    let two = ring(&[(WORDS, Made::pgp(1)), (WORDS, Made::pgp(2))]);
    assert!(wrong(world.keys.bring_in(&two, &empty, None, &[]).await));
    assert!(world.is_empty().await);
}

#[tokio::test]
async fn one_bad_key_does_not_keep_the_others_out() {
    let world = World::new().await;
    let two = ring(&[("something else", Made::pgp(1)), (WORDS, Made::pgp(2))]);
    let words = secret(WORDS);
    let came = world.keys.bring_in(&two, &words, None, &[]).await.unwrap();
    assert!(matches!(
        came.keys[..],
        [
            Came::NotTaken(NotDone::Fault(Fault::WrongPassphrase)),
            Came::Here(_)
        ]
    ));
    assert_eq!(world.all().await.len(), 1);
    // The same with one that fails only when it is stored.
    world.work.fail(Step::Open, Fault::Broken);
    let came = world.bring(&[Made::pgp(3), Made::pgp(4)]).await;
    assert!(matches!(
        came.keys[..],
        [Came::NotTaken(NotDone::Fault(Fault::Broken)), Came::Here(_)]
    ));
    assert_eq!(world.all().await.len(), 2);
}

#[tokio::test]
async fn a_file_that_is_none_is_told_so() {
    let world = World::new().await;
    for (bytes, expected) in [
        (&b""[..], Fault::BadFile),
        (b"holiday pictures", Fault::BadFile),
        (b"-----BEGIN CERTIFICATE-----\nMA==\n", Fault::OnlyPublic),
        (
            b"-----BEGIN OPENSSH PRIVATE KEY-----\n",
            Fault::Unusable(Vec::new()),
        ),
    ] {
        let file = bytes.into();
        let came = world.keys.bring_in(&file, &secret(""), None, &[]).await;
        let Err(NotDone::Fault(why)) = came else {
            panic!("{came:?}");
        };
        assert_eq!(why, expected);
    }
    let public = Made::pgp(1).form(WORDS).public[..].into();
    let came = world.keys.bring_in(&public, &secret(""), None, &[]).await;
    assert!(matches!(came, Err(NotDone::Fault(Fault::OnlyPublic))));
}

#[tokio::test]
async fn a_key_that_is_here_gains_and_never_loses() {
    let world = World::new().await;
    let whole = Made::pgp(1);
    let key = here(&world.bring(std::slice::from_ref(&whole)).await)[0];
    let before = world.stored(key).await.0;

    // The same file once more, one with a part less, and an older copy.
    let less = Made {
        parts: vec![1],
        said: today(),
        ..whole.clone()
    };
    let older = Made {
        said: whole.said - DAY,
        ..whole.clone()
    };
    for made in [whole.clone(), less, older] {
        let came = world.bring(&[made]).await;
        assert!(matches!(came.keys[..], [Came::Before(same)] if same == key));
        assert_eq!(world.stored(key).await.0, before);
    }

    // One with a part more, and one that was renewed elsewhere.
    let more = Made {
        parts: vec![1, 2, 3],
        ..whole.clone()
    };
    let renewed = Made {
        said: whole.said + DAY,
        ..more.clone()
    };
    for made in [more, renewed] {
        let came = world.bring(std::slice::from_ref(&made)).await;
        assert!(matches!(came.keys[..], [Came::Here(same)] if same == key));
        assert_eq!(world.stored(key).await.1, made);
        assert!(world.opens(key).await);
    }
    assert_eq!(world.all().await.len(), 1);
}

/// A part that only signs, the first one above all, is named only where it is missing.
#[tokio::test]
async fn a_key_file_without_the_part_that_signs_does_not_take_its_place() {
    let world = World::new().await;
    let whole = Made::pgp(1);
    let key = here(&world.bring(std::slice::from_ref(&whole)).await)[0];
    let before = world.stored(key).await.0;
    // One more part that opens mail, renewed since; and the one that signs is kept elsewhere.
    let less = Made {
        parts: vec![1, 2, 3],
        missing: vec![9],
        said: whole.said + DAY,
        ..whole
    };
    let came = world.bring(&[less]).await;
    assert!(matches!(came.keys[..], [Came::Before(same)] if same == key));
    assert_eq!(world.stored(key).await.0, before);
}

#[tokio::test]
async fn a_key_whose_passphrase_is_lost_is_brought_back_by_the_same_file() {
    let world = World::new().await;
    let key = here(&world.bring(&[Made::pgp(1)]).await)[0];
    world.vault.lose(&named(&world.stored(key).await.0));
    let came = world.bring(&[Made::pgp(1)]).await;
    assert_eq!(here(&came), [key]);
    assert!(world.opens(key).await);
}

#[tokio::test]
async fn it_writes_from_an_account_only_where_it_is_better() {
    let world = World::new().await;
    let good = here(&world.bring(&[Made::pgp(1)]).await)[0];
    // Another good one is here for its old mail.
    let second = here(&world.bring(&[Made::pgp(2)]).await)[0];
    assert!(world.writes(good).await && !world.writes(second).await);

    // The other way has a place of its own there. The longer certificate goes first, whichever came first.
    let until = |days| Some(today() + days * DAY);
    let certificate = |no, days| Made {
        until: until(days),
        ..Made::smime(no)
    };
    let year = here(&world.bring(&[certificate(3, 300)]).await)[0];
    let month = here(&world.bring(&[certificate(4, 30)]).await)[0];
    assert!(world.writes(year).await && !world.writes(month).await);
    let longer = here(&world.bring(&[certificate(5, 400)]).await)[0];
    assert!(world.writes(longer).await && !world.writes(year).await);
    assert!(world.writes(good).await, "that is the other way");
}

#[tokio::test]
async fn one_that_ended_gives_its_place_and_takes_none() {
    let world = World::new().await;
    let ended = Made {
        until: Some(today() - DAY),
        ..Made::pgp(1)
    };
    let old = here(&world.bring(std::slice::from_ref(&ended)).await)[0];
    assert!(!world.writes(old).await, "it only opens old mail");
    // One that ended while it was used.
    world
        .keys
        .store
        .use_own_key(old, ME.parse().unwrap())
        .await
        .unwrap();
    let new = here(&world.bring(&[Made::pgp(2)]).await)[0];
    assert!(world.writes(new).await && !world.writes(old).await);
}
