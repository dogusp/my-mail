//! From the bytes of a message to what is shown of it ([`Opened`]).
//!
//! **Opening asks nobody but the helper and the credential store**, and the store only as long as it is open: no server, no window. A
//! certificate is looked up only when the user presses for it ([`Opens::look_up`]).
//!
//! What a signature brings along is kept for the next message: the sender's key, if it bears their address, as "seen in their mail".

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_cms_envelope::Identity;
use my_mail_layers::{
    Closed, Layers, Mark, Own, OwnKeys, Place, Reader, Records, Rules, Signed, Source, Unlock,
    Unlocked, inline_messages,
};
use my_mail_mime::{MessageView, Mime, PartPath, Scheme};
use my_mail_model::{DisplayName, MessageId, MessageProtection, ServerId, Subject, Timestamp};
use my_mail_provider::Readable;
use my_mail_sanitize::{Limits, plain_text};
use my_mail_seal::facts::{Address, WhyWithdrawn, Withdrawn};
use my_mail_seal::pgp::{Fingerprint, PublicKeys};
use my_mail_seal::verdict::{Found, Record, Verdict};
use my_mail_store::{
    AttachmentRecord, BodyKind, KeptBody, KeyAddress, KeyKind, KeyName, KeyRef, KeyWord, OwnKey,
    OwnKeyId, PeerKey, StoreError, WhyWithdrawn as Reason,
};
use my_mail_trust::{Kept, Lookup, Roots};
use tokio::sync::OnceCell;

use super::opened::{Inside, Opened};
use super::say::{self, Around};
use super::view::{
    CannotOpen, EncryptionMark, FrameState, KeyChoice, LookedUp, NotKnown, ProtectedFrame,
    ProtectionDetails, ProtectionNotice as Notice, ProtectionView, SignatureMark, Signer,
};
use crate::accounts::ports::Vault;
use crate::keys::{For, Helper, Keys, Opener, fingerprint, groups_of, key_address};
use crate::reading::{TextBody, attached_file, plain_text_body};

/// The most protected parts of one message that get a frame. The rest are files.
const FRAMES: usize = 8;
/// The most of a key that is taken out of a message's header: those that are sent have a few kilobytes.
const HEADER_KEY: usize = 64 * 1024;
/// The most keys that a message brings along as files.
const KEY_FILES: usize = 5;
/// How the ids of the files inside begin. No server has such an id for an attachment.
const INSIDE: &str = "my-mail:inside:";
/// What stands for the whole message where a part is named.
pub(crate) const WHOLE: &str = "";
/// How the parts are called that are written into the text.
const WRITTEN: &str = "text-";

pub(crate) type Coming<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A key the user chose, and what of it is known in this showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Trying {
    /// For which part.
    pub(crate) part: String,
    /// The key.
    pub(crate) key: OwnKeyId,
    /// Those there were to choose from.
    pub(crate) choices: Vec<KeyChoice>,
    /// Those that didn't open it.
    pub(crate) tried: Vec<OwnKeyId>,
}

/// A message to be looked at.
#[derive(Clone)]
pub(crate) struct Asked {
    /// Which it is.
    pub(crate) message: MessageId,
    /// The message as it came. `None`: only its text is here, and what is written into that.
    pub(crate) source: Option<Arc<Vec<u8>>>,
    /// What the server gave of it.
    pub(crate) outer: Arc<KeptBody>,
    /// When it arrived, as our own server says; of a message that is a file, now.
    pub(crate) arrived: Timestamp,
    /// The address of the account that got it.
    pub(crate) account: String,
    /// Whom the message is shown as being from, where that isn't read from `source`.
    pub(crate) shown_from: Option<String>,
    /// The keys that were chosen for it before, each with its part.
    pub(crate) chosen: Vec<(String, Vec<u8>)>,
    /// The one that is tried now.
    pub(crate) trying: Option<Trying>,
    /// The parts written into the text that the user asked for.
    pub(crate) wanted: Vec<String>,
}

/// What is to be kept of having opened it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToKeep {
    pub(crate) protection: MessageProtection,
    pub(crate) subject: Option<Subject>,
    /// The name of one's own key that opened it.
    pub(crate) key: Option<Vec<u8>>,
    /// The keys the user chose and that opened it, each with its part.
    pub(crate) chosen: Vec<(String, Vec<u8>)>,
}

/// What became of an open message when something about the keys changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Again {
    /// This is said of it now.
    Said(Box<ProtectionView>),
    /// There are other keys of one's own now, so it is worth opening once more.
    Reopen,
}

/// What looks at protected messages. One for the whole core.
pub(crate) trait Opens: Send + Sync {
    /// Looks at a message. `None` when nothing in it is signed as a whole or encrypted.
    fn open(&self, asked: Asked) -> Coming<'_, Option<(Opened, ToKeep)>>;

    /// What is said of it now, with what the user has said of keys since. It needs no helper and changes nothing.
    fn say_again<'a>(&'a self, opened: &'a Opened) -> Coming<'a, Again>;

    /// Asks whether the certificates of its signatures were withdrawn: **only when the user pressed for it**. Whether anything came.
    fn look_up<'a>(&'a self, opened: &'a Opened) -> Coming<'a, bool>;

    /// Whether the user still has the key of this name. Not when nobody can say so.
    fn has_key(&self, name: Vec<u8>) -> Coming<'_, bool>;
}

/// The real one.
pub(crate) struct Opening<V> {
    /// `None` where the keys can't be opened. Then signatures are checked and nothing is decrypted.
    keys: Option<Keys<V, Helper>>,
    helper: Helper,
    roots: OnceCell<Roots>,
    news: Mutex<News>,
    lookup: OnceCell<Option<Lookup>>,
}

