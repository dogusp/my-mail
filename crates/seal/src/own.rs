//! Our own keys: making and renewing them, taking them back, their passphrase, backups, and bringing them in.
//!
//! **What a key is kept as.** The private key lies in my-mail's own store, always under a passphrase, in the standard
//! form of its kind. The system's keyring has the passphrase and never a key: Windows lets an entry have 2,560 bytes,
//! which no RSA key fits into with certainty. If the person chose no passphrase it is [a random one](new_passphrase);
//! if they want to be asked for theirs, the keyring has nothing.
//!
//! **Everything here is done twice.** The process that made or changed a key is not believed: a second one opens what
//! came of it with the new passphrase, tries every part, and says what it is. Only then the old one may be thrown
//! away. A key that is stored and does not open takes all old mail with it.

use std::fmt;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_cms_envelope::{Identity, Owner, check_key_file};
use my_mail_confine::Secret;

use crate::client::{Error, Seals, cannot, seconds};
use crate::facts::{Address, PgpKey, WhyWithdrawn, are_certificates, clean_name};
use crate::passphrase;
use crate::pgp::{PublicKeys, Refused, SecretKey, Subkey};
use crate::protocol::{
    Answer, KeyWork, LeftOut, Locked, PgpChange, PgpOwn, SmimeOwn, Why, Withdraw, Work,
};

/// How long a new key lasts, and one that was renewed: two years, with the day more that a leap year has.
const LIFE: Duration = Duration::from_hours(731 * 24);
/// The shortest passphrase of a backup, beside what [is easy to guess](crate::passphrase::check), in characters: whoever finds the file can try as long as he likes.
pub const BACKUP_WORDS: usize = 12;
/// The most keys out of one file for S/MIME.
const KEYS: usize = 20;
/// The largest key file.
const FILE: usize = 5 * 1024 * 1024;

/// A passphrase nobody has to know, for the keyring: 256 random bits, as 43 letters, digits, `-` and `_`.
///
/// # Errors
/// [`Why::Library`] if the system has no random numbers.
pub fn new_passphrase() -> Result<Secret, Error> {
    let mut bits = Secret::zeros(32);
    getrandom::fill(&mut bits).map_err(|_| Why::Library)?;
    let mut words = Secret::zeros(43);
    let written = URL_SAFE_NO_PAD.encode_slice(&bits[..], &mut words);
    if written == Ok(43) {
        Ok(words)
    } else {
        Err(Why::Library.into())
    }
}

/// When a key ends that is made or renewed now, unless the person wants something else.
#[must_use]
pub fn usual_end(now: SystemTime) -> SystemTime {
    now + LIFE
}

/// A file somebody chose to bring his keys in.
#[derive(Debug)]
pub enum KeyFile {
    /// Keys of OpenPGP. Each is [taken](Seals::take_pgp) by itself.
    Pgp(Vec<SecretKey>),
    /// A file for S/MIME (`.p12`, `.pfx`), for [`Seals::take_smime`].
    Smime,
}

impl KeyFile {
    /// Finds out what a file is by what is in it, whatever its name says.
    ///
    /// # Errors
    /// [`Refused::SomethingElse`] for a file without a private key, such as somebody's public one; otherwise any
    /// [`Refused`].
    pub fn read(file: &[u8]) -> Result<Self, Refused> {
        if file.len() > FILE {
            return Err(Refused::TooLarge);
        }
        match file.first() {
            Some(0x30) => Ok(Self::Smime),
            _ if file.starts_with(b"-----BEGIN ") && !file.starts_with(b"-----BEGIN PGP ") => {
                // A key as programs for servers have them.
                Err(Refused::Unsupported)
            }
            _ => SecretKey::read(file).map(Self::Pgp),
        }
    }
}

