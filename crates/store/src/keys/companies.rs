//! The certificates the user trusts besides those my-mail comes with: whoever has one of these can vouch for others.
//!
//! **One that can't be read is not trusted.** That is the safe side: what it vouched for is only no longer vouched for, and the user
//! can bring the file in again. So there is no doubt about these, as there is about an "always encrypt".

use my_mail_model::Timestamp;
use rusqlite::{Row, params};
use sha2::{Digest as _, Sha256};

use super::file;
use super::records::{self, Sum, is_right};
use super::{KeyKind, KeyStore, MAX_KEY, Old, check_sum, sealed};
use crate::StoreError;
use crate::db::Db;

/// The SHA-256 of a certificate. Its owner tells the user this, to compare.
pub type CompanyId = [u8; 32];

/// A certificate the user trusts to vouch for others.
#[derive(Clone, PartialEq, Eq)]
pub struct TrustedCompany {
    /// Which it is.
    pub id: CompanyId,
    /// The certificate (DER).
    pub certificate: Vec<u8>,
    /// Since when.
    pub since: Timestamp,
}

impl std::fmt::Debug for TrustedCompany {
    /// Without what is in it: it names the user's company.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TrustedCompany")
            .field("since", &self.since)
            .finish_non_exhaustive()
    }
}

/// Whether a certificate is trusted, and the number of when that was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Trusted {
    pub(super) number: i64,
    /// The certificate, and since when, as long as it is trusted. Of one that no longer is only the hash is left.
    pub(super) company: Option<(Vec<u8>, i64)>,
}

pub(super) const TRUSTED: &str = "id, certificate, since, number, check_sum";

/// The name of a certificate here.
pub(super) fn id_of(certificate: &[u8]) -> CompanyId {
    Sha256::digest(certificate).into()
}

impl Trusted {
    fn sum(&self, id: &CompanyId) -> Sum {
        let (certificate, since) = match &self.company {
            Some((certificate, since)) => (&certificate[..], since.to_be_bytes().to_vec()),
            None => (&[][..], Vec::new()),
        };
        check_sum(&[
            b"company",
            id,
            certificate,
            &since,
            &self.number.to_be_bytes(),
        ])
    }

    /// From the columns of [`TRUSTED`], or `None` if it isn't what was written.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<(CompanyId, Self)>> {
        let id: CompanyId = row.get(0)?;
        let certificate: Option<Vec<u8>> = row.get(1)?;
        let since: Option<i64> = row.get(2)?;
        let one = Self {
            number: row.get(3)?,
            company: certificate.zip(since),
        };
        let is_whole = is_right(row, 4, &one.sum(&id))?
            && (one.company.as_ref()).is_none_or(|(certificate, _)| id_of(certificate) == id);
        Ok(is_whole.then_some((id, one)))
    }

    pub(super) fn write(&self, db: Db<'_>, id: &CompanyId) -> Result<(), StoreError> {
        let company = self.company.as_ref();
        db.run(
            &format!(
                "INSERT OR REPLACE INTO trusted_companies ({TRUSTED}) VALUES (?1, ?2, ?3, ?4, ?5)"
            ),
            params![
                id,
                company.map(|(certificate, _)| certificate),
                company.map(|(_, since)| since),
                self.number,
                self.sum(id)
            ],
        )?;
        Ok(())
    }

    /// The later of two. Of two sides that said something at once, the one that trusts nobody counts.
    pub(super) fn join(self, other: Self) -> Self {
        let rank = |one: &Self| {
            let since = one.company.as_ref().map(|(_, since)| *since);
            (one.number, since.is_none(), since)
        };
        if rank(&other) > rank(&self) {
            other
        } else {
            self
        }
    }
}

fn say(db: Db<'_>, id: &CompanyId, company: Option<(Vec<u8>, i64)>) -> Result<bool, StoreError> {
    let known = db.first(
        &format!("SELECT {TRUSTED} FROM trusted_companies WHERE id = ?1"),
        [id],
        |row| Ok(file::passed_over("trusted_companies", Trusted::read(row)).flatten()),
    )?;
    // Nothing is noted of one that was never here. One that can't be read is written anew.
    if known.is_none() && company.is_none() {
        return Ok(false);
    }
    let known = known.flatten().map(|(_, known)| known);
    if known.as_ref().is_some_and(|known| known.company == company) {
        return Ok(false);
    }
    let now = Trusted {
        number: records::next(known.map_or(0, |known| known.number)),
        company,
    };
    now.write(db, id)?;
    file::touch(db)?;
    Ok(true)
}

impl KeyStore {
    /// Whoever this certificate (DER) belongs to may vouch for others from now on. **Only after the user said so**, having seen its
    /// groups: whatever such a one vouches for is taken for true.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyUnfit`] for what is no certificate, and the write errors of
    /// [`Store::add_account`](crate::Store::add_account).
    pub async fn trust_company(
        &self,
        certificate: Vec<u8>,
        since: Timestamp,
    ) -> Result<CompanyId, StoreError> {
        if certificate.len() > MAX_KEY || !sealed::is_public(KeyKind::Smime, &certificate) {
            return Err(StoreError::KeyUnfit);
        }
        self.key_step(Old::MayWait, move |db| {
            let id = id_of(&certificate);
            say(db, &id, Some((certificate, since.unix_millis())))?;
            Ok(id)
        })
        .await
    }

    /// That is no longer so.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn distrust_company(&self, id: CompanyId) -> Result<(), StoreError> {
        self.key_step(Old::GoesNow, move |db| say(db, &id, None).map(drop))
            .await
    }

    /// Whom the user trusts to vouch for others, the first trusted first.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::own_keys`].
    pub async fn trusted_companies(&self) -> Result<Vec<TrustedCompany>, StoreError> {
        self.step(|db| {
            let read = db.all(
                &format!("SELECT {TRUSTED} FROM trusted_companies ORDER BY since, id"),
                [],
                |row| Ok(file::passed_over("trusted_companies", Trusted::read(row)).flatten()),
            )?;
            let trusted = read.into_iter().flatten().filter_map(|(id, one)| {
                let (certificate, since) = one.company?;
                Some(TrustedCompany {
                    id,
                    certificate,
                    since: Timestamp::from_unix_millis(since),
                })
            });
            Ok(trusted.collect())
        })
        .await
    }
}