/// What was looked up in this run. It isn't written down: it can be asked for again, and tells whose certificates were looked at.
#[derive(Default)]
struct News {
    kept: Arc<Kept>,
    /// By certificate.
    at: HashMap<Vec<u8>, Timestamp>,
}

/// What is known around one message.
#[derive(Default)]
struct Known {
    from: Option<KeyAddress>,
    own: OwnKeys,
    /// One's own keys with what opens them.
    listed: Vec<OwnKey>,
    signers: PublicKeys,
    /// Those the message brought along.
    brought: PublicKeys,
    pgp: Vec<Record<Fingerprint>>,
    smime: Vec<Record<Vec<u8>>>,
    /// What the user said of certificates that aren't here any more.
    smime_gone: Vec<(KeyName, Found)>,
    /// Whether everything that is known could be read.
    is_whole: bool,
    certificates: Vec<Vec<u8>>,
    peers: Vec<PeerKey>,
    /// Whether the message is shown as being from somebody else than it says itself.
    is_shown_as_another: bool,
    /// When a key of theirs that the user had compared was seen last.
    compared_until: Option<Timestamp>,
}

/// The way to one's own keys, if there is one.
struct Door<'a, V>(Option<Opener<'a, V, Helper>>);

impl<V: Vault> Unlock for Door<'_, V> {
    async fn unlock(&self, key: &Own) -> Unlocked {
        match &self.0 {
            Some(opener) => opener.unlock(key).await,
            None => Unlocked::Unavailable,
        }
    }
}

impl<V: Vault> Opening<V> {
    pub(crate) fn new(keys: Option<Keys<V, Helper>>, helper: Helper) -> Self {
        Self {
            keys,
            helper,
            roots: OnceCell::new(),
            news: Mutex::default(),
            lookup: OnceCell::new(),
        }
    }

    fn news(&self) -> std::sync::MutexGuard<'_, News> {
        // Every change of it is one call.
        self.news.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn look(&self, asked: Asked) -> Option<(Opened, ToKeep)> {
        let Some(source) = &asked.source else {
            return self.look_at_text(&asked).await;
        };
        let bytes = Arc::clone(source);
        let read = tokio::task::spawn_blocking(move || Mime::read(bytes.to_vec()));
        let source = match read.await {
            Ok(Ok(mime)) => Source::new(mime),
            Ok(Err(error)) => {
                tracing::debug!(%error, "a protected message can't be read");
                return None;
            }
            Err(error) => {
                tracing::error!(%error, "reading a protected message failed");
                return None;
            }
        };
        let mut known = self.known(Some(&source)).await;
        known.is_shown_as_another = known.is_another_than(asked.shown_from.as_deref());
        let work = self.work(&known, &asked).await;
        let reader = work.reader(&known, &asked, WHOLE);
        let layers = reader.message(&source).await;
        let mut keep = ToKeep {
            protection: MessageProtection::None,
            subject: None,
            key: None,
            chosen: Vec::new(),
        };
        if let Some(layers) = &layers {
            known.meet(layers);
        }
        let mut opened = if let Some(layers) = layers {
            self.whole(&work, &known, &asked, layers, &mut keep).await
        } else {
            let body = readable(&source, true).await?;
            if body.encrypted.is_empty() {
                return None;
            }
            Opened {
                view: ProtectionView::default(),
                rules: source.rules(),
                files: files_of(&source, &body.files, WHOLE),
                body: Some(Arc::new(kept(&asked.outer, body, WHOLE))),
                layers: None,
                keys: known.listed.clone(),
                is_shown_as_another: known.is_shown_as_another,
            }
        };
        let inside = match &opened.layers {
            Some(layers) => layers.inside().ok().cloned(),
            None => Some(source),
        };
        if let Some(inside) = inside {
            self.parts(&work, &known, &asked, &inside, &mut opened, &mut keep)
                .await;
        }
        let is_open_around = opened.view.encryption.is_none() && !opened.view.frames.is_empty();
        if opened.layers.is_none() || is_open_around {
            // What stands around its frames is as open as any mail, signed or not.
            keep.protection = MessageProtection::Partly;
            opened.view.encryption = Some(EncryptionMark::Partly);
        }
        Some((opened, keep))
    }