/// A key of OpenPGP of our own, as it is to be stored.
#[derive(Debug)]
#[non_exhaustive]
pub struct OwnKey {
    /// The private key, under its passphrase.
    pub secret: SecretKey,
    /// The public one, to be given to others.
    pub public: PublicKeys,
    /// What is to be known of it.
    pub key: PgpKey,
    /// The parts of it that are [missing](Looked::missing) here.
    pub missing: Vec<Subkey>,
    /// Those of them that were in the file, and were left out because of their [kind](crate::pgp::kind_name). **The person is
    /// told:** a backup made here lacks them.
    pub left_out: Vec<Subkey>,
}

impl OwnKey {
    /// As [`Looked::is_whole`].
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.missing.is_empty()
    }

    /// As [`Looked::can_be_renewed`].
    #[must_use]
    pub fn can_be_renewed(&self) -> bool {
        has_first(&self.key, &self.missing)
    }
}

/// What a key of OpenPGP of our own is, and what of it is here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Looked {
    /// What is to be known of it, as far as it goes **here**. It [signs](PgpKey::signs) with a part that is here, and it
    /// is one to be [encrypted for](PgpKey::encrypts) only if every part is here that others would encrypt for. If not, it
    /// is not given to anybody and chosen for nothing: mail for it could not be read. Its [parts](PgpKey::subkeys) are those that
    /// open something here.
    pub key: PgpKey,
    /// The public half, to be given to others.
    pub public: PublicKeys,
    /// Every part whose secret is not here: it is kept elsewhere, on a smart card for example, or my-mail can do nothing with its
    /// [kind](crate::pgp::kind_name).
    pub missing: Vec<Subkey>,
}

impl Looked {
    /// Whether all of it is here. If not, the person is told which part is missing, and no backup from here is the whole key.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.missing.is_empty()
    }

    /// Whether it can be renewed and taken back here. Some people keep the part for that elsewhere.
    #[must_use]
    pub fn can_be_renewed(&self) -> bool {
        has_first(&self.key, &self.missing)
    }
}

fn has_first(key: &PgpKey, missing: &[Subkey]) -> bool {
    missing.iter().all(|one| one.name != key.name)
}

/// A stored key of OpenPGP of our own that is to be changed.
#[derive(Clone, Copy)]
pub struct Stored<'a> {
    /// The private key.
    pub secret: &'a SecretKey,
    /// The public one that was stored with it.
    pub public: &'a PublicKeys,
    /// The parts that were [missing](OwnKey::missing) then. If another one is missing afterwards, what was made is thrown
    /// away.
    pub missing: &'a [Subkey],
    /// The passphrase it is under.
    pub passphrase: &'a Secret,
}

impl fmt::Debug for Stored<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Stored(..)")
    }
}

/// Keys for S/MIME out of a file.
#[derive(Debug)]
#[non_exhaustive]
pub struct SmimeFile {
    /// Each key with one certificate of it, under the passphrase that was asked for. A key whose certificate was renewed is
    /// here once for each: old mail names the old one. Nobody has judged the certificates.
    pub keys: Vec<SmimeOwn>,
    /// Keys that were not taken. There may be nothing else.
    pub left_out: Vec<LeftOut>,
}

impl Stored<'_> {
    fn locked(&self) -> Locked {
        Locked::pgp(self.secret, again(self.passphrase))
    }
}

/// The same secret for another process.
fn again(secret: &Secret) -> Secret {
    secret[..].into()
}

/// That a new passphrase is not one that anybody tries first.
fn check_new(passphrase: &Secret, names: &[String]) -> Result<(), Error> {
    // One that is no text was not typed.
    let words = std::str::from_utf8(passphrase).unwrap_or_default();
    passphrase::check(words, names).map_err(|easy| Why::Easy(easy).into())
}

/// Whose a certificate is. Of one that cannot be read nothing is known, and that is for the helper to say.
fn names_of(certificate: &[u8]) -> Vec<String> {
    let owner = Identity::of_certificate(certificate);
    owner.map_or_else(
        |_| Vec::new(),
        |owner| [vec![owner.name], owner.addresses].concat(),
    )
}

