//! S/MIME: from the questions of my-mail to `my-mail-openssl-cms`, and back.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_cms_envelope::{Cipher, ContentHeader, Digest, KeyHeader};
use my_mail_confine::Secret;
use my_mail_openssl_cms::{
    self as cms, Certificate, Content, End, Error, KeyFile, Link, PrivateKey, Question, Recipient,
    State, Taken, Ticket, Use,
};
use my_mail_seal::facts::{
    Chain, ChainFacts, KeyKind, Place, SmimeSignature, SmimeState, Validity, WhyWithdrawn,
    Withdrawal, Withdrawn,
};
use my_mail_seal::protocol::{
    Answer, Certificates, LeftOut, Locked, SMIME_TICKET, SmimeOwn, SmimeReader, Unfit, Why,
};

use crate::{Done, library};

const _: () = assert!(SMIME_TICKET == Ticket::LENGTH);

pub(crate) fn unlock(own: &Locked, header: &KeyHeader) -> Result<Secret, Why> {
    let ticket = key(own)?.unlock(header).map_err(|error| why(&error))?;
    Ok(ticket.as_bytes()[..].into())
}

pub(crate) fn open(ticket: &Secret, header: &ContentHeader, content: &[u8]) -> Option<Vec<u8>> {
    let ticket = <&[u8; Ticket::LENGTH]>::try_from(&ticket[..]).ok()?;
    let text = cms::open(header, &ticket.into(), content).ok()?;
    Some(text.to_vec())
}

pub(crate) fn sign(
    own: &Locked,
    certificate: &[u8],
    above: &[Vec<u8>],
    digest: Digest,
    content: &[u8],
) -> Result<Vec<u8>, Why> {
    let certificate = Certificate::read(certificate).map_err(|_| Why::Signer(Unfit::Damaged))?;
    let above = above.iter().map(|one| Certificate::read(one));
    let above = above.collect::<Result<Vec<_>, _>>();
    let above = above.map_err(|_| Why::Signer(Unfit::Damaged))?;
    key(own)?
        .sign(content, &certificate, &above, digest)
        .map_err(|error| why(&error))
}

pub(crate) fn seal(
    readers: &[SmimeReader],
    cipher: Cipher,
    now: i64,
    content: &[u8],
) -> Result<Vec<u8>, Why> {
    let read = |(at, one): (usize, &SmimeReader)| {
        let certificate = Certificate::read(&one.certificate);
        let oaep = one.oaep;
        certificate
            .map(|certificate| Recipient { certificate, oaep })
            .map_err(|_| reader(at, Unfit::Damaged))
    };
    let readers = readers.iter().enumerate().map(read);
    let readers = readers.collect::<Result<Vec<_>, _>>()?;
    let now = time(now).ok_or(Why::Unusable)?;
    cms::encrypt(content, &readers, cipher, now).map_err(|error| why(&error))
}

/// Without content beside it, the message is looked at as a whole, and what was signed is given back.
pub(crate) fn check(message: &[u8], beside: Option<&[u8]>, known: &[Vec<u8>]) -> Result<Done, Why> {
    // One of those that were known before may have been damaged on the disk: the others still serve.
    let known: Vec<_> = known
        .iter()
        .filter_map(|one| Certificate::read(one).ok())
        .collect();
    let content = beside.map_or(Content::Inside, Content::Beside);
    let checked = cms::check(message, content, &known).map_err(|error| why(&error))?;
    let signatures = checked
        .signers
        .into_iter()
        .map(|one| SmimeSignature {
            state: match one.state {
                State::Fits => SmimeState::Fits,
                State::OtherContent => SmimeState::OtherContent,
                State::Wrong => SmimeState::Wrong,
                State::Unsupported => SmimeState::Unsupported,
                State::NoCertificate => SmimeState::NoCertificate,
            },
            certificate: one.certificate.and_then(|one| one.to_der().ok()),
            key: one.key.map(|(kind, bits)| (self::kind(kind), bits)),
            digest: one.digest,
            is_bare: one.is_bare,
            claimed_time: one.claimed_time,
            capabilities: one.capabilities,
        })
        .collect();
    let certificates = checked
        .certificates
        .iter()
        .filter_map(|one| one.to_der().ok());
    let answer = Answer::Smime {
        signatures,
        certificates: certificates.collect(),
    };
    Ok((vec![answer], checked.content.unwrap_or_default()))
}