    /// The helper and the way to the keys, for one message.
    async fn work(&self, known: &Known, asked: &Asked) -> Work<'_, V> {
        let roots = self.roots.get_or_init(|| Roots::load(Vec::new())).await;
        let bench = match &self.keys {
            Some(keys) => Some(keys.smith.bench(For::Eyes).await),
            None => None,
        };
        let door = Door(self.keys.as_ref().map(|keys| keys.smith.opener()));
        let mut tries: Vec<(String, Fingerprint)> = Vec::new();
        let trying = asked.trying.as_ref();
        if let Some(trying) = trying
            && let Some(own) = known.listed.iter().find(|own| own.id == trying.key)
        {
            let name = fingerprint(own.key.name());
            tries.extend(name.map(|name| (trying.part.clone(), name)));
        }
        for (part, name) in &asked.chosen {
            let name = KeyName::new(name).and_then(|name| fingerprint(&name));
            tries.extend(name.map(|name| (part.clone(), name)));
        }
        Work {
            helper: &self.helper,
            bench,
            roots,
            news: Arc::clone(&self.news().kept),
            now: now(),
            door,
            tries,
        }
    }

    /// What is known of the one it says it is from, and of oneself.
    async fn known(&self, source: Option<&Source>) -> Known {
        let mut known = Known::default();
        let message = source.map(|source| source.mime().message());
        let from = message.as_ref().and_then(MessageView::from);
        let from = from.and_then(|from| Address::read(from.address.as_str()));
        if let (Some(from), Some(message)) = (&from, message) {
            known.brought = brought_along(message).only_for(from);
        }
        known.from = from
            .as_ref()
            .and_then(|from| key_address(&from.to_string()));
        let Some(keys) = &self.keys else {
            known.signers = known.brought.clone();
            known.is_whole = true;
            return known;
        };
        if let Err(error) = known.fill(keys, from.as_ref()).await {
            // What is known already still counts: a signature then says "not compared", and never more.
            tracing::warn!(%error, "what is known of keys could not be read");
        } else {
            known.is_whole = true;
        }
        known.signers = PublicKeys::together([&known.signers, &known.brought]);
        known
    }

    /// A message that is protected as a whole.
    async fn whole(
        &self,
        work: &Work<'_, V>,
        known: &Known,
        asked: &Asked,
        layers: Layers,
        keep: &mut ToKeep,
    ) -> Opened {
        let layers = Arc::new(layers);
        let mark = known.mark(&layers);
        let mut rules = layers.rules(&mark);
        let mut view = self.view_of(&layers, known, &mark);
        keep.protection = match (layers.encryption(), layers.place()) {
            (Some(_), _) => MessageProtection::Encrypted,
            (None, _) => MessageProtection::Signed,
        };
        view.is_closed = layers.inside().is_err();
        let (mut body, mut files) = (None, HashMap::new());
        match layers.inside() {
            Err(why) => {
                view.notice = Some(self.closed(work, known, asked, why, WHOLE).await);
            }
            Ok(inside) => {
                if layers.encryption().is_some() {
                    keep.key = work.key_that_opened();
                    keep.chosen
                        .extend(chosen(&layers).map(|key| (WHOLE.to_owned(), key)));
                }
                if layers.headers().is_hidden("subject")
                    && let Some(subject) = layers.headers().field("subject")
                {
                    keep.subject = Some(Subject::new(subject.text()));
                }
                let read = {
                    let (layers, is_plain) = (Arc::clone(&layers), rules.is_plain);
                    tokio::task::spawn_blocking(move || {
                        let shown = layers.shown()?;
                        Some(as_shown(Readable::of(shown), is_plain))
                    })
                };
                if let Ok(Some(read)) = read.await {
                    files = files_of(inside, &read.files, WHOLE);
                    let mut one = kept(&asked.outer, read, WHOLE);
                    if layers.encryption().is_some() {
                        // An invitation inside is a file: no calendar is asked about it.
                        one.meeting = None;
                    }
                    if let Some(message) = layers.headers().inside()
                        && layers.headers().other_sender().is_none()
                    {
                        let answers = message.reply_to().mailboxes;
                        if !answers.is_empty() {
                            one.reply_to = answers;
                        }
                    }
                    body = Some(Arc::new(one));
                } else {
                    view.is_closed = true;
                    view.notice = Some(Notice::Damaged);
                }
                self.learn(known, &layers, &mark).await;
            }
        }
        if layers.encryption().is_some() && layers.inside().is_err() {
            // Nothing in it says more than "closed", and it loads nothing.
            rules.is_offline = true;
        }
        Opened {
            view,
            body,
            rules,
            files,
            layers: Some(layers),
            keys: known.listed.clone(),
            is_shown_as_another: known.is_shown_as_another,
        }
    }

    /// The encrypted parts of a message, each a document of its own.
    async fn parts(
        &self,
        work: &Work<'_, V>,
        known: &Known,
        asked: &Asked,
        source: &Source,
        opened: &mut Opened,
        keep: &mut ToKeep,
    ) {
        let Some(read) = readable(source, false).await else {
            return;
        };
        for number in read.encrypted.into_iter().take(FRAMES) {
            let Ok(path) = number.parse::<PartPath>() else {
                continue;
            };
            let reader = work.reader(known, asked, &number);
            let Some(layers) = reader.part(source, &path).await else {
                continue;
            };
            let is_signed = !layers.signatures().is_empty() || layers.unchecked().is_some();
            let (state, files) = match layers.inside() {
                Err(why) => {
                    let notice = self.closed(work, known, asked, why, &number).await;
                    (FrameState::Closed(notice), Vec::new())
                }
                Ok(inside) => {
                    keep.key = keep.key.take().or_else(|| work.key_that_opened());
                    keep.chosen
                        .extend(chosen(&layers).map(|key| (number.clone(), key)));
                    let Some(read) = readable(inside, true).await else {
                        continue;
                    };
                    opened.files.extend(files_of(inside, &read.files, &number));
                    let body = kept(&asked.outer, read, &number);
                    (FrameState::Text(frame_text(&body)), body.attachments)
                }
            };
            // Its closed form isn't a file beside the frame.
            if let Some(body) = &mut opened.body {
                let id = inside_id(WHOLE, &number);
                let body = Arc::make_mut(body);
                body.attachments
                    .retain(|file| Some(&file.server_id) != id.as_ref());
            }
            opened.view.frames.push(ProtectedFrame {
                part: number,
                is_signed,
                state,
                files: files
                    .iter()
                    .map(|file| attached_file(asked.message, file, None, true))
                    .collect(),
            });
        }
    }

    /// A message of which only the text has something encrypted written into it. It opens when the user asks, each by itself.
    async fn look_at_text(&self, asked: &Asked) -> Option<(Opened, ToKeep)> {
        if !has_written(&asked.outer) {
            return None;
        }
        let written: Vec<String> = inline_messages(&asked.outer.content)
            .into_iter()
            .take(FRAMES)
            .map(str::to_owned)
            .collect();
        if written.is_empty() {
            return None;
        }
        let known = self.known(None).await;
        let work = self.work(&known, asked).await;
        let mut around = KeptBody::clone(&asked.outer);
        let mut keep = ToKeep {
            protection: MessageProtection::Partly,
            subject: None,
            key: None,
            chosen: Vec::new(),
        };
        let mut frames = Vec::new();
        for (at, text) in written.iter().enumerate() {
            around.content = around.content.replacen(text.as_str(), "", 1);
            let part = format!("{WRITTEN}{at}");
            let state = if asked.wanted.contains(&part) {
                match work.reader(&known, asked, &part).inline(text).await {
                    Ok(inline) => {
                        keep.key = keep.key.take().or_else(|| work.key_that_opened());
                        let key = inline
                            .chosen
                            .map(|key| (part.clone(), key.bytes().to_vec()));
                        keep.chosen.extend(key);
                        FrameState::Text(plain_text_body(&inline.text))
                    }
                    Err(why) => {
                        FrameState::Closed(self.closed(&work, &known, asked, &why, &part).await)
                    }
                }
            } else {
                FrameState::Asks
            };
            frames.push(ProtectedFrame {
                part,
                is_signed: false,
                state,
                files: Vec::new(),
            });
        }
        let opened = Opened {
            view: ProtectionView {
                encryption: Some(EncryptionMark::Partly),
                frames,
                ..ProtectionView::default()
            },
            body: Some(Arc::new(around)),
            rules: AS_ANY,
            files: HashMap::new(),
            layers: None,
            keys: known.listed.clone(),
            is_shown_as_another: known.is_shown_as_another,
        };
        Some((opened, keep))
    }

    /// What stands in the place of a text that stayed closed.
    async fn closed(
        &self,
        work: &Work<'_, V>,
        known: &Known,
        asked: &Asked,
        why: &Closed,
        part: &str,
    ) -> Notice {
        if self.keys.is_none() && matches!(why, Closed::NotForUs | Closed::KeyUnavailable(_)) {
            // Which keys there are isn't known.
            return Notice::CannotOpen(CannotOpen::NotHere);
        }
        let trying = asked.trying.as_ref().filter(|trying| trying.part == part);
        let mut choices = trying.map_or_else(Vec::new, |trying| trying.choices.clone());
        let mut tried = trying.map_or_else(Vec::new, |trying| trying.tried.clone());
        if let (Some(trying), Closed::Damaged) = (trying, why)
            && !tried.contains(&trying.key)
        {
            tried.push(trying.key);
        }
        let key = match why {
            Closed::Locked(own) | Closed::WrongPassphrase(own) | Closed::KeyUnavailable(own) => {
                known.listed_as(own)
            }
            Closed::WhichKey(may) => {
                choices = self.choices(known, may, &asked.account).await;
                None
            }
            _ => None,
        };
        let no_key = work.door.0.as_ref().and_then(Opener::why);
        say::closed(
            why,
            Around {
                key: key.map(|key| key.id),
                is_kept: key.is_some_and(|key| key.entry.is_some()),
                why: no_key.as_ref(),
                choices,
                tried,
            },
        )
    }

    /// The keys a message may be for, with what one tells them apart by.
    async fn choices(&self, known: &Known, may: &[Fingerprint], account: &str) -> Vec<KeyChoice> {
        let wanted = known.choices(may, account);
        let listed = match &self.keys {
            Some(keys) => keys.list().await.unwrap_or_else(|error| {
                tracing::warn!(?error, "what is known of one's own keys could not be read");
                Vec::new()
            }),
            None => Vec::new(),
        };
        let choice = |own: &OwnKey| {
            let its = listed.iter().find(|one| one.own.id == own.id);
            let facts = its.and_then(|one| one.facts.as_ref());
            let account = key_address(account);
            let mut addresses = own.addresses.iter().map(|(address, _)| address);
            let same = own.addresses.iter().map(|(address, _)| address);
            let same = same.into_iter().find(|one| Some(*one) == account.as_ref());
            KeyChoice {
                key: own.id,
                address: same
                    .or_else(|| addresses.next())
                    .map(|one| one.as_str().to_owned()),
                is_used: own.addresses.iter().any(|(_, is_used)| *is_used),
                made: facts.map(|facts| facts.made),
                until: facts.and_then(|facts| facts.until),
                fingerprint: facts.map_or_else(String::new, |facts| facts.fingerprint.clone()),
            }
        };
        wanted.into_iter().map(choice).collect()
    }

    /// What is said of a message that is protected as a whole, but for why it is closed.
    fn view_of(&self, layers: &Layers, known: &Known, mark: &Mark) -> ProtectionView {
        let encryption = layers.encryption().map(|_| EncryptionMark::Whole);
        let signer = mark
            .verdict
            .as_ref()
            .and_then(|verdict| known.signer_of(layers, verdict));
        let (mut signature, mut notice) = (None, None);
        let is_by_sender = known
            .from
            .as_ref()
            .zip(signer.as_ref())
            .is_some_and(|(from, signer)| bears(&signer.addresses, from));
        if let Some(verdict) = &mark.verdict {
            let withdrawn = signer.as_ref().and_then(|signer| known.withdrawn(signer));
            let verdict = match withdrawn {
                // The key says nothing of it, and my-mail heard it elsewhere.
                Some(one) if counts_still(verdict) => &Verdict::Withdrawn(one),
                _ => verdict,
            };
            let (one, over) = say::signature(verdict, is_by_sender);
            let over = over.map(|over| match over {
                Notice::KeyChanged { .. } => Notice::KeyChanged {
                    until: known.compared_until,
                },
                over => over,
            });
            (signature, notice) = (Some(one), over);
        } else if layers.place() == Place::Whole
            && layers.inside().is_ok()
            && let Some(why) = layers.unchecked()
        {
            signature = Some(say::unchecked(why));
        }
        let looked_up = match &signature {
            Some(SignatureMark::SignedBy { looked_up, .. }) => Some(*looked_up),
            _ => None,
        };
        let is_compared = signer
            .as_ref()
            .is_some_and(|signer| known.word_of(&signer.key) == Found::Same);
        let looked_up_at = certificates_of(layers)
            .find_map(|certificate| self.news().at.get(certificate).copied())
            .filter(|_| looked_up == Some(LookedUp::NotWithdrawn));
        let others = mark
            .others
            .iter()
            .map(|verdict| say::signature(verdict, false).0);
        let kind = match layers.encryption().map(|encryption| encryption.scheme) {
            Some(Scheme::Smime) => Some(KeyKind::Smime),
            Some(Scheme::OpenPgp) => Some(KeyKind::OpenPgp),
            None => layers
                .signatures()
                .iter()
                .find_map(|signature| match signature {
                    Signed::Smime { .. } => Some(KeyKind::Smime),
                    Signed::Pgp(_) => Some(KeyKind::OpenPgp),
                    _ => None,
                }),
        };
        ProtectionView {
            encryption,
            signature,
            notice,
            is_closed: false,
            other_sender: layers
                .inside()
                .ok()
                .and_then(|_| layers.headers().other_sender())
                // Whoever wrote the message wrote it: one line, and nothing that turns text around.
                .map(|named| DisplayName::new(&named).as_str().to_owned()),
            details: ProtectionDetails {
                kind,
                signer,
                others: others.collect(),
                is_compared,
                can_look_up: looked_up == Some(LookedUp::NotYet),
                is_look_up_failed: false,
                looked_up_at,
            },
            frames: Vec::new(),
        }
    }

    /// Keeps the key of a signature that fits and bears the sender's address: what the next message is judged by, and what one can write
    /// to them with. A failure loses nothing: it comes again with the next mail.
    async fn learn(&self, known: &Known, layers: &Layers, mark: &Mark) {
        let (Some(keys), Some(from)) = (&self.keys, &known.from) else {
            return;
        };
        // Nobody could check a word of somebody else: whoever sends it along could have written it.
        let is_withdrawn = matches!(
            mark.verdict,
            Some(Verdict::Withdrawn(back)) if back.why != WhyWithdrawn::Unchecked
        );
        let is_theirs = matches!(
            mark.verdict,
            Some(
                Verdict::InOrder(_)
                    | Verdict::NotChecked(_)
                    | Verdict::NotCompared { .. }
                    | Verdict::KeyChanged
            )
        );
        let signer = mark
            .verdict
            .as_ref()
            .and_then(|verdict| known.signer_of(layers, verdict));
        let Some(signer) = signer else {
            return;
        };
        // That a key was taken back is its own word, whoever sent it. It is noted of a key that is here, and no other is kept for it.
        let is_here = self::is_here(&known.peers, &signer.key);
        let counts = is_theirs || (is_withdrawn && is_here);
        if !counts {
            return;
        }
        if known.listed.iter().any(|own| own.key == signer.key) {
            return;
        }
        let (public, above) = match signer.key.kind() {
            KeyKind::OpenPgp => {
                let its = known.brought.each().into_iter().find(|one| {
                    let named = one.names().into_iter().flatten().next();
                    named.is_some_and(|name| Some(name) == fingerprint(signer.key.name()))
                });
                (its.map(|one| one.all().concat()), Vec::new())
            }
            KeyKind::Smime => {
                let is_it = |certificate: &&Vec<u8>| {
                    certificate_ref(certificate).as_ref() == Some(&signer.key)
                };
                let its = certificates_of(layers).find(is_it).cloned();
                let all = layers.certificates().iter();
                let above = all.filter(|one| Some(*one) != its.as_ref()).cloned();
                (its.clone(), above.collect())
            }
        };
        let kept = keys.keep_from_mail(from, &signer.key, public, above).await;
        if let Err(error) = kept {
            tracing::info!(?error, "the key of a signature could not be kept");
        }
    }
}

