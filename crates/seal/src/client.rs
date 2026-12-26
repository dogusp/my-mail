//! Asking the helper.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_cms_envelope::{Cipher, ContentHeader, Digest, Envelope, KeyHeader, Owner};
use my_mail_confine::{Error as HelperError, Event, Helper, Limits, Program, Secret, Source};

use crate::MESSAGE;
use crate::facts::{
    ChainFacts, Checked, PgpKey, PgpSignature, PgpState, Place, SmimeSignature, are_certificates,
    hold_to,
};
use crate::own::Looked;
use crate::pgp::{self, Fingerprint, PublicKeys, SecretKey, Signatures, Subkey};
use crate::protocol::{
    Answer, Certificates, ContentWork, KeyWork, Locked, PGP_TICKET, SMIME_TICKET, SmimeReader,
    Unfit, Where, Why, Work,
};

/// The program's name, as every package has it.
const PROGRAM: &str = "my-mail-seal";
/// The largest request: many keys of people.
const REQUEST: u32 = 64 * 1024 * 1024;
/// The largest signature that is made.
const MADE: usize = 1024 * 1024;

/// Counted while my-mail is built, so that the texts are not in the program.
const fn lines(text: &str) -> u32 {
    let (bytes, mut at, mut lines) = (text.as_bytes(), 0, 0);
    while at < bytes.len() {
        if bytes[at] == b'\n' {
            lines += 1;
        }
        at += 1;
    }
    lines
}

macro_rules! sources {
    ($($file:literal),* $(,)?) => {
        /// The helper's own files, so that the log can say where it panicked.
        const SOURCES: &[Source] = &[$(Source::new(
            concat!("crates/seal-helper/src/", $file),
            include_str!(concat!("../../seal-helper/src/", $file)),
        )),*];
        /// How many lines each has, for where a library failed.
        const LINES: &[(&str, u32)] = &[$((
            concat!("crates/seal-helper/src/", $file),
            lines(include_str!(concat!("../../seal-helper/src/", $file))),
        )),*];
    };
}

sources!(
    "main.rs",
    "lib.rs",
    "pgp/mod.rs",
    "pgp/check.rs",
    "pgp/keys.rs",
    "pgp/open.rs",
    "pgp/own.rs",
    "pgp/seal.rs",
    "smime.rs",
);