/// That a passphrase is long enough for a file that may lie around anywhere, and not easy to guess.
fn check_backup_words(passphrase: &Secret, names: &[String]) -> Result<(), Error> {
    let words = std::str::from_utf8(passphrase).map_err(|_| Why::Unusable)?;
    if words.chars().count() < BACKUP_WORDS {
        return Err(Why::Unusable.into());
    }
    check_new(passphrase, names)
}

impl Seals {
    /// Makes a key of OpenPGP: Ed25519, with X25519 to be encrypted for, of version 4, for this person.
    ///
    /// # Errors
    /// [`Why::Unusable`] for an address that is none, an empty passphrase, or an end that is not to come; [`Why::Easy`]; otherwise as for
    /// [`sign_pgp`](Self::sign_pgp).
    pub async fn make_pgp(
        &self,
        name: &str,
        address: &str,
        passphrase: &Secret,
        until: SystemTime,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        let read = Address::read(address).ok_or(Why::Unusable)?;
        check_new(passphrase, &[name.to_owned(), address.to_owned()])?;
        let work = KeyWork::MakePgp {
            name: clean_name(name),
            address: address.to_owned(),
            passphrase: again(passphrase),
            now: seconds(now),
            until: seconds(until),
        };
        let made = self.own(work, passphrase, now).await?;
        let key = &made.key;
        let is_theirs = |one: &String| Address::read(one).as_ref() == Some(&read);
        let is_as_asked = key.signs
            && key.encrypts
            && key.made == seconds(now)
            && key.ended == Some(seconds(until))
            && key.names.len() == 1
            && !key.addresses.is_empty()
            && key.addresses.iter().all(is_theirs)
            && key.withdrawn.is_none()
            && made.is_whole();
        is_as_asked.then_some(made).ok_or(Error::Nonsense)
    }

    /// Takes a key out of a [file](KeyFile::read) of another program, and puts it under our passphrase. `words` is the
    /// passphrase of the file; whether there is one shows only here, so it is asked for after [`Why::Key`] came for an
    /// empty one.
    ///
    /// Every part is tried before it is taken: in a file that was altered the private half may not be that of the
    /// public one, and would give itself away with the first thing it signs.
    ///
    /// # Errors
    /// [`Why::Key`] for a wrong passphrase, [`Why::Easy`] for the new one, [`Why::BadFile`], [`Why::NoKey`] if every part is kept elsewhere,
    /// [`Why::TooLarge`] if trying the passphrase would take more memory or time than anybody has, and
    /// [`Why::Unusable`] if all of it is of [kinds](SecretKey::kinds) that my-mail can do nothing with.
    pub async fn take_pgp(
        &self,
        key: &SecretKey,
        words: &Secret,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        check_new(passphrase, &key.user_ids())?;
        let work = KeyWork::TakePgp {
            own: Locked::pgp(key, again(words)),
            passphrase: again(passphrase),
            now: seconds(now),
        };
        self.own(work, passphrase, now).await
    }

    /// Gives a key another end. Its public half has to be sent to others anew.
    ///
    /// # Errors
    /// [`Why::NoKey`] if the part for that is kept elsewhere; [`Why::Unusable`] for a key that was taken back, or an end that
    /// is not to come.
    pub async fn renew_pgp(
        &self,
        own: Stored<'_>,
        until: SystemTime,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        let made = self.change_pgp(own, PgpChange::Until(seconds(until)), now);
        let made = made.await?;
        let is_renewed = made.key.ended == Some(seconds(until));
        is_renewed.then_some(made).ok_or(Error::Nonsense)
    }

