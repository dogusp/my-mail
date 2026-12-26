//! Keys for the tests of the hub: who has one, whether ours can be opened, and what goes wrong. What is "encrypted" here can be read by
//! nobody who looks for its words, and says who could open it. The real program and real keys are in `keys/tests/protecting.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_compose::Recipient;
use my_mail_confine::Secret;
use my_mail_mime::{Cover, CoverOptions, Outgoing, Readers, SubjectOutside};
use my_mail_model::DraftId;
use my_mail_store::{KeyKind, OwnKeyId, Protection};
use tokio::sync::{mpsc, oneshot, watch};

use super::support::Gate;
use crate::keys::{ForDrafts, NoPassphrase};
use crate::protection::{
    Again, Asked, Coming, NotProtected, Opened, Opens, OwnSealed, OwnState, Protects, Reading,
    Ready, Standing, SubjectInside, ToKeep, Unsure, Wish,
};

/// How something goes wrong, made anew each time.
pub(super) type Fails = fn() -> NotProtected;
/// What is in an encrypted message.
type Inside = Arc<dyn Fn() -> Opened + Send + Sync>;

pub(super) struct State {
    /// Ours.
    pub(super) own: OwnState,
    /// The people who have a key, and the name of one that has to be asked about.
    pub(super) people: BTreeMap<String, Option<&'static str>>,
    pub(super) always: BTreeSet<String>,
    /// With what all of them have.
    pub(super) way: KeyKind,
    /// The keys can't be asked, and whether everybody counts as marked for that.
    pub(super) standing_fails: Option<(Fails, bool)>,
    /// Nothing is answered while this is so.
    pub(super) is_silent: bool,
    /// Encrypting a draft fails.
    pub(super) close_fails: Option<Fails>,
    /// Making a mail fails.
    pub(super) make_fails: Option<Fails>,
    /// The next mail is made only when it opens.
    pub(super) making_waits: Option<Arc<Gate>>,
    /// The same for a draft.
    pub(super) closing_waits: Option<Arc<Gate>>,
    /// What is in an encrypted message that is answered.
    pub(super) inside: Option<Inside>,
    /// Whether nothing is there that could look into a message, from the next start on.
    pub(super) is_missing: bool,
    /// Its subject, when that stands only inside.
    pub(super) subject: Option<&'static str>,
    pub(super) is_needed: bool,
    /// The keys of these addresses, the first of which closes their drafts. The others have [`key`] alone.
    pub(super) keys: BTreeMap<String, Vec<OwnKeyId>>,
    /// Those that are about to be removed.
    going: BTreeSet<OwnKeyId>,
    /// Keys whose passphrase the user keeps, and hasn't said yet.
    pub(super) shut: BTreeSet<OwnKeyId>,
    /// Those that were removed.
    pub(super) gone: BTreeSet<OwnKeyId>,
}

pub(super) struct Locks {
    state: Mutex<State>,
    drafts: Mutex<Option<mpsc::UnboundedSender<ForDrafts>>>,
    pub(super) news: watch::Sender<u64>,
}

/// The passphrase that opens our key.
pub(super) const PASSPHRASE: &str = "open sesame";

pub(super) fn key() -> OwnKeyId {
    OwnKeyId::from_bytes([1; 16])
}

/// Another one of ours, and the passphrase that opens it.
pub(super) fn another() -> OwnKeyId {
    OwnKeyId::from_bytes([2; 16])
}

pub(super) const ANOTHER_PASSPHRASE: &str = "open barley";

fn passphrase_of(which: OwnKeyId) -> &'static str {
    if which == key() {
        PASSPHRASE
    } else {
        ANOTHER_PASSPHRASE
    }
}

impl Default for Locks {
    /// Nobody has a key.
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                own: OwnState::None,
                people: BTreeMap::new(),
                always: BTreeSet::new(),
                way: KeyKind::OpenPgp,
                standing_fails: None,
                is_silent: false,
                close_fails: None,
                make_fails: None,
                making_waits: None,
                closing_waits: None,
                inside: None,
                is_missing: false,
                subject: None,
                is_needed: false,
                keys: BTreeMap::new(),
                going: BTreeSet::new(),
                shut: BTreeSet::new(),
                gone: BTreeSet::new(),
            }),
            drafts: Mutex::new(None),
            news: watch::Sender::new(0),
        }
    }
}