/// Why something was not done.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The helper did not start, could not be locked in, or belongs to another version. Then nothing encrypted is
    /// opened on this computer at all, and the settings say why: there is no way around it.
    #[error("encryption does not work here: {0}")]
    Unavailable(#[source] HelperError),
    /// The message was not opened, and nobody knows why.
    #[error(transparent)]
    Failed(#[from] Failure),
    /// It cannot be done, for this reason.
    #[error(transparent)]
    Cannot(#[from] Why),
    /// It is larger than what is opened, signed or encrypted.
    #[error("this is too large")]
    TooLarge,
    /// The helper ended before it was done, or gave an answer that makes no sense. Never when a message is opened: that
    /// is a [`Failure`] like any other.
    #[error("the helper did not finish: {0}")]
    Broken(#[source] HelperError),
    /// It gave an answer that does not belong to the question.
    #[error("the helper gave an answer to something else")]
    Nonsense,
}

/// The encrypted message was not opened. There is one reason for everything: it is damaged, or altered, or its key was for
/// somebody else, or it broke the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the encrypted message could not be opened")]
pub struct Failure;

/// A message of OpenPGP that was opened.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenedPgp {
    /// What was in it: mail, header and all. A stranger's bytes like any other.
    pub content: Vec<u8>,
    /// How it was encrypted. An [old](pgp::Cipher::is_old) cipher is said, and such a message shown as plain text.
    pub cipher: pgp::Cipher,
    /// Everybody who signed it inside.
    pub signatures: Vec<PgpSignature>,
}

/// Who may have signed something with OpenPGP, and for whom.
#[derive(Debug, Clone)]
pub struct Signers {
    /// Their keys. Our own belongs to them: what one sent is signed too.
    pub keys: PublicKeys,
    /// **Every** key of our own, each as a whole, old ones too. A signature can say who it was made for, and one that
    /// names none of these is [`ForOthers`](crate::facts::PgpState::ForOthers).
    pub readers: Vec<Fingerprint>,
}

/// Our own copy of what we encrypt with OpenPGP. **Every message is for us too**, and with this it is opened again before
/// it leaves: a helper that was taken over could otherwise give us anything as "encrypted".
#[derive(Debug)]
pub struct OwnPgp {
    /// Our key.
    pub own: Locked,
    /// The parts of it that messages are encrypted for ([`PgpKey::subkeys`]).
    pub parts: Vec<Subkey>,
}

/// The same for S/MIME.
#[derive(Debug)]
pub struct OwnSmime {
    /// Our key.
    pub own: Locked,
    /// Its certificate (DER), which is among the readers.
    pub certificate: Vec<u8>,
}

/// What came of the signatures of an S/MIME message.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SmimeChecked {
    /// Each signature.
    pub signatures: Vec<SmimeSignature>,
    /// Every certificate in the message, for the chain above the signer's.
    pub certificates: Vec<Vec<u8>>,
    /// What was signed, if it was inside. The text to show is this and nothing else.
    pub content: Option<Vec<u8>>,
}

impl std::fmt::Debug for OpenedPgp {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenedPgp")
            .field("cipher", &self.cipher)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SmimeChecked {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SmimeChecked")
            .field("signatures", &self.signatures.len())
            .finish_non_exhaustive()
    }
}

/// The program that computes. It is started anew for every step and lives no longer than that.
#[derive(Debug, Clone)]
pub struct Seals {
    program: Option<PathBuf>,
}

impl Seals {
    /// The one that was installed with my-mail, in the same folder.
    #[must_use]
    pub fn installed() -> Self {
        Self { program: None }
    }

    /// The one at this place, for tests.
    #[must_use]
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: Some(program.into()),
        }
    }

    /// Opens a message of S/MIME with its one entry for us ([`Envelope::for_owner`]). It is used up: nothing is tried
    /// twice.
    ///
    /// Without a seal ([`Cipher::is_authenticated`]) an altered message cannot be told from a good one.
    ///
    /// # Errors
    /// [`Error::Failed`], [`Why::Key`] for a wrong passphrase, or [`Error::Unavailable`].
    pub async fn open_smime(
        &self,
        message: &Envelope<'_>,
        header: KeyHeader,
        own: Locked,
    ) -> Result<Vec<u8>, Error> {
        let content = message.content().joined();
        let content_header = message.content_header().clone();
        self.open_smime_content(content_header, &content, header, own)
            .await
    }

    /// The same for a message that was taken apart before ([`Envelope::content_header`], [`Envelope::content`]), which
    /// for a large one is work for a thread that may block.
    ///
    /// # Errors
    /// As for [`open_smime`](Self::open_smime).
    pub async fn open_smime_content(
        &self,
        header: ContentHeader,
        content: &[u8],
        entry: KeyHeader,
        own: Locked,
    ) -> Result<Vec<u8>, Error> {
        let work = KeyWork::UnlockSmime { own, header: entry };
        let ticket = self.unlock(work, SMIME_TICKET).await?;
        let work = ContentWork::OpenSmime { ticket, header };
        let done = self.open(work, content).await?;
        match done.answers[..] {
            [Answer::Opened] => Ok(done.content),
            _ => Err(Failure.into()),
        }
    }

    /// Opens a message of OpenPGP with its one entry for us ([`pgp::Message::pick`]) and the `part` of
    /// our key it is for. It is used up: nothing is tried
    /// twice.
    ///
    /// # Errors
    /// As for [`open_smime`](Self::open_smime).
    pub async fn open_pgp(
        &self,
        message: &pgp::Message,
        header: pgp::KeyHeader,
        own: Locked,
        part: Fingerprint,
        signers: &Signers,
        now: SystemTime,
    ) -> Result<OpenedPgp, Error> {
        let anew = message.for_content(&header).map_err(|_| Failure)?;
        let work = KeyWork::UnlockPgp { own, part, header };
        let ticket = self.unlock(work, PGP_TICKET).await?;
        let work = ContentWork::OpenPgp {
            ticket,
            keys: signers.keys.all().to_vec(),
            readers: signers.readers.clone(),
            now: seconds(now),
        };
        let mut done = self.open(work, &anew).await?;
        match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::OpenedPgp { cipher, signatures }), 0) => {
                let mut signatures = signatures.checked().ok_or(Failure)?;
                hold_to(&done.content, &mut signatures);
                Ok(OpenedPgp {
                    content: done.content,
                    cipher,
                    signatures,
                })
            }
            _ => Err(Failure.into()),
        }
    }

    /// Checks a signature of S/MIME that stands beside what it signs: exactly these bytes, or the message as a whole if
    /// there is nothing beside it.
    ///
    /// # Errors
    /// Any [`Error`] but [`Error::Failed`].
    pub async fn check_smime(
        &self,
        signature: &[u8],
        content: Option<&[u8]>,
        known: Vec<Vec<u8>>,
    ) -> Result<SmimeChecked, Error> {
        let (work, sent) = match content {
            Some(content) => {
                let signature = signature.to_vec();
                (ContentWork::CheckSmime { signature, known }, content)
            }
            None => (ContentWork::CheckSmimeWhole { known }, signature),
        };
        let mut done = self.ask(Work::Content(work), sent).await?;
        match (done.answers.pop(), done.answers.len()) {
            (
                Some(Answer::Smime {
                    signatures,
                    certificates,
                }),
                0,
            ) if are_certificates(&certificates) => Ok(SmimeChecked {
                signatures: signatures.checked().ok_or(Error::Nonsense)?,
                certificates,
                content: content.is_none().then_some(done.content),
            }),
            (answer, _) => Err(cannot(answer.as_ref())),
        }
    }

    /// Checks signatures of OpenPGP that stand beside what they sign: exactly these bytes, also for a signature of text
    /// ([`OtherLines`](PgpState::OtherLines)).
    ///
    /// # Errors
    /// As for [`check_smime`](Self::check_smime).
    pub async fn check_pgp(
        &self,
        signatures: &Signatures,
        content: &[u8],
        signers: &Signers,
        now: SystemTime,
    ) -> Result<Vec<PgpSignature>, Error> {
        let work = ContentWork::CheckPgp {
            signatures: signatures.packets().to_vec(),
            keys: signers.keys.all().to_vec(),
            readers: signers.readers.clone(),
            now: seconds(now),
        };
        let mut done = self.ask(Work::Content(work), content).await?;
        match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::Pgp(signatures)), 0) => {
                let mut signatures = signatures.checked().ok_or(Error::Nonsense)?;
                hold_to(content, &mut signatures);
                Ok(signatures)
            }
            (answer, _) => Err(cannot(answer.as_ref())),
        }
    }

    /// Signs what **we** wrote, byte for byte, with S/MIME, and gives the signature (DER).
    ///
    /// # Errors
    /// As for [`check_smime`](Self::check_smime); [`Why::Key`] and [`Why::Signer`] say what is wrong with the key.
    pub async fn sign_smime(
        &self,
        content: &[u8],
        own: Locked,
        certificate: Vec<u8>,
        above: Vec<Vec<u8>>,
        digest: Digest,
    ) -> Result<Vec<u8>, Error> {
        let work = KeyWork::SignSmime {
            own,
            certificate,
            above,
            digest,
        };
        let made = self.make(Work::Keys(work), content).await?;
        if made.len() > MADE {
            return Err(Error::Nonsense);
        }
        Ok(made)
    }

    /// Signs what **we** wrote, byte for byte, with OpenPGP, and gives the signature as text. The hash is SHA-512.
    ///
    /// # Errors
    /// As for [`sign_smime`](Self::sign_smime); [`Why::NoKey`] if the part that signs is kept elsewhere.
    pub async fn sign_pgp(
        &self,
        content: &[u8],
        own: Locked,
        now: SystemTime,
    ) -> Result<Vec<u8>, Error> {
        let now = seconds(now);
        let work = KeyWork::SignPgp { own, now };
        let made = self.make(Work::Keys(work), content).await?;
        if made.len() > MADE || !made.is_ascii() {
            return Err(Error::Nonsense);
        }
        Ok(made)
    }

    /// Encrypts with S/MIME (CMS). Signing comes before, as a step of its own.
    ///
    /// What the helper made is not believed: it is written anew from what was read of it, for these readers alone, and
    /// opened again with our own key. A made message that does not pass is [`Error::Nonsense`].
    ///
    /// # Errors
    /// As for [`check_smime`](Self::check_smime); [`Why::Reader`] says for whom it cannot be done.
    pub async fn seal_smime(
        &self,
        content: &[u8],
        readers: Vec<SmimeReader>,
        cipher: Cipher,
        back: OwnSmime,
        now: SystemTime,
    ) -> Result<Vec<u8>, Error> {
        let mut owners = Vec::new();
        for (at, one) in readers.iter().enumerate() {
            let owner = Owner::of_certificate(&one.certificate);
            owners.push(owner.map_err(|_| unreadable(at))?);
        }
        if !readers
            .iter()
            .any(|one| one.certificate == back.certificate)
        {
            return Err(Why::Unusable.into());
        }
        let own = Owner::of_certificate(&back.certificate).map_err(|_| Why::Unusable)?;
        let work = ContentWork::SealSmime {
            readers,
            cipher,
            now: seconds(now),
        };
        let made = self.make(Work::Content(work), content).await?;
        let length = content.len();
        let made = apart(move || Envelope::read(&made)?.for_readers(&owners, cipher, length));
        let made = made.await?;
        let read = Envelope::read(&made).map_err(|why| not_as_asked(&why))?;
        let header = read.for_owner(&own).ok().flatten();
        let header = header.ok_or(Error::Nonsense)?;
        let opened = self.open_smime(&read, header, back.own).await;
        if opened.map_err(read_back)? != content {
            return Err(not_as_asked(&"it opens as something else"));
        }
        Ok(made)
    }

    /// Encrypts with OpenPGP for everybody in `readers`, us among them, and signs it inside if there is a key for that.
    /// The message comes as text.
    ///
    /// What the helper made is not believed, as in [`seal_smime`](Self::seal_smime).
    ///
    /// # Errors
    /// As for [`seal_smime`](Self::seal_smime) and [`sign_pgp`](Self::sign_pgp).
    pub async fn seal_pgp(
        &self,
        content: &[u8],
        own: Option<Locked>,
        readers: &PublicKeys,
        back: OwnPgp,
        now: SystemTime,
    ) -> Result<Vec<u8>, Error> {
        let parts = readers.parts().map_err(unreadable)?;
        if !parts.iter().flatten().any(|one| back.parts.contains(one)) {
            return Err(Why::Unusable.into());
        }
        let is_signed = own.is_some();
        // Two processes: other people's keys are not read where ours is.
        let signature = match own {
            Some(own) => {
                let made = self.sign_pgp(content, own, now).await?;
                let read = Signatures::read(&made).map_err(|_| Error::Nonsense)?;
                Some(read.packets().to_vec())
            }
            None => None,
        };
        let work = ContentWork::SealPgp {
            signature,
            readers: readers.all().to_vec(),
            now: seconds(now),
        };
        let made = self.make(Work::Content(work), content).await?;
        let made = apart(move || {
            let made = pgp::Message::read(&made)?.for_readers(&parts)?;
            Ok::<_, pgp::Refused>((pgp::Message::read(&made)?, made))
        });
        let (read, made) = made.await?;
        let Ok(pgp::Pick::Ours { key, header }) = read.pick(&back.parts) else {
            return Err(Error::Nonsense);
        };
        let part = back.parts[key].name;
        let signers = Signers {
            keys: readers.clone(),
            readers: Vec::new(),
        };
        let opened = self.open_pgp(&read, header, back.own, part, &signers, now);
        let opened = opened.await.map_err(read_back)?;
        // Ours may be from a key that is not among the readers.
        let is_ours =
            |one: &PgpSignature| matches!(one.state, PgpState::Fits | PgpState::UnknownKey);
        if opened.content != content
            || opened.cipher != pgp::Cipher::Aes256
            || opened.signatures.len() != usize::from(is_signed)
            || !opened.signatures.iter().all(is_ours)
        {
            return Err(not_as_asked(&"it opens as something else"));
        }
        Ok(made)
    }

    /// Judges a certificate by those above it. Nobody is asked anything.
    ///
    /// # Errors
    /// [`Why::Damaged`] if the certificate cannot be read; [`Error::TooLarge`] if there is more than 60 MB of it; and as
    /// for [`check_smime`](Self::check_smime).
    pub async fn judge(&self, certificates: Certificates) -> Result<ChainFacts, Error> {
        let given = (certificates.lists.len(), certificates.answers.len());
        let work = Work::Content(ContentWork::Judge(certificates));
        let mut done = self.ask(work, &[]).await?;
        // A word for each that was given, or nobody could say which is meant.
        let is_for_each = |place: &Place| (place.by_lists.len(), place.by_answers.len()) == given;
        match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::Judged(facts)), 0) => facts
                .checked()
                .filter(|facts| facts.places.iter().all(is_for_each))
                .ok_or(Error::Nonsense),
            (answer, _) => Err(cannot(answer.as_ref())),
        }
    }

    /// Looks at public keys: one answer for each, in their order, `None` for one that cannot be read.
    ///
    /// # Errors
    /// As for [`check_smime`](Self::check_smime).
    pub async fn look_at(
        &self,
        keys: &PublicKeys,
        now: SystemTime,
    ) -> Result<Vec<Option<PgpKey>>, Error> {
        let work = ContentWork::LookAt {
            keys: keys.all().to_vec(),
            now: seconds(now),
        };
        let done = self.ask(Work::Content(work), &[]).await?;
        let looked = self::keys(done.answers)?;
        // The name is what people compare. It is computed here, and only what the key says is taken on trust.
        let is_named = |(key, looked): (&Vec<u8>, &Option<PgpKey>)| {
            looked
                .as_ref()
                .is_none_or(|one| pgp::name_of(key) == Some(one.name))
        };
        if looked.len() != keys.all().len() || !keys.all().iter().zip(&looked).all(is_named) {
            return Err(Error::Nonsense);
        }
        Ok(looked)
    }

    /// The one key in `key` without the signatures that say nothing of it. Anybody can hang as many of them on a key as he likes,
    /// and with too many of them nothing new of its owner would fit.
    ///
    /// # Errors
    /// [`Why::Damaged`] if it is not one key that can be read; and as for [`check_smime`](Self::check_smime).
    pub async fn clean(&self, key: &PublicKeys) -> Result<PublicKeys, Error> {
        let [one] = key.all() else {
            return Err(Why::Damaged.into());
        };
        let work = Work::Content(ContentWork::Clean { key: one.clone() });
        let mut done = self.ask(work, &[]).await?;
        match (done.answers.pop(), done.answers.len()) {
            // Only what was there can be left: the helper writes no key.
            (Some(Answer::Counts(places)), 0) => key.only_signed(&places).ok_or(Error::Nonsense),
            (answer, _) => Err(cannot(answer.as_ref())),
        }
    }

    /// Looks at a key of our own, tries its passphrase, and says what can be done with it here.
    ///
    /// # Errors
    /// As for [`sign_pgp`](Self::sign_pgp).
    pub async fn look_at_own(&self, own: Locked, now: SystemTime) -> Result<Looked, Error> {
        let now = seconds(now);
        let mut done = self
            .ask(Work::Keys(KeyWork::LookAtOwn { own, now }), &[])
            .await?;
        let (key, missing) = match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::OwnKey { key, missing }), 0) => (key, missing),
            (answer, _) => return Err(cannot(answer.as_ref())),
        };
        let key = key.checked().ok_or(Error::Nonsense)?;
        // Read as strictly as anybody's, so that no private key can stand there as a public one.
        let public = PublicKeys::read(&done.content).map_err(|_| Error::Nonsense)?;
        let [parts] = &public.parts().map_err(|_| Error::Nonsense)?[..] else {
            return Err(Error::Nonsense);
        };
        let is_part = |one: &Subkey| parts.contains(one);
        let is_here = |one: &Subkey| is_part(one) && !missing.contains(one);
        let is_sound = parts.first().is_some_and(|first| first.name == key.name)
            && missing.len() < parts.len()
            && missing.iter().all(is_part)
            && key.subkeys.iter().all(is_here);
        let looked = Looked {
            key,
            public,
            missing,
        };
        is_sound.then_some(looked).ok_or(Error::Nonsense)
    }

    /// The key of a message, out of its one entry.
    async fn unlock(&self, work: KeyWork, length: usize) -> Result<Secret, Error> {
        let mut done = self.ask(Work::Keys(work), &[]).await.map_err(uniform)?;
        match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::Ticket { ticket, is_locked }), 0) if ticket.len() == length => {
                tracing::debug!(is_locked, "the message's key was unlocked, or not");
                Ok(ticket)
            }
            (Some(Answer::Cannot(Why::Key)), 0) => Err(Why::Key.into()),
            _ => Err(Failure.into()),
        }
    }

    async fn open(&self, work: ContentWork, content: &[u8]) -> Result<Done, Error> {
        self.ask(Work::Content(work), content)
            .await
            .map_err(uniform)
    }

    pub(crate) async fn make(&self, work: Work, content: &[u8]) -> Result<Vec<u8>, Error> {
        let mut done = self.ask(work, content).await?;
        match (done.answers.pop(), done.answers.len()) {
            (Some(Answer::Made), 0) if !done.content.is_empty() => Ok(done.content),
            (answer, _) => Err(cannot(answer.as_ref())),
        }
    }

    /// One piece of work for a new process, from its beginning to its end.
    pub(crate) async fn ask(&self, work: Work, content: &[u8]) -> Result<Done, Error> {
        if content.len() > MESSAGE + 4096 {
            return Err(Error::TooLarge);
        }
        let program = match &self.program {
            Some(path) => Program::at(path),
            None => Program::beside_this_one(PROGRAM)
                .map_err(|why| Error::Unavailable(HelperError::Start(why)))?,
        };
        let mut helper = Helper::start(program.with_sources(SOURCES), limits(content.len()))
            .await
            .map_err(Error::Unavailable)?;
        let mut done = Done::default();
        let mut stuck = None;
        let result = async {
            let mut job = helper.job::<Answer, _, _>(&work, content)?;
            // The request is in the pipe or on its way: what it held of keys need not live until the answer.
            drop(work);
            while let Some(event) = job.next().await? {
                match event {
                    Event::Answer(Answer::Stuck(place)) => stuck = stuck.or(Some(place)),
                    Event::Answer(answer) => done.answers.push(answer),
                    // Nothing of it leaves this function before the end.
                    Event::Content(piece) => done.content.extend_from_slice(&piece),
                }
            }
            Ok(())
        };
        let result = result.await;
        helper.end().await;
        // One line for one piece of work: a helper that was taken over can neither fill the log nor write much into it with the
        // numbers of lines.
        if let Some(place) = stuck {
            let at = is_there(place);
            tracing::warn!(?at, "a library failed in the helper for encryption");
        }
        match result {
            Ok(()) => Ok(done),
            Err(HelperError::RequestTooBig | HelperError::ContentTooBig) => Err(Error::TooLarge),
            Err(why) => {
                tracing::warn!(%why, "the helper for encryption did not finish");
                Err(Error::Broken(why))
            }
        }
    }
}