    /// Takes a key back, for good: nothing brings it into use again. It still opens old mail. Others learn of it
    /// only from its public half, which has to be sent to them.
    ///
    /// # Errors
    /// [`Why::NoKey`] if the part for that is kept elsewhere.
    pub async fn withdraw_pgp(
        &self,
        own: Stored<'_>,
        why: Withdraw,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        let made = self.change_pgp(own, PgpChange::Withdraw(why), now).await?;
        let asked = match why {
            Withdraw::Unsafe => WhyWithdrawn::Unsafe,
            Withdraw::Replaced | Withdraw::Unused => WhyWithdrawn::Retired,
        };
        let key = &made.key;
        // It may have been taken back for a worse reason before, which stays.
        let is_back = key
            .withdrawn
            .is_some_and(|one| one.why == asked || one.why == WhyWithdrawn::Unsafe);
        (is_back && !key.signs && !key.encrypts)
            .then_some(made)
            .ok_or(Error::Nonsense)
    }

    /// Puts a key under another passphrase.
    ///
    /// # Errors
    /// [`Why::Key`] if the one it was under is wrong; [`Why::Unusable`] for an empty new one, [`Why::Easy`].
    pub async fn lock_pgp(
        &self,
        own: Stored<'_>,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        check_new(passphrase, &own.public.user_ids())?;
        let change = PgpChange::Passphrase {
            passphrase: again(passphrase),
            is_for_others: false,
        };
        let work = KeyWork::ChangePgp {
            own: own.locked(),
            change,
            now: seconds(now),
        };
        same(own, self.own(work, passphrase, now).await?)
    }

    /// Writes a backup of a key: the private key as text under a passphrase of its own, for any program with OpenPGP. It
    /// was read back and compared. **Once it is on the disk, it is read from there and compared again**
    /// ([`check_backup_pgp`](Self::check_backup_pgp)), and only then "Backup saved" is said.
    ///
    /// # Errors
    /// [`Why::Unusable`] for a passphrase of fewer than [`BACKUP_WORDS`] characters, [`Why::Easy`]; [`Why::Key`] if the key's own is wrong.
    pub async fn back_up_pgp(
        &self,
        own: Stored<'_>,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Vec<u8>, Error> {
        check_backup_words(passphrase, &own.public.user_ids())?;
        let change = PgpChange::Passphrase {
            passphrase: again(passphrase),
            is_for_others: true,
        };
        let work = KeyWork::ChangePgp {
            own: own.locked(),
            change,
            now: seconds(now),
        };
        let made = one(self.ask(Work::Keys(work), &[]).await?.answers)?;
        let Answer::Own(made) = made else {
            return Err(cannot(Some(&made)));
        };
        // Under the passphrase of the backup, and so no secret any more.
        let file = single(&made.secret)?.to_text().to_vec();
        self.check_backup_pgp(&file, passphrase, own, now).await?;
        Ok(file)
    }

    /// That a backup opens with this passphrase, that every part of it works, and that it is this key with all of it that is
    /// here.
    ///
    /// # Errors
    /// [`Why::BadFile`] if it is another key, none, or less of it; [`Why::Key`] for a wrong passphrase.
    pub async fn check_backup_pgp(
        &self,
        file: &[u8],
        passphrase: &Secret,
        own: Stored<'_>,
        now: SystemTime,
    ) -> Result<(), Error> {
        let keys = SecretKey::read(file).map_err(|_| Why::BadFile)?;
        let [key] = &keys[..] else {
            return Err(Why::BadFile.into());
        };
        let read = Locked::pgp(key, again(passphrase));
        let read = self.look_at_own(read, now).await?;
        (read.public == *own.public && are_same(&read.missing, own.missing))
            .then_some(())
            .ok_or_else(|| Why::BadFile.into())
    }