fn is_here(peers: &[PeerKey], key: &KeyRef) -> bool {
    peers.iter().any(|peer| peer.key == *key)
}

impl<V: Vault> Opens for Opening<V> {
    fn open(&self, asked: Asked) -> Coming<'_, Option<(Opened, ToKeep)>> {
        Box::pin(self.look(asked))
    }

    fn say_again<'a>(&'a self, opened: &'a Opened) -> Coming<'a, Again> {
        Box::pin(async move {
            let same = || Again::Said(Box::new(opened.view.clone()));
            if opened.may_open()
                && let Some(keys) = &self.keys
                && let Ok(own) = keys.store.own_keys().await
                && own != opened.keys
            {
                return Again::Reopen;
            }
            let Some(layers) = &opened.layers else {
                return same();
            };
            if opened.view.is_closed {
                return same();
            }
            let mut known = self.known(Some(layers.outside())).await;
            known.is_shown_as_another = opened.is_shown_as_another;
            known.meet(layers);
            let mark = known.mark(layers);
            Again::Said(Box::new(ProtectionView {
                frames: opened.view.frames.clone(),
                is_closed: opened.view.is_closed,
                encryption: opened.view.encryption,
                ..self.view_of(layers, &known, &mark)
            }))
        })
    }

    fn look_up<'a>(&'a self, opened: &'a Opened) -> Coming<'a, bool> {
        Box::pin(async move {
            let Some(layers) = &opened.layers else {
                return false;
            };
            let places: Vec<_> = layers
                .signatures()
                .iter()
                .filter_map(|signature| match signature {
                    Signed::Smime { certified, .. } => Some(certified.places().to_vec()),
                    _ => None,
                })
                .flatten()
                .collect();
            let make = async || {
                let made = tokio::task::spawn_blocking(Lookup::new).await;
                made.ok().and_then(Result::ok)
            };
            let Some(lookup) = self.lookup.get_or_init(make).await else {
                return false;
            };
            if places.is_empty() {
                return false;
            }
            let news = lookup.ask(&places).await;
            if news.missing > 0 && news.kept.is_empty() {
                return false;
            }
            let mut known = self.news();
            let mut kept = Kept::clone(&known.kept);
            kept.add(news.kept);
            known.kept = Arc::new(kept);
            let at = Timestamp::now();
            known
                .at
                .extend(certificates_of(layers).map(|one| (one.clone(), at)));
            true
        })
    }

    fn has_key(&self, name: Vec<u8>) -> Coming<'_, bool> {
        Box::pin(async move {
            let Some(keys) = &self.keys else {
                return false;
            };
            match keys.store.own_keys().await {
                Ok(own) => own.iter().any(|one| one.key.name().as_bytes() == name),
                Err(error) => {
                    tracing::warn!(%error, "whether a key is still here could not be read");
                    false
                }
            }
        })
    }
}