const LOCK: &str = "closed for ";

/// What is written into the drafts of the account at the server, though not by us.
pub(super) fn made_by_others(message: &str) -> String {
    let lines = message.split("\r\n");
    let lines: Vec<_> = lines
        .filter(|line| !line.starts_with("X-My-Mail-Draft"))
        .collect();
    lines.join("\r\n")
}

/// What `content` is for whoever has no key.
fn locked(readers: &str, content: &[u8]) -> Vec<u8> {
    let content: Vec<u8> = content.iter().map(|byte| byte ^ 0x5a).collect();
    // No line of a message is longer than a server takes.
    let mut all = format!("{LOCK}{readers}:").into_bytes();
    for line in BASE64_STANDARD.encode(content).as_bytes().chunks(76) {
        all.extend_from_slice(b"\r\n");
        all.extend_from_slice(line);
    }
    all.extend_from_slice(b"\r\n");
    all
}

/// Who can open it, and what is in it.
pub(super) fn unlocked(sealed: &[u8]) -> Option<(String, Vec<u8>)> {
    let sealed = std::str::from_utf8(sealed).ok()?;
    let (readers, content) = sealed.strip_prefix(LOCK)?.split_once(':')?;
    let content: String = content.split_whitespace().collect();
    let content = BASE64_STANDARD.decode(content).ok()?;
    let content = content.into_iter().map(|byte| byte ^ 0x5a).collect();
    Some((readers.to_owned(), content))
}

/// The same of a draft at a server.
pub(super) fn draft_inside(message: &[u8]) -> Option<(String, String)> {
    let message = std::str::from_utf8(message).ok()?;
    let (sealed, _) = message[message.find(LOCK)?..].split_once("\r\n--")?;
    let (readers, content) = unlocked(sealed.as_bytes())?;
    Some((readers, String::from_utf8(content).ok()?))
}

/// Who can open a whole message, and what is in it.
pub(super) fn inside(message: &[u8]) -> Option<(String, String)> {
    let at = message.windows(4).position(|four| four == b"\r\n\r\n")?;
    let (readers, content) = unlocked(&message[at + 4..])?;
    Some((readers, String::from_utf8(content).ok()?))
}

impl Locks {
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Changes something and says so, as the page of the keys does.
    pub(super) fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.news.send_modify(|news| *news += 1);
    }

    /// We have a key, and so have these.
    pub(super) fn with(&self, people: &[&str]) {
        self.change(|state| {
            state.own = ours(None);
            let people = people.iter().map(|one| ((*one).to_owned(), None));
            state.people = people.collect();
        });
    }

    pub(super) fn waits(&self, why: Option<NoPassphrase>) {
        self.change(|state| state.own = ours(why));
    }

    /// What the drafts are told of the keys, for a hub that begins.
    pub(super) fn say(&self) -> mpsc::UnboundedReceiver<ForDrafts> {
        let (drafts, said) = mpsc::unbounded_channel();
        *self.drafts.lock().unwrap() = Some(drafts);
        said
    }

    fn tell(&self, what: ForDrafts) {
        let drafts = self.drafts.lock().unwrap();
        assert!(drafts.as_ref().unwrap().send(what).is_ok());
    }

    /// This key is to be removed; the answer says which would be lost with it.
    pub(super) fn leaves(&self, key: OwnKeyId) -> oneshot::Receiver<BTreeSet<DraftId>> {
        self.state().going.insert(key);
        let (reply, answer) = oneshot::channel();
        self.tell(ForDrafts::Leave { key, reply });
        answer
    }

    /// It is not removed after all.
    pub(super) fn stays(&self) {
        self.state().going.clear();
        self.tell(ForDrafts::Stays);
    }

    /// It is gone, and nothing opens what was closed for it.
    pub(super) fn is_removed(&self, key: OwnKeyId) {
        self.change(|state| {
            state.gone.insert(key);
        });
    }

    /// This address has these keys from now on, and closes its drafts with the first.
    pub(super) fn has(&self, account: &str, keys: &[OwnKeyId]) {
        self.change(|state| {
            state.keys.insert(account.to_owned(), keys.to_vec());
        });
    }
}

