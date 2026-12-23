//! Who is trusted for mail.
//!
//! Mozilla's list for e-mail, which comes with my-mail and is the same on every system; whom the administrator of this
//! computer added to the system; and whom the person added to my-mail. Whom the administrator forbade is out, wherever
//! he stands.

use my_mail_cms_envelope::Identity;

use crate::{pem, system};

const MOZILLA: &str = include_str!("../roots/mozilla.pem");

/// One who is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Root {
    der: Vec<u8>,
    /// What it made after this moment does not count, in seconds since 1970.
    until: Option<i64>,
}

/// Everybody who is trusted for mail.
#[derive(Clone, PartialEq, Eq)]
pub struct Roots {
    all: Vec<Root>,
    forbidden: Vec<Vec<u8>>,
}

impl std::fmt::Debug for Roots {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Roots({})", self.all.len())
    }
}

impl Roots {
    /// Reads them. `own` are the certificates the person added ([`certificates`](crate::certificates)), and stay
    /// trusted whatever the system says: the person knows this account's company.
    ///
    /// Once at the start and after a change is enough. It reads the disk, on a thread of its own.
    pub async fn load(own: Vec<Vec<u8>>) -> Self {
        let system = tokio::task::spawn_blocking(system::read).await;
        let system = system.unwrap_or_else(|error| {
            tracing::warn!(%error, "the system's own certificates were not read");
            system::Found::default()
        });
        tracing::debug!(
            trusted = system.trusted.len(),
            forbidden = system.forbidden.len(),
            own = own.len(),
            "certificates that are trusted for mail besides Mozilla's"
        );
        Self::of(MOZILLA, system, own)
    }

    fn of(mozilla: &str, mut system: system::Found, own: Vec<Vec<u8>>) -> Self {
        system.forbidden.retain(|one| !own.contains(one));
        let mut all: Vec<Root> = pem::blocks(mozilla)
            .into_iter()
            .map(|block| Root {
                until: block.before.iter().find_map(|line| until(line)),
                der: block.der,
            })
            .collect();
        let whole = |der| Root { der, until: None };
        all.extend(system.trusted.into_iter().map(whole));
        all.retain(|root| !system.forbidden.contains(&root.der));
        all.extend(own.into_iter().map(whole));
        Self {
            all,
            forbidden: system.forbidden,
        }
    }

    #[cfg(test)]
    pub(crate) fn forbidding(forbidden: Vec<Vec<u8>>) -> Self {
        let trusted = Vec::new();
        Self::of(MOZILLA, system::Found { trusted, forbidden }, Vec::new())
    }

    /// Only these are trusted, and these forbidden, for tests.
    #[cfg(feature = "test-roots")]
    #[must_use]
    pub fn for_tests(trusted: Vec<Vec<u8>>, forbidden: Vec<Vec<u8>>) -> Self {
        Self::of("", system::Found { trusted, forbidden }, Vec::new())
    }

    /// Those who count for a certificate that begins at this moment (DER).
    pub(crate) fn for_certificate(&self, from: i64) -> Vec<Vec<u8>> {
        let counts = |root: &&Root| root.until.is_none_or(|until| from <= until);
        let all = self.all.iter().filter(counts);
        all.map(|root| root.der.clone()).collect()
    }

    /// Those of these certificates that nobody forbade.
    pub(crate) fn allowed(&self, certificates: impl Iterator<Item = Vec<u8>>) -> Vec<Vec<u8>> {
        certificates
            .filter(|one| !self.forbidden.contains(one))
            .collect()
    }
}

/// `# until: 20261223000000Z`. A line that says it in another way ends the whole trust: `make.py` writes no other.
fn until(line: &str) -> Option<i64> {
    let text = line.strip_prefix("# until:")?.trim();
    Some(Identity::moment(text).unwrap_or(i64::MIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(roots: &Roots, from: i64) -> usize {
        roots.for_certificate(from).len()
    }

    #[test]
    fn mozilla_s_list_is_whole() {
        let roots = Roots::of(MOZILLA, system::Found::default(), vec![]);
        let count = format!(" {} roots.", roots.all.len());
        assert!(
            MOZILLA
                .lines()
                .nth(1)
                .is_some_and(|line| line.ends_with(&count))
        );
        assert_eq!(MOZILLA.matches("BEGIN").count(), roots.all.len());
        for root in &roots.all {
            assert!(Identity::of_certificate(&root.der).is_ok_and(|one| !one.name.is_empty()));
        }
    }

    #[test]
    fn a_root_can_lose_its_trust_for_what_is_newer() {
        let dated = MOZILLA.replacen("\n-----BEGIN", "\n# until: 20261223000000Z\n-----BEGIN", 1);
        let roots = Roots::of(&dated, system::Found::default(), vec![]);
        let all = roots.all.len();
        assert_eq!(count(&roots, 1_797_984_000), all);
        assert_eq!(count(&roots, 1_797_984_001), all - 1);
        let broken = MOZILLA.replacen("\n-----BEGIN", "\n# until: soon\n-----BEGIN", 1);
        let roots = Roots::of(&broken, system::Found::default(), vec![]);
        assert_eq!(count(&roots, 0), all - 1);
    }

    #[test]
    fn whom_the_administrator_forbids_is_out() {
        let all = Roots::of(MOZILLA, system::Found::default(), vec![]).for_certificate(0);
        let system = |trusted: &[Vec<u8>], forbidden: &[Vec<u8>]| system::Found {
            trusted: trusted.to_vec(),
            forbidden: forbidden.to_vec(),
        };
        let company = vec![vec![1]];
        let more = Roots::of(MOZILLA, system(&company, &[]), vec![vec![2]]);
        assert_eq!(count(&more, 0), all.len() + 2);
        let less = Roots::of(
            MOZILLA,
            system(&company, &[all[0].clone(), vec![1]]),
            vec![],
        );
        assert_eq!(less.for_certificate(0), all[1..]);
        let others = less.allowed([all[0].clone(), vec![3]].into_iter());
        assert_eq!(others, [vec![3]]);
        // The person's own word is the last, wherever the certificate stands.
        let own = Roots::of(MOZILLA, system(&[], &company), company.clone());
        assert_eq!(count(&own, 0), all.len() + 1);
        assert_eq!(own.allowed(company.clone().into_iter()), company);
    }
}