/// What a helper gave in the course of its life.
#[derive(Default)]
pub(crate) struct Done {
    pub(crate) answers: Vec<Answer>,
    content: Vec<u8>,
}

/// The place, if the helper's files have it: only that goes into the log.
fn is_there(place: Where) -> Option<(&'static str, u32)> {
    let name = place.file()?;
    let (_, lines) = LINES.iter().find(|(file, _)| *file == name)?;
    (1..=*lines)
        .contains(&place.line())
        .then_some((name, place.line()))
}

/// More of everything for a large message. The library holds it several times.
fn limits(content: usize) -> Limits {
    let bytes = content as u64;
    let more = Duration::from_secs(bytes.div_ceil(1024 * 1024));
    let limits = Limits::default();
    Limits {
        memory: limits.memory + 4 * bytes,
        job: limits.job + more,
        message: REQUEST,
        ..limits
    }
    .for_work(bytes)
}

/// Seconds since 1970, negative before.
pub(crate) fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |ago| -ago),
    }
}

/// While a message is opened, a helper that breaks is no other failure than any: whoever wrote the message could have
/// broken it on purpose.
fn uniform(error: Error) -> Error {
    match error {
        Error::Unavailable(_) | Error::TooLarge => error,
        _ => Failure.into(),
    }
}

