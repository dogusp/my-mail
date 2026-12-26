//! The made-up helper, its keys and files, and everything around them.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use my_mail_auth::{Ask, KeyEntry};
use my_mail_confine::Secret;
use my_mail_model::{DisplayName, Timestamp};
use my_mail_store::{
    KeyForm, KeyKind, KeyName, KeyPart, KeyRef, KeySource, KeyStore, KeyWithdrawal, OwnKey,
    OwnKeyId, StoredForm, WhyWithdrawn,
};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use tokio::sync::{Mutex as Lock, oneshot};

use crate::accounts::tests::support::FakeVault;
use crate::keys::entries::Entries;
use crate::keys::locksmith::{Locksmith, Moment, key_address, seconds};
use crate::keys::own::Keys;
use crate::keys::workshop::{
    Fault, Forged, Found, InFile, KeyFacts, KeyOver, LeftOut, PlaceTrouble, PublicFacts, Taken,
    Whose, Workshop,
};

/// The account of the tests.
pub(super) const ME: &str = "me@example.com";
/// What the user types as a passphrase.
pub(super) const WORDS: &str = "seven small green boats";

const MARK: &str = "@@";
pub(super) const DAY: i64 = 24 * 60 * 60;

pub(super) fn secret(text: &str) -> Secret {
    text.to_owned().into()
}

/// One second for the whole run: a made-up key that is made up again is the same, to the byte.
pub(super) fn today() -> i64 {
    static TODAY: LazyLock<i64> = LazyLock::new(|| seconds(SystemTime::now()));
    *TODAY
}

/// A made-up key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Made {
    /// Which one it is.
    pub(super) no: u8,
    pub(super) is_smime: bool,
    pub(super) addresses: Vec<String>,
    pub(super) parts: Vec<u8>,
    pub(super) missing: Vec<u8>,
    pub(super) until: Option<i64>,
    pub(super) said: i64,
}

/// Something that is under a passphrase.
#[derive(Serialize, Deserialize)]
struct Under<T> {
    words: String,
    what: T,
}

/// A structure of DER.
fn der(tag: u8, inside: &[u8]) -> Vec<u8> {
    let length = inside.len();
    let digits = length.to_be_bytes();
    let from = digits.iter().position(|digit| *digit != 0).unwrap_or(7);
    let digits = &digits[from..];
    match u8::try_from(length) {
        Ok(length) if length < 0x80 => [&[tag, length][..], inside].concat(),
        _ => {
            let count = 0x80 | u8::try_from(digits.len()).unwrap();
            [&[tag, count][..], digits, inside].concat()
        }
    }
}

/// The form of PKCS #8 under a passphrase, with this in place of what is sealed.
fn pkcs8(inside: &[u8]) -> Vec<u8> {
    const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13];
    const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12];
    const AES: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42];
    let mut inside = inside.to_vec();
    inside.resize(inside.len().next_multiple_of(16), b' ');
    let salt = der(0x30, &[der(4, &[1; 16]), der(2, &[8, 0])].concat());
    let from = der(0x30, &[der(6, PBKDF2), salt].concat());
    let cipher = der(0x30, &[der(6, AES), der(4, &[2; 16])].concat());
    let how = [der(6, PBES2), der(0x30, &[from, cipher].concat())].concat();
    der(0x30, &[der(0x30, &how), der(4, &inside)].concat())
}

fn certificate(inside: &[u8]) -> Vec<u8> {
    let said = der(0x30, &der(4, inside));
    der(0x30, &[said, der(0x30, &[]), der(3, &[0, 1])].concat())
}

fn packet(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&[0xc0 | tag, 0xff][..], &length, body].concat()
}

/// The form of a private key of OpenPGP, sealed with Argon2 and OCB.
fn pgp(no: u8, inside: &[u8]) -> Vec<u8> {
    let head = [&[4, 0, 0, 0, 1, 27][..], &[no; 32]].concat();
    let sealed = [
        &[253, 9, 2, 4][..],
        &[1; 16 + 3],
        &[2; 15],
        inside,
        &[3; 16],
    ]
    .concat();
    packet(5, &[head, sealed].concat())
}

fn marked(what: &impl Serialize) -> Vec<u8> {
    format!("{MARK}{}{MARK}", serde_json::to_string(what).unwrap()).into_bytes()
}

fn read<T: for<'a> Deserialize<'a>>(bytes: &[u8]) -> Option<T> {
    let text = String::from_utf8_lossy(bytes);
    let inside = text.split(MARK).nth(1)?;
    serde_json::from_str(inside).ok()
}