/// The helper, the way to the keys and what else one message is read with.
struct Work<'a, V> {
    helper: &'a Helper,
    bench: Option<crate::keys::Bench<'a, Helper>>,
    roots: &'a Roots,
    news: Arc<Kept>,
    now: i64,
    door: Door<'a, V>,
    /// The key to be tried for a part; the first one counts.
    tries: Vec<(String, Fingerprint)>,
}

impl<V: Vault> Work<'_, V> {
    fn reader<'r>(
        &'r self,
        known: &'r Known,
        asked: &Asked,
        part: &str,
    ) -> Reader<'r, Door<'r, V>> {
        let helper = self.bench.as_deref().unwrap_or(self.helper);
        Reader {
            judge: helper.judge(self.roots, &self.news, self.now),
            own: &known.own,
            unlock: &self.door,
            signers: &known.signers,
            certificates: &known.certificates,
            arrived: asked.arrived.unix_millis().div_euclid(1000),
            chosen: self
                .tries
                .iter()
                .find(|(of, _)| of == part)
                .map(|(_, key)| *key),
        }
    }

    /// The name of the key that was given out last.
    fn key_that_opened(&self) -> Option<Vec<u8>> {
        let key = self.door.0.as_ref()?.given()?;
        Some(key.name().as_bytes().to_vec())
    }
}