fn ours(waits: Option<NoPassphrase>) -> OwnState {
    OwnState::Ready { key: key(), waits }
}

impl State {
    fn standing(&self, wish: &Wish) -> Standing {
        let without = |one: &&String| !self.people.contains_key(*one);
        let missing: Vec<_> = wish.people.iter().filter(without).cloned().collect();
        let ask_first = wish.people.iter().filter_map(|one| {
            let name = (*self.people.get(one)?)?;
            Some((one.clone(), name.to_owned()))
        });
        Standing {
            own: self.own.clone(),
            reading: if wish.people.is_empty() || self.own == OwnState::None {
                Reading::Nobody
            } else if missing.is_empty() {
                Reading::Everybody {
                    way: self.way,
                    ask_first: ask_first.collect(),
                }
            } else {
                Reading::Missing(missing)
            },
            always: !wish.people.is_empty()
                && wish.people.iter().all(|one| self.always.contains(one)),
        }
    }

    fn opens(&self) -> Result<(), NotProtected> {
        match &self.own {
            OwnState::None => Err(NotProtected::NoKeyOfOurs),
            OwnState::Ready { waits: None, .. } => Ok(()),
            OwnState::Ready {
                key,
                waits: Some(why),
            } => Err(NotProtected::Locked(*key, *why)),
            OwnState::Over {
                over,
                is_certificate,
            } => Err(NotProtected::Over {
                over: *over,
                is_certificate: *is_certificate,
            }),
            OwnState::Broken => Err(NotProtected::Broken),
        }
    }
}

impl State {
    fn closing(&self, account: &str) -> Result<OwnKeyId, NotProtected> {
        let mine = self.keys.get(account).cloned();
        let mut mine = mine.unwrap_or_else(|| vec![key()]).into_iter();
        let used = mine.find(|one| !self.going.contains(one) && !self.gone.contains(one));
        used.filter(|_| self.own != OwnState::None)
            .ok_or(NotProtected::NoKeyOfOurs)
    }
}

/// For whom a draft of this address is closed. Only our other key is named.
fn closed_for(account: &str, its: OwnKeyId) -> String {
    if its == key() {
        account.to_owned()
    } else {
        format!("{account} with another key")
    }
}

fn fails(how: Option<Fails>) -> Result<(), NotProtected> {
    how.map_or(Ok(()), |how| Err(how()))
}

async fn pass(gate: Option<Arc<Gate>>) {
    if let Some(gate) = gate {
        gate.pass().await;
    }
}

fn header(name: &str, people: &[Recipient]) -> String {
    if people.is_empty() {
        return String::new();
    }
    let people: Vec<_> = people
        .iter()
        .map(|one| format!("<{}>", one.address()))
        .collect();
    format!("{name}: {}\r\n", people.join(", "))
}

impl Protects for Locks {
    fn standing(&self, wish: Wish) -> Coming<'_, Result<Standing, Unsure>> {
        Box::pin(async move {
            while self.state().is_silent {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            let state = self.state();
            match state.standing_fails {
                Some((why, always)) => Err(Unsure { why: why(), always }),
                None => Ok(state.standing(&wish)),
            }
        })
    }