impl Made {
    /// A key of OpenPGP for the account, two years long.
    pub(super) fn pgp(no: u8) -> Self {
        Self {
            no,
            is_smime: false,
            addresses: vec![ME.to_owned()],
            parts: vec![1, 2],
            missing: Vec::new(),
            until: Some(today() + 700 * DAY),
            said: today() - DAY,
        }
    }

    pub(super) fn smime(no: u8) -> Self {
        Self {
            is_smime: true,
            parts: Vec::new(),
            ..Self::pgp(no)
        }
    }

    pub(super) fn kind(&self) -> KeyKind {
        if self.is_smime {
            KeyKind::Smime
        } else {
            KeyKind::OpenPgp
        }
    }

    pub(super) fn key(&self) -> KeyRef {
        if self.is_smime {
            KeyRef::smime(&[self.no; 300], &certificate(&marked(self)))
        } else {
            KeyRef::openpgp(KeyName::new(&[self.no; 32]).unwrap())
        }
    }

    pub(super) fn form(&self, words: &str) -> KeyForm {
        let sealed = marked(&Under {
            words: words.to_owned(),
            what: self.clone(),
        });
        let part = |is_missing| {
            move |part: &u8| {
                let mut name = [self.no; 32];
                name[31] = *part;
                KeyPart {
                    name: KeyName::new(&name).unwrap(),
                    algorithm: *part,
                    is_missing,
                }
            }
        };
        let here = self.parts.iter().map(part(false));
        KeyForm {
            sealed: if self.is_smime {
                pkcs8(&sealed)
            } else {
                pgp(self.no, &sealed)
            },
            public: if self.is_smime {
                certificate(&marked(self))
            } else {
                let head = [&[4, 0, 0, 0, 1, 27][..], &[self.no; 32]].concat();
                [packet(6, &head), packet(13, &marked(self))].concat()
            },
            above: Vec::new(),
            parts: here.chain(self.missing.iter().map(part(true))).collect(),
        }
    }

    fn facts(&self, now: SystemTime) -> KeyFacts {
        let is_good = self.until.is_none_or(|until| until > seconds(now));
        KeyFacts {
            kind: self.kind(),
            fingerprint: format!("{:02X}", self.no).repeat(32),
            names: vec![DisplayName::new("Alex")],
            addresses: self
                .addresses
                .iter()
                .filter_map(|one| key_address(one))
                .collect(),
            issuer: self.is_smime.then(|| DisplayName::new("Example Ltd")),
            made: self.said,
            until: self.until,
            said: Some(self.said),
            signs: is_good && !self.missing.contains(&1),
            encrypts: is_good && !self.missing.contains(&2),
            is_withdrawn: false,
            can_be_renewed: !self.is_smime,
            missing: self.missing.clone(),
        }
    }

    pub(super) fn forged(&self, words: &str, now: SystemTime) -> Forged {
        Forged {
            key: self.key(),
            form: self.form(words),
            facts: self.facts(now),
        }
    }

    /// The key a form is, and its passphrase.
    pub(super) fn of(form: &KeyForm) -> (Self, String) {
        let under: Under<Self> = read(&form.sealed).unwrap();
        (under.what, under.words)
    }
}

/// A file with these keys under one passphrase, of a form that only the helper looks into.
pub(super) fn file(words: &str, keys: &[Made]) -> Secret {
    let under = Under {
        words: words.to_owned(),
        what: keys.to_vec(),
    };
    der(0x30, &marked(&under))[..].into()
}

/// A file with keys of OpenPGP, each under a passphrase of its own.
pub(super) fn ring(keys: &[(&str, Made)]) -> Secret {
    let all = keys.iter().map(|(words, key)| key.form(words).sealed);
    all.collect::<Vec<_>>().concat()[..].into()
}

/// What the helper is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Step {
    Probe,
    Make,
    Take,
    Look,
    Open,
    Relock,
    Renew,
    BackUp,
    CheckBackup,
    Find,
    ReadPublic,
    Whose,
    LookAtAll,
    Voucher,
    Publish,
}

/// Tells that somebody came, and lets him go on.
type Gate = (oneshot::Sender<()>, oneshot::Receiver<()>);

#[derive(Default)]
struct Inside {
    faults: Mutex<HashMap<Step, VecDeque<Fault>>>,
    steps: Mutex<Vec<Step>>,
    gates: Mutex<HashMap<Step, Gate>>,
    made: AtomicU8,
    left_out: Mutex<Vec<LeftOut>>,
    found: Mutex<VecDeque<Found>>,
    files: Mutex<VecDeque<Whose>>,
    list: Mutex<Option<PlaceTrouble>>,
    asked: Mutex<Vec<String>>,
}