fn kind(kind: cms::KeyKind) -> KeyKind {
    match kind {
        cms::KeyKind::Rsa => KeyKind::Rsa,
        cms::KeyKind::Curve => KeyKind::Curve,
        cms::KeyKind::Edwards => KeyKind::Edwards,
        cms::KeyKind::Other => KeyKind::Other,
    }
}

/// Judges a certificate by those above it.
pub(crate) fn judge(all: &Certificates) -> Result<ChainFacts, Why> {
    let read = |list: &[Vec<u8>]| -> Vec<_> {
        // What cannot be read is nobody's certificate, and hides none of the others.
        let read = list.iter().filter_map(|one| Certificate::read(one).ok());
        read.collect()
    };
    let judged = cms::judge(&Question {
        certificate: &Certificate::read(&all.certificate).map_err(|_| Why::Damaged)?,
        others: &read(&all.others),
        roots: &read(&all.roots),
        lists: &all.lists,
        answers: &all.answers,
        at: time(all.at).ok_or(Why::Unusable)?,
        now: time(all.now).ok_or(Why::Unusable)?,
        purpose: if all.signs { Use::Signs } else { Use::Encrypts },
    });
    let judged = judged.map_err(|error| why(&error))?;
    let (chain, validity) = match judged.end {
        End::Trusted => (Chain::Trusted, Validity::Valid),
        End::OutOfTime => (Chain::Trusted, Validity::Ended),
        End::Untrusted => (Chain::Untrusted, Validity::Unknown),
    };
    Ok(ChainFacts {
        chain,
        validity,
        withdrawal: withdrawal(&judged.links),
        places: judged
            .links
            .into_iter()
            .map(|one| Place {
                certificate: one.name,
                withdrawn: one.back.map(|back| withdrawn(back.when, back.why)),
                lists: one.lists,
                ask: one.ask,
                by_lists: one.by_lists,
                by_answers: one.by_answers,
            })
            .collect(),
    })
}

fn withdrawn(when: Option<i64>, why: cms::Why) -> Withdrawn {
    Withdrawn {
        when,
        why: match why {
            cms::Why::KeyLost => WhyWithdrawn::Unsafe,
            cms::Why::Other => WhyWithdrawn::Other,
            cms::Why::Retired => WhyWithdrawn::Retired,
        },
    }
}

/// All of a chain in one word: the worst of what is known, and nothing good while something is not.
fn withdrawal(links: &[Link]) -> Withdrawal {
    let back = links.iter().filter_map(|link| match link.taken {
        Taken::Back { when, why } => Some((why, when)),
        _ => None,
    });
    if let Some((why, when)) = back.min_by_key(|(why, _)| *why) {
        return Withdrawal::Yes(withdrawn(when, why));
    }
    let unknown = links.iter().filter(|link| link.taken == Taken::Unknown);
    let (count, places) = unknown.fold((0, 0), |(count, places), link| {
        let has_place = !link.lists.is_empty() || link.ask.is_some();
        (count + 1, places + usize::from(has_place))
    });
    match (count, places) {
        (0, _) => Withdrawal::No,
        (_, 0) => Withdrawal::Nowhere,
        _ => Withdrawal::NotChecked,
    }
}

fn key(own: &Locked) -> Result<PrivateKey, Why> {
    PrivateKey::read(&own.key, &own.passphrase).map_err(|_| Why::Key)
}