    /// Takes the keys for S/MIME out of a file of another program (`.p12`, `.pfx`), and puts each under our passphrase.
    /// `words` is the passphrase of the file, asked for after [`Why::Key`] came for an empty one.
    ///
    /// # Errors
    /// [`Why::Key`], [`Why::BadFile`], [`Why::NoKey`] for certificates alone, [`Why::Unusable`] for a file protected in a way
    /// nobody uses, [`Why::TooLarge`], and [`Why::Easy`] for the new passphrase.
    pub async fn take_smime(
        &self,
        file: &[u8],
        words: &Secret,
        passphrase: &Secret,
    ) -> Result<SmimeFile, Error> {
        if file.len() > FILE {
            return Err(Why::TooLarge.into());
        }
        let file = Locked {
            key: file.into(),
            passphrase: again(words),
        };
        let passphrase_of_them = again(passphrase);
        let work = KeyWork::TakeSmime {
            file,
            passphrase: passphrase_of_them,
        };
        let taken = self.smime_keys(work, passphrase).await?;
        // Whose they are is known only now, so nothing is said of the passphrase before.
        for one in &taken.keys {
            check_new(passphrase, &names_of(&one.certificate))?;
        }
        Ok(taken)
    }

    /// Puts a key for S/MIME under another passphrase, and gives it as it is to be stored.
    ///
    /// # Errors
    /// [`Why::Key`] if the one it was under is wrong; [`Why::Unusable`] for an empty new one, or another key's certificate; [`Why::Easy`].
    pub async fn lock_smime(
        &self,
        own: Locked,
        certificate: &[u8],
        passphrase: &Secret,
    ) -> Result<Secret, Error> {
        check_new(passphrase, &names_of(certificate))?;
        let work = KeyWork::ChangeSmime {
            own,
            certificate: certificate.to_vec(),
            passphrase: again(passphrase),
        };
        let mut made = self.smime_keys(work, passphrase).await?;
        match (made.keys.pop(), made.keys.len()) {
            (Some(one), 0) if one.certificate == certificate => Ok(one.key),
            _ => Err(Error::Nonsense),
        }
    }

    /// Writes a backup of a key for S/MIME with its certificate and those above it: PKCS #12 with AES-256. As for
    /// [`back_up_pgp`](Self::back_up_pgp) it was read back, and is [read again](Self::check_backup_smime) from the disk.
    ///
    /// # Errors
    /// As for [`back_up_pgp`](Self::back_up_pgp).
    pub async fn back_up_smime(
        &self,
        own: Locked,
        certificate: &[u8],
        above: Vec<Vec<u8>>,
        passphrase: &Secret,
    ) -> Result<Vec<u8>, Error> {
        check_backup_words(passphrase, &names_of(certificate))?;
        let work = KeyWork::WriteSmime {
            own,
            certificate: certificate.to_vec(),
            above,
            passphrase: again(passphrase),
        };
        let file = self.make(Work::Keys(work), &[]).await?;
        self.check_backup_smime(&file, passphrase, certificate)
            .await?;
        Ok(file)
    }

    /// That a backup opens with this passphrase and has the key of this certificate.
    ///
    /// # Errors
    /// As for [`check_backup_pgp`](Self::check_backup_pgp).
    pub async fn check_backup_smime(
        &self,
        file: &[u8],
        passphrase: &Secret,
        certificate: &[u8],
    ) -> Result<(), Error> {
        // What comes out is thrown away, passphrase and all.
        let read = self
            .take_smime(file, passphrase, &new_passphrase()?)
            .await?;
        let mut keys = read.keys.iter();
        keys.any(|one| one.certificate == certificate)
            .then_some(())
            .ok_or_else(|| Why::BadFile.into())
    }

    /// Tries the passphrase of a key for S/MIME.
    ///
    /// # Errors
    /// [`Why::Key`] for a wrong one; [`Why::Unusable`] if the certificate is another key's.
    pub async fn try_smime(&self, own: Locked, certificate: &[u8]) -> Result<(), Error> {
        let certificate = certificate.to_vec();
        let work = KeyWork::TrySmime { own, certificate };
        match one(self.ask(Work::Keys(work), &[]).await?.answers)? {
            Answer::Fits => Ok(()),
            other => Err(cannot(Some(&other))),
        }
    }