/// A helper that makes up what it is asked for.
#[derive(Clone, Default)]
pub(super) struct FakeWorkshop(Arc<Inside>);

impl FakeWorkshop {
    /// The next one fails so.
    pub(super) fn fail(&self, step: Step, fault: Fault) {
        let mut faults = self.0.faults.lock().unwrap();
        faults.entry(step).or_default().push_back(fault);
    }

    /// The next one of these stops: the first says when it is there, and with the second it goes on.
    pub(super) fn stop_at(&self, step: Step) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let ((came, is_there), (go, may_go)) = (oneshot::channel(), oneshot::channel());
        self.0.gates.lock().unwrap().insert(step, (came, may_go));
        (is_there, go)
    }

    /// The next file has this too, which can't be taken.
    pub(super) fn will_leave_out(&self, what: LeftOut) {
        self.0.left_out.lock().unwrap().push(what);
    }

    /// What the next search, or the next file, has.
    pub(super) fn will_find(&self, found: Found) {
        self.0.found.lock().unwrap().push_back(found);
    }

    /// Whom the next file has something for.
    pub(super) fn will_have(&self, whose: Whose) {
        self.0.files.lock().unwrap().push_back(whose);
    }

    /// The public list fails from now on.
    pub(super) fn list_fails(&self, why: PlaceTrouble) {
        *self.0.list.lock().unwrap() = Some(why);
    }

    /// For whom anybody was asked, or told, over the network.
    pub(super) fn asked(&self) -> Vec<String> {
        self.0.asked.lock().unwrap().clone()
    }

    pub(super) fn count(&self, step: Step) -> usize {
        let steps = self.0.steps.lock().unwrap();
        steps.iter().filter(|one| **one == step).count()
    }

    async fn enter(&self, step: Step) -> Result<(), Fault> {
        self.0.steps.lock().unwrap().push(step);
        let gate = self.0.gates.lock().unwrap().remove(&step);
        if let Some((came, go)) = gate {
            let _ = came.send(());
            let _ = go.await;
        }
        let mut faults = self.0.faults.lock().unwrap();
        let fault = faults.get_mut(&step).and_then(VecDeque::pop_front);
        fault.map_or(Ok(()), Err)
    }

    fn unlocked(form: &KeyForm, passphrase: &Secret) -> Result<Made, Fault> {
        let (key, words) = Made::of(form);
        if words.as_bytes() == &passphrase[..] {
            Ok(key)
        } else {
            Err(Fault::WrongPassphrase)
        }
    }
}

fn text(words: &Secret) -> &str {
    std::str::from_utf8(words).unwrap()
}

#[allow(clippy::unused_async_trait_impl)] // The real one waits for the helper.
impl Workshop for FakeWorkshop {
    async fn probe(&self) -> Result<(), Fault> {
        self.enter(Step::Probe).await
    }

