//! Where a mail domain has the keys of its people: the Web Key Directory (draft-koch-openpgp-webkey-service-22).

use my_mail_net::Host;
use my_mail_seal::facts::Address;
use my_mail_seal::pgp::PublicKeys;
use sha1::{Digest as _, Sha1};
use url::Url;

use crate::net::{Exists, public_name};
use crate::web::Rules;
use crate::{KeyLookup, Problem};

/// The largest answer. A key has some kilobytes.
const FILE: usize = 1024 * 1024;
const REDIRECTS: usize = 5;

impl KeyLookup {
    /// The keys the domain gives for this address. `None` if it has none.
    pub(crate) async fn at_domain(
        &self,
        address: &str,
        read: &Address,
        domain: &Host,
    ) -> Result<Option<PublicKeys>, Problem> {
        // As it was written: the server may tell capital letters apart.
        let local = address.rsplit_once('@').map_or("", |(local, _)| local);
        let hash = hash(read.local());
        let domain = domain.as_str();
        // A name for the keys alone. Only if there is no such name the domain's web server is asked: one that is silent now
        // may answer in a minute, and until then the other one could say anything.
        let special = public_name(&format!("openpgpkey.{domain}"));
        let is_special = match &special {
            Some(host) => self.net.exists(host).await,
            None => Exists::No,
        };
        let place = match (is_special, special) {
            (Exists::Unknown, _) => return Err(Problem::NoAnswer),
            (Exists::Yes, Some(host)) => {
                let host = host.as_str();
                format!("https://{host}/.well-known/openpgpkey/{domain}/hu/{hash}")
            }
            _ => {
                match public_name(domain) {
                    Some(host) => match self.net.exists(&host).await {
                        Exists::Yes => {}
                        Exists::No => return Ok(None),
                        Exists::Unknown => return Err(Problem::NoAnswer),
                    },
                    None => return Ok(None),
                }
                format!("https://{domain}/.well-known/openpgpkey/hu/{hash}")
            }
        };
        let mut url = Url::parse(&place).map_err(|_| Problem::Unexpected)?;
        url.query_pairs_mut().append_pair("l", local);
        let rules = Rules {
            redirects: REDIRECTS,
            size: FILE,
        };
        let Some(file) = self.web.get(url, rules).await? else {
            return Ok(None);
        };
        // Many web servers have a page for every address, and say that all is well: that is no key.
        Ok(PublicKeys::read(&file).ok())
    }
}

/// The name of a person in the directory.
fn hash(local: &str) -> String {
    zbase32(&Sha1::digest(local.as_bytes()))
}

/// Z-Base-32 of whole groups of five bytes, as those of SHA-1 are.
fn zbase32(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";
    let mut text = String::new();
    for group in bytes.chunks(5) {
        let bits = group
            .iter()
            .fold(0_u64, |bits, byte| bits << 8 | u64::from(*byte));
        for at in (0..8).rev() {
            let letter = (bits >> (at * 5) & 31).to_le_bytes()[0];
            text.push(char::from(LETTERS[usize::from(letter)]));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_has_the_name_of_the_draft() {
        // Section 3.1: Joe.Doe@Example.ORG.
        let read = Address::read("Joe.Doe@Example.ORG").unwrap();
        assert_eq!(hash(read.local()), "iy9q119eutrkn8s1mk4r39qejnbu3n5q");
        assert_eq!(zbase32(&[0; 5]), "yyyyyyyy");
        assert_eq!(zbase32(&[0xff; 5]), "99999999");
    }
}