/// Takes the keys out of a file and gives each our own passphrase.
pub(crate) fn take(file: &Locked, passphrase: &Secret) -> Result<Answer, Why> {
    let opened = KeyFile::open(&file.key, &file.passphrase).map_err(|error| match error {
        Error::Damaged => Why::BadFile,
        Error::Certificate => Why::NoKey,
        error => why(&error),
    })?;
    let mut keys = Vec::new();
    for one in &opened.keys {
        let above = one.above.iter().map(Certificate::to_der);
        keys.push(SmimeOwn {
            key: one
                .key
                .write(passphrase)
                .map_err(|error| why(&error))?
                .into(),
            certificate: one.certificate.to_der().map_err(|error| why(&error))?,
            above: above
                .collect::<Result<_, _>>()
                .map_err(|error| why(&error))?,
        });
    }
    let left_out = opened.left_out.into_iter().map(|one| match one {
        cms::LeftOut::NoCertificate => LeftOut::NoCertificate,
        cms::LeftOut::Kind(kind) => LeftOut::Kind(kind),
        cms::LeftOut::Damaged => LeftOut::Damaged,
    });
    Ok(Answer::OwnSmime {
        keys,
        left_out: left_out.collect(),
    })
}

/// Writes a file with the key and its certificates.
pub(crate) fn write(
    own: &Locked,
    certificate: &[u8],
    above: &[Vec<u8>],
    passphrase: &Secret,
) -> Result<Vec<u8>, Why> {
    let read = |der: &Vec<u8>| Certificate::read(der).map_err(|error| why(&error));
    let above = above.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let certificate = Certificate::read(certificate).map_err(|error| why(&error))?;
    let written = key(own)?.write_file(&certificate, &above, passphrase);
    written.map_err(|error| why(&error))
}

/// Gives the key another passphrase.
pub(crate) fn change(
    own: &Locked,
    certificate: Vec<u8>,
    passphrase: &Secret,
) -> Result<Answer, Why> {
    let read = Certificate::read(&certificate).map_err(|error| why(&error))?;
    let key = key(own)?;
    if !key.fits(&read) {
        return Err(Why::Unusable);
    }
    let one = SmimeOwn {
        key: key.write(passphrase).map_err(|error| why(&error))?.into(),
        certificate,
        above: Vec::new(),
    };
    Ok(Answer::OwnSmime {
        keys: vec![one],
        left_out: Vec::new(),
    })
}

/// That the key opens, and is the one of this certificate.
pub(crate) fn fits(own: &Locked, certificate: &[u8]) -> Result<(), Why> {
    let certificate = Certificate::read(certificate).map_err(|error| why(&error))?;
    let fits = key(own)?.fits(&certificate);
    fits.then_some(()).ok_or(Why::Unusable)
}

/// A time in seconds since 1970, or `None` for one that cannot be.
pub(crate) fn time(seconds: i64) -> Option<SystemTime> {
    let since = Duration::from_secs(seconds.try_into().ok()?);
    UNIX_EPOCH.checked_add(since)
}

pub(crate) fn reader(at: usize, why: Unfit) -> Why {
    let at = u32::try_from(at).unwrap_or(u32::MAX);
    Why::Reader { at, why }
}

fn unfit(why: cms::Unfit) -> Unfit {
    match why {
        cms::Unfit::Weak => Unfit::Weak,
        cms::Unfit::NotForMail => Unfit::NotForMail,
        cms::Unfit::NotForThis => Unfit::NotForThis,
        cms::Unfit::Expired => Unfit::Ended,
        cms::Unfit::NotYet => Unfit::NotYet,
        _ => Unfit::OtherKind,
    }
}

#[track_caller]
fn why(error: &Error) -> Why {
    match *error {
        Error::Key => Why::Key,
        Error::Certificate => Why::Signer(Unfit::Damaged),
        Error::Recipient { at, why } => reader(at, unfit(why)),
        Error::Signer(why) => Why::Signer(unfit(why)),
        Error::Unusable => Why::Unusable,
        Error::Damaged => Why::Damaged,
        Error::NotMail => Why::NotMail,
        Error::TooLarge => Why::TooLarge,
        _ => library(),
    }
}