    async fn make(
        &self,
        _: &str,
        address: &str,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Forged, Fault> {
        self.enter(Step::Make).await?;
        let key = Made {
            addresses: vec![address.to_owned()],
            said: seconds(now),
            ..Made::pgp(200 + self.0.made.fetch_add(1, Ordering::SeqCst))
        };
        Ok(key.forged(text(passphrase), now))
    }

    async fn take(
        &self,
        item: &InFile,
        words: &Secret,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Taken, Fault> {
        self.enter(Step::Take).await?;
        let (keys, under) = match item {
            InFile::Pgp(key) => {
                let under: Under<Made> = read(key.packets()).ok_or(Fault::BadFile)?;
                (vec![under.what], under.words)
            }
            InFile::Smime(file) => {
                let under: Under<Vec<Made>> = read(file).ok_or(Fault::BadFile)?;
                (under.what, under.words)
            }
        };
        if under != text(words) {
            return Err(Fault::WrongPassphrase);
        }
        let keys = keys.iter().map(|key| key.forged(text(passphrase), now));
        Ok(Taken {
            keys: keys.collect(),
            left_out: std::mem::take(&mut *self.0.left_out.lock().unwrap()),
        })
    }

    async fn look(&self, _: KeyKind, form: &KeyForm, now: SystemTime) -> Result<KeyFacts, Fault> {
        self.enter(Step::Look).await?;
        let key: Made = read(&form.public).ok_or(Fault::BadFile)?;
        let facts = key.facts(now);
        let is_whole = key.missing.is_empty();
        Ok(KeyFacts {
            signs: facts.signs && is_whole,
            encrypts: facts.encrypts && is_whole,
            ..facts
        })
    }

    async fn open(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<KeyFacts, Fault> {
        self.enter(Step::Open).await?;
        let key = Self::unlocked(form, passphrase)?;
        assert_eq!(key.kind(), kind);
        Ok(key.facts(now))
    }

    async fn relock(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        new: &Secret,
        _: SystemTime,
    ) -> Result<KeyForm, Fault> {
        self.enter(Step::Relock).await?;
        let key = Self::unlocked(form, passphrase)?;
        assert_eq!(key.kind(), kind);
        Ok(key.form(text(new)))
    }

    async fn renew(
        &self,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Forged, Fault> {
        self.enter(Step::Renew).await?;
        let key = Made {
            until: Some(seconds(now) + 1000 * DAY),
            said: seconds(now),
            ..Self::unlocked(form, passphrase)?
        };
        Ok(key.forged(text(passphrase), now))
    }

    async fn back_up(
        &self,
        _: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        words: &Secret,
        _: SystemTime,
    ) -> Result<Vec<u8>, Fault> {
        self.enter(Step::BackUp).await?;
        if words.len() < 12 {
            return Err(Fault::TooShort);
        }
        let key = Self::unlocked(form, passphrase)?;
        Ok(file(text(words), &[key]).to_vec())
    }

    async fn check_backup(
        &self,
        _: KeyKind,
        form: &KeyForm,
        file: &[u8],
        words: &Secret,
        _: SystemTime,
    ) -> Result<(), Fault> {
        self.enter(Step::CheckBackup).await?;
        let under: Under<Vec<Made>> = read(file).ok_or(Fault::BadFile)?;
        assert_eq!(under.words, text(words));
        assert_eq!(under.what, [Made::of(form).0]);
        Ok(())
    }

    async fn find(&self, address: &str, _: SystemTime) -> Result<Found, Fault> {
        self.enter(Step::Find).await?;
        self.0.asked.lock().unwrap().push(address.to_owned());
        Ok(self.0.found.lock().unwrap().pop_front().unwrap_or_default())
    }

    async fn read_public(&self, _: &[u8], _: &str, _: SystemTime) -> Result<Found, Fault> {
        self.enter(Step::ReadPublic).await?;
        Ok(self.0.found.lock().unwrap().pop_front().unwrap_or_default())
    }

    async fn whose(&self, _: &[u8], _: SystemTime) -> Result<Whose, Fault> {
        self.enter(Step::Whose).await?;
        Ok(self.0.files.lock().unwrap().pop_front().unwrap_or_default())
    }

    async fn look_at_all(
        &self,
        keys: &[(KeyKind, &[u8])],
        now: SystemTime,
    ) -> Result<Vec<Option<PublicFacts>>, Fault> {
        self.enter(Step::LookAtAll).await?;
        let facts = keys.iter().map(|(_, public)| {
            let key: Made = read(public)?;
            let ended = key.until.filter(|until| *until <= seconds(now));
            let addresses = key.addresses.iter().filter_map(|one| key_address(one));
            Some(PublicFacts {
                names: addresses
                    .map(|one| (DisplayName::new("Paul Novak"), one))
                    .collect(),
                until: key.until,
                over: if key.missing.contains(&2) {
                    Some(KeyOver::NotForMail)
                } else {
                    ended.map(KeyOver::Ended)
                },
            })
        });
        Ok(facts.collect())
    }

    async fn voucher(
        &self,
        _: &[u8],
        _: &[Vec<u8>],
        companies: Vec<Vec<u8>>,
        _: &str,
        _: SystemTime,
    ) -> Result<Option<DisplayName>, Fault> {
        self.enter(Step::Voucher).await?;
        // A company the user trusts vouches for everybody here.
        Ok((!companies.is_empty()).then(|| DisplayName::new("Example Ltd")))
    }

    fn public_file(&self, _: KeyKind, public: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok([b"a file with ", public].concat())
    }

    async fn cleaned(&self, _: KeyKind, public: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(public.to_vec())
    }

    fn merged(&self, _: KeyKind, here: &[u8], found: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(if here == found {
            here.to_vec()
        } else {
            [here, found].concat()
        })
    }

    async fn publish(
        &self,
        _: &KeyForm,
        address: &str,
        _: SystemTime,
    ) -> Result<Result<bool, PlaceTrouble>, Fault> {
        self.enter(Step::Publish).await?;
        self.0.asked.lock().unwrap().push(address.to_owned());
        Ok(self.0.list.lock().unwrap().map_or(Ok(true), Err))
    }
}

/// The time the tests make.
#[derive(Clone)]
pub(super) struct Clock(Arc<Mutex<Moment>>);

impl Clock {
    /// Goes on, by the clock nobody can set and by that of the day.
    pub(super) fn on(&self, steady: u64, day: i64) {
        let mut now = self.0.lock().unwrap();
        *now = now.later(Duration::from_secs(steady), day);
    }
}

type TestKeys = Keys<FakeVault, FakeWorkshop>;

/// Everything around the keys.
pub(super) struct World {
    pub(super) folder: TempDir,
    pub(super) vault: Arc<FakeVault>,
    pub(super) work: FakeWorkshop,
    pub(super) clock: Clock,
    pub(super) keys: TestKeys,
}

async fn keys_in(
    folder: &TempDir,
    vault: &Arc<FakeVault>,
    work: &FakeWorkshop,
    clock: &Clock,
) -> TestKeys {
    let store = KeyStore::open(folder.path()).await.unwrap();
    let entries = Entries::new(Arc::clone(vault), Arc::new(Lock::new(())));
    let clock = clock.clone();
    let now = move || *clock.0.lock().unwrap();
    let smith = Locksmith::with_clock(store.clone(), entries, work.clone(), now);
    Keys::new(store, Arc::new(smith))
}

pub(super) fn named(own: &StoredForm) -> KeyEntry {
    KeyEntry::from_bytes(*own.entry.unwrap().as_bytes())
}

impl World {
    pub(super) async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (vault, work) = (Arc::default(), FakeWorkshop::default());
        let clock = Clock(Arc::new(Mutex::new(Moment::now())));
        let keys = keys_in(&folder, &vault, &work, &clock).await;
        Self {
            folder,
            vault,
            work,
            clock,
            keys,
        }
    }

    /// my-mail ends and starts again.
    pub(super) async fn start_again(&mut self) {
        self.start_again_after(|_| ()).await;
    }

    /// The same, and meanwhile this happens to the folder with the keys.
    pub(super) async fn start_again_after(&mut self, change: impl FnOnce(&Path)) {
        self.keys.store.clone().close().await.unwrap();
        change(self.folder.path());
        self.keys = keys_in(&self.folder, &self.vault, &self.work, &self.clock).await;
    }

    pub(super) async fn all(&self) -> Vec<OwnKey> {
        self.keys.store.own_keys().await.unwrap()
    }

    pub(super) async fn one(&self, key: OwnKeyId) -> OwnKey {
        let all = self.all().await;
        all.into_iter().find(|one| one.id == key).unwrap()
    }

    pub(super) async fn stored(&self, key: OwnKeyId) -> (StoredForm, Made, String) {
        let stored = self.keys.store.own_key(key).await.unwrap();
        let (made, words) = Made::of(&stored.form);
        (stored, made, words)
    }

    /// Whether a key opens with what the credential store has for it.
    pub(super) async fn opens(&self, key: OwnKeyId) -> bool {
        let (stored, _, words) = self.stored(key).await;
        let entry = stored.entry.expect("it is in the credential store");
        let kept = self.keys.smith.entries.read(entry, Ask::Nobody).await;
        kept.unwrap()
            .is_some_and(|kept| kept[..] == *words.as_bytes())
    }

    /// The key is taken back for good, as the store knows it.
    pub(super) async fn take_back(&self, key: OwnKeyId) {
        let (stored, made, _) = self.stored(key).await;
        let withdrawal = KeyWithdrawal {
            key: made.key(),
            why: WhyWithdrawn::Unsafe,
            since: None,
            source: KeySource::Own,
            learnt_at: Timestamp::now(),
        };
        let store = &self.keys.store;
        let change = store.change_own_key(key, stored.id, stored.form, None, Some(withdrawal));
        change.await.unwrap();
    }

    /// Whether mail from the account is written with this key.
    pub(super) async fn writes(&self, key: OwnKeyId) -> bool {
        let one = self.one(key).await;
        one.addresses
            .iter()
            .any(|(address, is_used)| address.as_str() == ME && *is_used)
    }

    pub(super) async fn make(&self) -> OwnKeyId {
        self.keys.make("Alex", ME, None).await.unwrap()
    }

    /// Nothing is here and nothing is left over, whatever was tried.
    pub(super) async fn is_empty(&self) -> bool {
        let work = self.keys.store.own_key_work().await.unwrap();
        self.all().await.is_empty()
            && work.unfinished.is_empty()
            && work.unneeded.is_empty()
            && self.vault.passphrases() == 0
    }
}