fn unreadable(at: usize) -> Error {
    let at = u32::try_from(at).unwrap_or(u32::MAX);
    let why = Unfit::Damaged;
    Why::Reader { at, why }.into()
}

/// The helper made something else than it was asked for.
fn not_as_asked(why: &dyn std::fmt::Display) -> Error {
    tracing::error!(%why, "what was encrypted is not as it was asked for, and is thrown away");
    Error::Nonsense
}

/// Why our own message was not opened again. Our passphrase can be wrong; anything else is the message's fault.
fn read_back(error: Error) -> Error {
    match error {
        Error::Failed(why) => not_as_asked(&why),
        other => other,
    }
}

/// Goes through what was made, which can be large, on a thread that may block.
async fn apart<T: Send + 'static, E: std::fmt::Display + Send + 'static>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, Error> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done.map_err(|why| not_as_asked(&why)),
        Err(why) => Err(not_as_asked(&why)),
    }
}

pub(crate) fn cannot(answer: Option<&Answer>) -> Error {
    match answer {
        Some(Answer::Cannot(why)) => (*why).into(),
        _ => Error::Nonsense,
    }
}

fn keys(answers: Vec<Answer>) -> Result<Vec<Option<PgpKey>>, Error> {
    let read = |answer| match answer {
        Answer::Key(None) => Ok(None),
        Answer::Key(Some(key)) => key.checked().map(Some).ok_or(Error::Nonsense),
        other => Err(cannot(Some(&other))),
    };
    answers.into_iter().map(read).collect()
}

impl Locked {
    /// A key of OpenPGP and its passphrase.
    #[must_use]
    pub fn pgp(key: &SecretKey, passphrase: Secret) -> Self {
        Self {
            key: key.packets().into(),
            passphrase,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::FILES;

    #[test]
    fn only_a_place_that_is_there_goes_into_the_log() {
        let names: Vec<_> = LINES.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, FILES);
        for (file, (name, lines)) in (0..).zip(LINES) {
            let at = |line| is_there(Where::new(file, line));
            assert_eq!(at(1), Some((*name, 1)));
            assert_eq!(at(*lines), Some((*name, *lines)));
            assert_eq!(at(0), None);
            assert_eq!(at(lines + 1), None);
        }
        assert_eq!(is_there(Where::new(9, 1)), None);
        assert_eq!(is_there(Where::new(u8::MAX, u32::MAX)), None);
    }
}
