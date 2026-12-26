//! Which key is used for whom, from what is known here. It asks nobody, so it can run at every letter of an address. **Before a mail
//! is sealed it runs again**, with the keys as they are then.
//!
//! One message has one way, S/MIME or OpenPGP, for everybody:
//!
//! 1. a way in which everybody has a usable key, we among them. If both are: that of the message that is answered, then the one with
//!    more keys that are compared or vouched for, then that of the account's own first key;
//! 2. otherwise the way in which the fewest are missing, and those are named.

use my_mail_store::{KeyAddress, KeyKind, KeyRef};

/// How far a key of somebody is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// The user compared it and it is **not** theirs.
    NotTheirs,
    /// Nobody knows more than that it came.
    Seen,
    /// Somebody who is trusted for mail says whose it is.
    Vouched,
    /// The user compared it.
    Compared,
}

/// A key somebody may be written to with.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub(crate) key: KeyRef,
    pub(crate) standing: Standing,
    /// Whether it can be encrypted for now: it is for that, hasn't ended, and wasn't taken back.
    pub(crate) is_usable: bool,
    /// Whether the user went for it himself, at a server or in a file. Others came with a mail, and **whoever writes one chooses the key in
    /// it and the name on it**.
    pub(crate) was_asked_for: bool,
    /// When it was first seen for this person, in any unit that grows.
    pub(crate) first_seen: i64,
}

impl Candidate {
    /// A certificate says whose it is only if somebody vouches for it; a key of OpenPGP says so itself, and is used as it came.
    fn is_allowed(&self) -> bool {
        let is_known = match self.standing {
            Standing::NotTheirs => false,
            Standing::Seen => self.key.kind() == KeyKind::OpenPgp,
            Standing::Vouched | Standing::Compared => true,
        };
        self.is_usable && is_known
    }
}

/// Somebody the mail goes to, with every key that is here for the address.
#[derive(Debug, Clone)]
pub(crate) struct Person {
    pub(crate) address: KeyAddress,
    pub(crate) keys: Vec<Candidate>,
}

/// The key for one person in one way.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Pick<'a> {
    pub(crate) key: &'a KeyRef,
    pub(crate) is_known: bool,
    /// It took the place of one that was compared, or came by itself where another was already, and wasn't compared itself.
    pub(crate) asks_first: bool,
}

impl Person {
    pub(crate) fn pick(&self, way: KeyKind) -> Option<Pick<'_>> {
        let of_way = || self.keys.iter().filter(|one| one.key.kind() == way);
        let allowed = || of_way().filter(|one| one.is_allowed());
        let newest = |standing| {
            let all = allowed().filter(move |one| one.standing == standing);
            all.max_by_key(|one| one.first_seen)
        };
        let compared = newest(Standing::Compared);
        let vouched = newest(Standing::Vouched);
        let seen = newest(Standing::Seen);
        // Also one that ended or was taken back: that it was compared once is why the next one is asked about.
        let last_compared = of_way()
            .filter(|one| one.standing == Standing::Compared)
            .map(|one| one.first_seen)
            .max();
        let is_after = |one: &&Candidate| last_compared.is_some_and(|last| one.first_seen > last);
        // Somebody who has a newer key may not have the old one any more.
        let best = seen.filter(is_after).or(compared).or(vouched).or(seen)?;
        // The other way's keys count too, if somebody knows them to be theirs.
        let was_before = |one: &Candidate| {
            let counts = match one.standing {
                Standing::NotTheirs => false,
                Standing::Seen => one.key.kind() == way,
                Standing::Vouched | Standing::Compared => true,
            };
            counts && one.key != best.key && one.first_seen <= best.first_seen
        };
        let came_by_itself = !best.was_asked_for && self.keys.iter().any(was_before);
        Some(Pick {
            key: &best.key,
            is_known: best.standing != Standing::Seen,
            asks_first: best.standing == Standing::Seen
                && (last_compared.is_some() || came_by_itself),
        })
    }
}

/// What is known of the mail and of us.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ours<'a> {
    /// The ways for which the account has a usable key, the first key's first.
    pub(crate) ways: &'a [KeyKind],
    /// The way of the message that is answered.
    pub(crate) answers: Option<KeyKind>,
}

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Chosen {
    /// Everybody can read it.
    Everybody {
        way: KeyKind,
        /// In the order of the people.
        keys: Vec<(KeyAddress, KeyRef)>,
        /// Those with a new key that nobody compared ([`Pick::asks_first`]): the user says yes first.
        ask_first: Vec<KeyAddress>,
    },
    /// These have no key that can be used.
    Missing {
        way: KeyKind,
        people: Vec<KeyAddress>,
    },
    /// Everybody has one, but some only certificates and others only keys.
    NoCommonWay {
        certificate: Vec<KeyAddress>,
        key: Vec<KeyAddress>,
    },
    /// The account has none itself.
    NoKeyOfOurs,
}

/// See the head of this file.
pub(crate) fn choose(people: &[Person], ours: Ours<'_>) -> Chosen {
    struct Way<'a> {
        way: KeyKind,
        picks: Vec<Option<Pick<'a>>>,
    }
    impl Way<'_> {
        fn missing(&self) -> usize {
            self.picks.iter().filter(|pick| pick.is_none()).count()
        }

        fn known(&self) -> usize {
            let picks = self.picks.iter().flatten();
            picks.filter(|pick| pick.is_known).count()
        }
    }
    let mut ways: Vec<Way<'_>> = Vec::new();
    for way in ours.ways {
        if ways.iter().all(|known| known.way != *way) {
            let picks = people.iter().map(|person| person.pick(*way)).collect();
            ways.push(Way { way: *way, picks });
        }
    }
    let has_all = |way: &Way<'_>| way.missing() == 0;
    // What is equally good stays in the order of our keys.
    ways.sort_by_key(|one| {
        let is_answer = Some(one.way) == ours.answers;
        let known = if has_all(one) { one.known() } else { 0 };
        (one.missing(), !is_answer, std::cmp::Reverse(known))
    });
    let Some(best) = ways.first() else {
        return Chosen::NoKeyOfOurs;
    };
    let named = |is_named: &dyn Fn(usize) -> bool| -> Vec<KeyAddress> {
        let people = people.iter().enumerate().filter(|(at, _)| is_named(*at));
        people.map(|(_, person)| person.address.clone()).collect()
    };
    if has_all(best) {
        let picks = people.iter().zip(best.picks.iter().flatten());
        let keys = picks.map(|(person, pick)| (person.address.clone(), pick.key.clone()));
        let asks = |at: usize| best.picks[at].as_ref().is_some_and(|pick| pick.asks_first);
        return Chosen::Everybody {
            way: best.way,
            keys: keys.collect(),
            ask_first: named(&asks),
        };
    }
    let has = |way: KeyKind, at: usize| {
        let mut ways = ways.iter().filter(|one| one.way == way);
        ways.any(|one| one.picks[at].is_some())
    };
    if (0..people.len()).all(|at| has(KeyKind::Smime, at) || has(KeyKind::OpenPgp, at)) {
        return Chosen::NoCommonWay {
            certificate: named(&|at| !has(KeyKind::OpenPgp, at)),
            key: named(&|at| !has(KeyKind::Smime, at)),
        };
    }
    Chosen::Missing {
        way: best.way,
        people: named(&|at| best.picks[at].is_none()),
    }
}