    fn unlock(
        &self,
        key: OwnKeyId,
        words: Option<(Secret, bool)>,
    ) -> Coming<'_, Result<(), NotProtected>> {
        Box::pin(async move {
            if words.is_some_and(|(words, _)| *words != *passphrase_of(key).as_bytes()) {
                return Err(NotProtected::Locked(key, NoPassphrase::Ask));
            }
            let mut state = self.state();
            state.shut.remove(&key);
            if matches!(&state.own, OwnState::Ready { key: its, .. } if *its == key) {
                state.own = OwnState::Ready { key, waits: None };
            }
            Ok(())
        })
    }

    fn always(&self, people: Vec<String>, is_on: bool) -> Coming<'_, Result<(), NotProtected>> {
        Box::pin(async move {
            let mut state = self.state();
            for one in people {
                if is_on {
                    state.always.insert(one);
                } else {
                    state.always.remove(&one);
                }
            }
            Ok(())
        })
    }

    fn marked(&self, people: Vec<String>) -> Coming<'_, Result<Vec<String>, NotProtected>> {
        Box::pin(async move {
            let state = self.state();
            if let Some((why, _)) = state.standing_fails {
                return Err(why());
            }
            let is_marked = people.into_iter().filter(|one| state.always.contains(one));
            Ok(is_marked.collect())
        })
    }

    fn needed(&self, is_so: bool) {
        self.state().is_needed = is_so;
    }

    fn close(
        &self,
        account: String,
        content: Vec<u8>,
    ) -> Coming<'_, Result<OwnSealed, NotProtected>> {
        Box::pin(async move {
            // As the real one: the key is chosen before anything is waited for.
            let key = self.state().closing(&account);
            let gate = self.state().closing_waits.take();
            pass(gate).await;
            let state = self.state();
            fails(state.close_fails)?;
            let key = key?;
            Ok(OwnSealed {
                bytes: locked(&closed_for(&account, key), &content),
                key,
            })
        })
    }

    fn closes_with(&self, account: String) -> Coming<'_, Result<OwnKeyId, NotProtected>> {
        Box::pin(async move { self.state().closing(&account) })
    }

    fn draft(
        &self,
        account: String,
        message: Outgoing,
        mark: [u8; 16],
        note: Vec<u8>,
    ) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        Box::pin(async move {
            let state = self.state();
            fails(state.close_fails)?;
            let key = state.closing(&account)?;
            // As the real one, which opens what it made.
            if state.shut.contains(&key) {
                return Err(NotProtected::Locked(key, NoPassphrase::Ask));
            }
            state.opens()?;
            let options = CoverOptions {
                cover: Cover::Encrypted {
                    subject: SubjectOutside::Hidden,
                    readers: Readers::OwnDraft {
                        mark: Some(mark),
                        note: Some(note),
                    },
                },
                is_international: false,
                autocrypt: None,
            };
            let mut payload = Vec::new();
            message.covered(&options)?.write_payload(&mut payload)?;
            let mut whole = header("From", std::slice::from_ref(&message.from));
            whole += &header("To", &message.to);
            whole += &header("Cc", &message.cc);
            let mark = mark.iter().fold(String::new(), |mut all, byte| {
                write!(all, "{byte:02x}").unwrap();
                all
            });
            write!(
                whole,
                "Subject: [...]\r\nDate: Thu, 24 Dec 2026 08:00:00 +0000\r\nMessage-ID: {}\r\n\
                 X-My-Mail-Draft: {mark}\r\nMIME-Version: 1.0\r\n\
                 Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"parts\"\r\n\r\n\
                 --parts\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
                 --parts\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\r\n",
                message.message_id()?.as_str()
            )
            .unwrap();
            let mut whole = whole.into_bytes();
            whole.extend(locked(&closed_for(&account, key), &payload));
            whole.extend_from_slice(b"\r\n--parts--\r\n");
            Ok(whole)
        })
    }

    fn open(&self, sealed: Vec<u8>) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        Box::pin(async move {
            let (readers, content) = unlocked(&sealed).ok_or(NotProtected::Unreadable)?;
            let its = if readers.ends_with(" with another key") {
                another()
            } else {
                key()
            };
            let state = self.state();
            if state.gone.contains(&its) {
                return Err(NotProtected::NoKeyOfOurs);
            }
            if state.shut.contains(&its) {
                return Err(NotProtected::Locked(its, NoPassphrase::Ask));
            }
            if its == key()
                && !matches!(&state.own, OwnState::Ready { key: used, .. } if *used != its)
            {
                state.opens()?;
            }
            Ok(content)
        })
    }

    fn prepare(
        &self,
        wish: Wish,
        protection: Protection,
        accepted: Vec<String>,
    ) -> Coming<'_, Result<Ready, NotProtected>> {
        Box::pin(async move {
            let gate = self.state().making_waits.take();
            pass(gate).await;
            let state = self.state();
            state.opens()?;
            if protection == Protection::Encrypted {
                match state.standing(&wish).reading {
                    Reading::Everybody { mut ask_first, .. } => {
                        ask_first.retain(|(_, key)| !accepted.contains(key));
                        if !ask_first.is_empty() {
                            let new = ask_first.into_iter().map(|(who, _)| who).collect();
                            return Err(NotProtected::AskFirst(new));
                        }
                    }
                    Reading::Missing(who) => return Err(NotProtected::Missing(who)),
                    Reading::NoCommonWay { .. } | Reading::Nobody => {
                        return Err(NotProtected::NoCommonWay);
                    }
                }
            }
            Ok(Ready::made_up(protection, state.way))
        })
    }

    fn protect<'a>(
        &'a self,
        ready: &'a Ready,
        message: Outgoing,
        cover: Readers,
        mut readers: Vec<String>,
    ) -> Coming<'a, Result<Vec<u8>, NotProtected>> {
        Box::pin(async move {
            fails(self.state().make_fails)?;
            let is_closed = ready.protection == Protection::Encrypted;
            // As the real one: S/MIME hides no subject.
            let is_hidden = ready.way == KeyKind::OpenPgp;
            let options = CoverOptions {
                cover: if is_closed {
                    Cover::Encrypted {
                        subject: if is_hidden {
                            SubjectOutside::Hidden
                        } else {
                            SubjectOutside::Readable
                        },
                        readers: cover.clone(),
                    }
                } else {
                    Cover::Signed { with_bcc: false }
                },
                is_international: false,
                autocrypt: None,
            };
            let mut payload = Vec::new();
            message.covered(&options)?.write_payload(&mut payload)?;
            let mut whole = header("From", std::slice::from_ref(&message.from));
            if let Readers::OneOfBcc(one) = &cover {
                whole += &header("Bcc", std::slice::from_ref(one));
            } else {
                whole += &header("To", &message.to);
                whole += &header("Cc", &message.cc);
            }
            if is_closed && !is_hidden {
                write!(whole, "Subject: {}\r\n", message.subject.as_str()).unwrap();
            }
            let id = message.message_id()?;
            write!(
                whole,
                "Date: Thu, 24 Dec 2026 08:00:00 +0000\r\nMessage-ID: {}\r\nMIME-Version: 1.0\r\n",
                id.as_str()
            )
            .unwrap();
            let mut whole = whole.into_bytes();
            if is_closed {
                whole.extend_from_slice(b"\r\n");
                readers.push(message.from.address().to_string());
                whole.extend(locked(&readers.join(" "), &payload));
            } else {
                whole.extend_from_slice(b"X-Signed: yes\r\n\r\n");
                whole.extend(payload);
            }
            Ok(whole)
        })
    }
}

impl Opens for Locks {
    fn open(&self, _: Asked) -> Coming<'_, Option<(Opened, ToKeep)>> {
        Box::pin(async move {
            let (inside, subject) = {
                let state = self.state();
                (state.inside.clone()?, state.subject)
            };
            let inside = inside();
            let hidden = subject.map(|subject| SubjectInside {
                subject: my_mail_model::Subject::new(subject),
                is_hidden: true,
            });
            let kept = ToKeep {
                protection: my_mail_model::MessageProtection::Encrypted,
                subject: hidden.or_else(|| inside.subject_beside(&inside.view).cloned()),
                key: None,
                chosen: Vec::new(),
            };
            Some((inside, kept))
        })
    }

    fn say_again<'a>(&'a self, opened: &'a Opened) -> Coming<'a, Again> {
        Box::pin(async move { Again::Said(Box::new(opened.view.clone())) })
    }

    fn look_up<'a>(&'a self, _: &'a Opened) -> Coming<'a, bool> {
        Box::pin(async { false })
    }

    fn has_key(&self, _: Vec<u8>) -> Coming<'_, bool> {
        Box::pin(async { true })
    }
}