    /// A change that leaves the passphrase and the parts of the key as they are.
    async fn change_pgp(
        &self,
        own: Stored<'_>,
        change: PgpChange,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        let work = KeyWork::ChangePgp {
            own: own.locked(),
            change,
            now: seconds(now),
        };
        same(own, self.own(work, own.passphrase, now).await?)
    }

    /// Has a key made, and has another process say what it is.
    async fn own(
        &self,
        work: KeyWork,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<OwnKey, Error> {
        let answer = one(self.ask(Work::Keys(work), &[]).await?.answers)?;
        let Answer::Own(made) = answer else {
            return Err(cannot(Some(&answer)));
        };
        let PgpOwn { secret, left_out } = *made;
        let secret = single(&secret)?;
        let own = Locked::pgp(&secret, again(passphrase));
        let Looked {
            key,
            public,
            missing,
        } = self.look_at_own(own, now).await.map_err(not_opened)?;
        // What was left out is not there, or the first process says of something else that it was.
        if !left_out.iter().all(|one| missing.contains(one)) {
            return Err(Error::Nonsense);
        }
        Ok(OwnKey {
            secret,
            public,
            key,
            missing,
            left_out,
        })
    }

    async fn smime_keys(&self, work: KeyWork, passphrase: &Secret) -> Result<SmimeFile, Error> {
        let answer = one(self.ask(Work::Keys(work), &[]).await?.answers)?;
        let Answer::OwnSmime { keys, left_out } = answer else {
            return Err(cannot(Some(&answer)));
        };
        let is_short = |one: &LeftOut| !matches!(one, LeftOut::Kind(kind) if kind.len() > 200);
        let is_good = |one: &SmimeOwn| {
            are_certificates(&one.above)
                && are_certificates(std::slice::from_ref(&one.certificate))
                && Owner::of_certificate(&one.certificate).is_ok()
                && check_key_file(&one.key).is_ok()
        };
        let is_nothing = keys.is_empty() && left_out.is_empty();
        if is_nothing
            || keys.len() > KEYS
            || left_out.len() > 1000
            || !keys.iter().all(is_good)
            || !left_out.iter().all(is_short)
        {
            return Err(Error::Nonsense);
        }
        for one in &keys {
            let own = Locked {
                key: again(&one.key),
                passphrase: again(passphrase),
            };
            self.try_smime(own, &one.certificate)
                .await
                .map_err(not_opened)?;
        }
        Ok(SmimeFile { keys, left_out })
    }
}

/// The one answer there is to be.
fn one(mut answers: Vec<Answer>) -> Result<Answer, Error> {
    match (answers.pop(), answers.len()) {
        (Some(answer), 0) => Ok(answer),
        _ => Err(Error::Nonsense),
    }
}

/// Reads a key the helper made, as strictly as one out of a file.
fn single(secret: &Secret) -> Result<SecretKey, Error> {
    let mut keys = SecretKey::read(secret).map_err(|_| Error::Nonsense)?;
    match (keys.pop(), keys.len()) {
        (Some(key), 0) => Ok(key),
        _ => Err(Error::Nonsense),
    }
}

/// Whether these are the same parts, in whatever order.
fn are_same(one: &[Subkey], other: &[Subkey]) -> bool {
    one.len() == other.len() && one.iter().all(|part| other.contains(part))
}

/// That the key is still the one it was, with all of its parts, and that no secret was lost on the way.
fn same(own: Stored<'_>, made: OwnKey) -> Result<OwnKey, Error> {
    let parts = own.public.parts();
    let is_same = parts.is_ok_and(|parts| made.public.parts() == Ok(parts))
        && are_same(&made.missing, own.missing);
    is_same.then_some(made).ok_or(Error::Nonsense)
}

/// What was just made does not open: that is no wrong passphrase of the person's.
fn not_opened(why: Error) -> Error {
    match why {
        Error::Cannot(_) => {
            tracing::error!(%why, "a key that was made does not open, and is thrown away");
            Error::Nonsense
        }
        other => other,
    }
}