impl Known {
    async fn fill<V: Vault>(
        &mut self,
        keys: &Keys<V, Helper>,
        from: Option<&Address>,
    ) -> Result<(), StoreError> {
        self.own = keys.smith.own_keys().await?;
        self.listed = keys.store.own_keys().await?;
        let (Some(from), Some(address)) = (from, self.from.clone()) else {
            return Ok(());
        };
        // Mail from oneself: one's own keys need no comparing.
        for own in &self.listed {
            let is_mine = own.addresses.iter().any(|(mine, _)| *mine == address);
            if !is_mine || own.is_damaged {
                continue;
            }
            let form = keys.store.own_key(own.id).await?.form;
            match own.key.kind() {
                KeyKind::OpenPgp => {
                    if let Ok(public) = PublicKeys::read(&form.public) {
                        self.signers =
                            PublicKeys::together([&self.signers, &public.only_for(from)]);
                    }
                    self.pgp
                        .extend(fingerprint(own.key.name()).map(|key| Record {
                            key,
                            found: Found::Same,
                        }));
                }
                KeyKind::Smime => self.smime.extend(key_in(&form.public).map(|key| Record {
                    key,
                    found: Found::Same,
                })),
            }
        }
        self.peers = keys.store.peer_keys_of(address.clone()).await?;
        for peer in &self.peers {
            match peer.key.kind() {
                KeyKind::OpenPgp => {
                    if let Ok(public) = PublicKeys::read(&peer.public) {
                        self.signers =
                            PublicKeys::together([&self.signers, &public.only_for(from)]);
                    }
                }
                KeyKind::Smime => {
                    self.certificates.push(peer.public.clone());
                    self.certificates.extend(peer.above.iter().cloned());
                }
            }
        }
        for record in keys.store.peer_records(Some(address)).await? {
            let found = match record.found {
                KeyWord::Nothing => Found::Nothing,
                KeyWord::Same => {
                    self.compared_until = self.compared_until.max(Some(record.last_seen));
                    Found::Same
                }
                KeyWord::Other => Found::Other,
            };
            match record.kind {
                KeyKind::OpenPgp => self
                    .pgp
                    .extend(fingerprint(&record.name).map(|key| Record { key, found })),
                KeyKind::Smime => {
                    let its = self.peers.iter().find(|peer| {
                        peer.key.kind() == KeyKind::Smime && *peer.key.name() == record.name
                    });
                    match its.and_then(|peer| key_in(&peer.public)) {
                        Some(key) => self.smime.push(Record { key, found }),
                        None => self.smime_gone.push((record.name, found)),
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a message that is shown as being from `shown` says something else itself. Two that read the same `From` can find another
    /// address in it, and what a signature is held against has to be what is on the screen.
    fn is_another_than(&self, shown: Option<&str>) -> bool {
        let shown = shown.and_then(key_address);
        shown.is_some() && shown != self.from
    }

    /// Puts what the user said of certificates that were removed since to those that come with this message.
    fn meet(&mut self, layers: &Layers) {
        for certificate in certificates_of(layers) {
            let Some(key) = key_in(certificate) else {
                continue;
            };
            let name = KeyName::of_smime(&key);
            if let Some((_, found)) = self.smime_gone.iter().find(|(gone, _)| *gone == name) {
                self.smime.push(Record { key, found: *found });
            }
        }
    }

    /// What is said of the message as a whole.
    fn mark(&self, layers: &Layers) -> Mark {
        let mut mark = layers.mark(self.records());
        let is_good = matches!(
            mark.verdict,
            Some(
                Verdict::InOrder(_)
                    | Verdict::NotChecked(_)
                    | Verdict::NotCompared { .. }
                    | Verdict::KeyChanged
                    | Verdict::ForOthers { .. }
            )
        );
        if is_good && self.is_shown_as_another {
            let its = self.from.iter().map(|from| from.as_str().to_owned());
            mark.verdict = Some(Verdict::OtherSender(its.collect()));
        } else if is_good && !self.is_whole {
            // The user may have said that it isn't theirs.
            mark.verdict = Some(Verdict::NotCompared { is_first: false });
        }
        mark
    }

    fn records(&self) -> Records<'_> {
        Records {
            pgp: &self.pgp,
            smime: &self.smime,
        }
    }

    fn word_of(&self, key: &KeyRef) -> Found {
        let found = match key.kind() {
            KeyKind::OpenPgp => fingerprint(key.name()).and_then(|name| {
                let its = self.pgp.iter().find(|record| record.key == name);
                its.map(|record| record.found)
            }),
            KeyKind::Smime => self
                .smime
                .iter()
                .find(|record| KeyName::of_smime(&record.key) == *key.name())
                .map(|record| record.found),
        };
        found.unwrap_or(Found::Nothing)
    }

    /// Whether my-mail heard elsewhere that the key was taken back.
    fn withdrawn(&self, signer: &Signer) -> Option<Withdrawn> {
        let peers = self.peers.iter().map(|peer| (&peer.key, &peer.withdrawal));
        let own = self.listed.iter().map(|own| (&own.key, &own.withdrawal));
        let mut its = peers.chain(own).filter(|(key, _)| **key == signer.key);
        let withdrawal = its.find_map(|(_, withdrawal)| withdrawal.as_ref())?;
        Some(Withdrawn {
            why: match withdrawal.why {
                Reason::Unsafe => WhyWithdrawn::Unsafe,
                Reason::Retired => WhyWithdrawn::Retired,
            },
            when: withdrawal
                .since
                .map(|since| since.unix_millis().div_euclid(1000)),
        })
    }

    fn listed_as(&self, own: &Own) -> Option<&OwnKey> {
        let wanted = match own {
            Own::Pgp(name) => KeyRef::openpgp(KeyName::new(name.bytes())?),
            Own::Smime(certificate) => certificate_ref(certificate)?,
        };
        self.listed.iter().find(|key| key.key == wanted)
    }

    /// The keys a message may be for, that of the account that got it first, then the newest.
    fn choices(&self, may: &[Fingerprint], account: &str) -> Vec<&OwnKey> {
        let account = key_address(account);
        let mut keys: Vec<&OwnKey> = may
            .iter()
            .filter_map(|name| self.listed_as(&Own::Pgp(*name)))
            .collect();
        keys.sort_by_key(|key| {
            let is_its = key
                .addresses
                .iter()
                .any(|(address, _)| Some(address) == account.as_ref());
            let is_used = key
                .addresses
                .iter()
                .any(|(address, is_used)| *is_used && Some(address) == account.as_ref());
            (
                !is_used,
                !is_its,
                std::cmp::Reverse(key.added_at.unix_millis()),
            )
        });
        keys
    }

    /// The key or certificate a verdict is about.
    fn signer_of(&self, layers: &Layers, verdict: &Verdict) -> Option<Signer> {
        let is_it = |signature: &&Signed| {
            layers.verdict_of(signature, self.records()).as_ref() == Some(verdict)
        };
        match layers.signatures().iter().find(is_it)? {
            Signed::Smime {
                signature,
                certified,
            } => Some(certificate_ref(signature.certificate.as_deref()?)?).map(|key| Signer {
                fingerprint: groups_of(&key),
                key,
                name: certified.name(),
                addresses: certified
                    .addresses()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                issuer: certified.issuer(),
                until: certified.until(),
            }),
            Signed::Pgp(signature) => {
                let name = signature.key?;
                Some(Signer {
                    key: KeyRef::openpgp(KeyName::new(name.bytes())?),
                    fingerprint: name.to_string(),
                    name: String::new(),
                    addresses: signature.addresses.clone(),
                    issuer: String::new(),
                    until: signature.ended,
                })
            }
            _ => None,
        }
    }
}

fn now() -> i64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(now.unwrap_or_default().as_secs()).unwrap_or(i64::MAX)
}

/// Whether what my-mail heard elsewhere can still make this verdict worse.
fn counts_still(verdict: &Verdict) -> bool {
    matches!(
        verdict,
        Verdict::InOrder(_)
            | Verdict::NotChecked(_)
            | Verdict::NotCompared { .. }
            | Verdict::KeyChanged
    )
}

fn bears(addresses: &[String], one: &KeyAddress) -> bool {
    addresses
        .iter()
        .any(|address| key_address(address).as_ref() == Some(one))
}

/// The key in a certificate.
fn key_in(certificate: &[u8]) -> Option<Vec<u8>> {
    Some(Identity::of_certificate(certificate).ok()?.key)
}

fn certificate_ref(certificate: &[u8]) -> Option<KeyRef> {
    Some(KeyRef::smime(&key_in(certificate)?, certificate))
}

/// The certificates that signed it.
fn certificates_of(layers: &Layers) -> impl Iterator<Item = &Vec<u8>> {
    layers
        .signatures()
        .iter()
        .filter_map(|signature| match signature {
            Signed::Smime { signature, .. } => signature.certificate.as_ref(),
            _ => None,
        })
}

fn chosen(layers: &Layers) -> impl Iterator<Item = Vec<u8>> {
    layers.chosen().map(|key| key.bytes().to_vec()).into_iter()
}

/// The keys of OpenPGP a message brings along: in its `Autocrypt` header, and as files that can be read without opening it. Nothing
/// says yet whose they are.
fn brought_along(message: MessageView<'_>) -> PublicKeys {
    let header = message.header("autocrypt").and_then(|header| {
        let (_, data) = header.rsplit_once("keydata=")?;
        let data: String = data
            .chars()
            .take_while(|character| *character != ';')
            .filter(|character| !character.is_whitespace())
            .take(HEADER_KEY)
            .collect();
        STANDARD.decode(data).ok()
    });
    let files = message
        .parts()
        .filter(|part| part.media_type().as_str() == "application/pgp-keys")
        .filter(|part| part.decoded_len() <= HEADER_KEY as u64)
        .take(KEY_FILES)
        .map(|part| part.decode());
    let read: Vec<PublicKeys> = header
        .into_iter()
        .chain(files)
        .filter_map(|file| PublicKeys::read(&file).ok())
        .collect();
    PublicKeys::together(&read)
}

/// What is shown of a source, on a thread that may block. `is_whole`: with its text and not only its parts.
async fn readable(source: &Source, is_whole: bool) -> Option<Readable> {
    let source = source.clone();
    let read = tokio::task::spawn_blocking(move || {
        as_shown(
            Readable::of(source.mime().message()),
            is_whole && source.rules().is_plain,
        )
    });
    match read.await {
        Ok(read) => Some(read),
        Err(error) => {
            tracing::error!(%error, "reading what was in a protected message failed");
            None
        }
    }
}

/// Only the plain text, where nothing else may be shown.
fn as_shown(read: Readable, is_plain: bool) -> Readable {
    if !is_plain || read.kind == BodyKind::Text {
        return read;
    }
    Readable {
        kind: BodyKind::Text,
        content: plain_text(&read.content, &Limits::default()),
        ..read
    }
}

/// The text of a frame, always as plain text.
fn frame_text(body: &KeptBody) -> TextBody {
    match body.kind {
        BodyKind::Text => plain_text_body(&body.content),
        BodyKind::Html => plain_text_body(&plain_text(&body.content, &Limits::default())),
    }
}

/// The rules of a text in which nothing is protected but what stands in frames.
const AS_ANY: Rules = Rules {
    is_offline: false,
    is_plain: false,
    has_full_links: false,
    is_silent: false,
    is_never_quoted: false,
    is_quoted_encrypted: false,
};

/// What is said of a message that is too large to be opened or checked. `None`: it wasn't said which of the two it would need.
pub(crate) fn too_large(protection: Option<MessageProtection>) -> Opened {
    let is_signed = matches!(protection, Some(MessageProtection::Signed));
    let view = if is_signed {
        ProtectionView {
            signature: Some(SignatureMark::NotChecked(NotKnown::TooLarge)),
            ..ProtectionView::default()
        }
    } else {
        ProtectionView {
            encryption: Some(EncryptionMark::Whole),
            notice: Some(Notice::CannotOpen(CannotOpen::TooLarge)),
            is_closed: true,
            ..ProtectionView::default()
        }
    };
    Opened {
        view,
        body: None,
        rules: AS_ANY,
        files: HashMap::new(),
        layers: None,
        keys: Vec::new(),
        is_shown_as_another: false,
    }
}

/// Whether something encrypted is written into the text of a message.
pub(crate) fn has_written(body: &KeptBody) -> bool {
    body.kind == BodyKind::Text && !inline_messages(&body.content).is_empty()
}

/// Whether a file is one that came out of a protected message: it is in memory only, and neither the server nor the store knows it.
pub(crate) fn is_inside(file: &ServerId) -> bool {
    file.as_str().starts_with(INSIDE)
}

/// The id of a file inside, which no attachment of a server has.
fn inside_id(part: &str, number: &str) -> Option<ServerId> {
    format!("{INSIDE}{part}:{number}").parse().ok()
}

fn files_of(source: &Source, files: &[AttachmentRecord], part: &str) -> HashMap<ServerId, Inside> {
    let place = |file: &AttachmentRecord| {
        let id = inside_id(part, file.server_id.as_str())?;
        let inside = Inside {
            source: source.clone(),
            path: file.server_id.as_str().parse().ok()?,
            record: AttachmentRecord {
                server_id: id.clone(),
                ..file.clone()
            },
        };
        Some((id, inside))
    };
    files.iter().filter_map(place).collect()
}

/// As the text and files of any message are given on, with what the server knows of it besides.
fn kept(outer: &KeptBody, read: Readable, part: &str) -> KeptBody {
    let file = |file: AttachmentRecord| {
        Some(AttachmentRecord {
            server_id: inside_id(part, file.server_id.as_str())?,
            ..file
        })
    };
    KeptBody {
        kind: read.kind,
        content: read.content,
        reply_to: outer.reply_to.clone(),
        bcc: outer.bcc.clone(),
        web_link: outer.web_link.clone(),
        attachments: read.files.into_iter().filter_map(file).collect(),
        meeting: outer.meeting.clone(),
    }
}
