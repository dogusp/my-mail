//! The public list keys.openpgp.org (its API: <https://keys.openpgp.org/about/api>), run by volunteers for everybody. It
//! shows an address on a key only after its owner confirmed it by mail.

use std::collections::HashMap;

use my_mail_seal::facts::Address;
use my_mail_seal::pgp::{Fingerprint, PublicKeys};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::web::Rules;
use crate::{KeyLookup, Problem};

const LIST: &str = "https://keys.openpgp.org/vks/v1/";
const FILE: usize = 1024 * 1024;
/// It answers itself, and sends nobody elsewhere.
const RULES: Rules = Rules {
    redirects: 0,
    size: FILE,
};

/// What came of putting a key on the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Publication {
    /// The list sends a mail to the address. The key is there already; the address is shown on it, and it is found by it, only
    /// after the person followed the link in that mail.
    Asked,
    /// It was there before, with this address.
    Shown,
}

#[derive(Serialize)]
struct Upload<'a> {
    keytext: &'a str,
}

#[derive(Serialize)]
struct Verify<'a> {
    token: &'a str,
    addresses: [&'a str; 1],
}

/// What the list says to both.
#[derive(Deserialize)]
struct Standing {
    token: String,
    key_fpr: String,
    /// Of each address.
    status: HashMap<String, String>,
}

impl Standing {
    /// How it stands with this address on this key.
    fn of(&self, address: &Address, key: &Fingerprint) -> Option<&str> {
        let is_key = self.key_fpr.eq_ignore_ascii_case(&key.to_string());
        let mut all = self.status.iter().filter(|_| is_key);
        let own = all.find(|(one, _)| Address::read(one).as_ref() == Some(address));
        own.map(|(_, state)| &state[..])
    }
}

impl KeyLookup {
    /// The key on the list with this address. `None` if there is none.
    pub(crate) async fn on_list(&self, address: &str) -> Result<Option<PublicKeys>, Problem> {
        let mut url = place("by-email/")?;
        url.path_segments_mut()
            .map_err(|()| Problem::Unexpected)?
            .pop_if_empty()
            .push(address);
        let Some(file) = self.web.get(url, RULES).await? else {
            return Ok(None);
        };
        let keys = PublicKeys::read(&file).map_err(|_| Problem::Unexpected)?;
        Ok(Some(keys))
    }

    /// Puts the person's own key on the list, for one address, and has the mail sent that asks him to confirm it. **Only
    /// after he chose so:** the key can be seen by everybody then, and never be taken down, only taken back. Names for other
    /// addresses are not sent.
    ///
    /// # Errors
    /// Any [`Problem`]. If it is one, the key may be there all the same; doing it again harms nothing.
    pub async fn publish(
        &self,
        address: &str,
        public: &PublicKeys,
        name: &Fingerprint,
    ) -> Result<Publication, Problem> {
        let read = Address::read(address).ok_or(Problem::Unexpected)?;
        let own = public.only_for(&read);
        if own.all().len() != 1 {
            return Err(Problem::Unexpected);
        }
        let text = String::from_utf8(own.to_text()).map_err(|_| Problem::Unexpected)?;
        let status = self.post("upload", &Upload { keytext: &text }).await?;
        match status.of(&read, name) {
            Some("published") => return Ok(Publication::Shown),
            Some("unpublished" | "pending") => {}
            _ => return Err(Problem::Unexpected),
        }
        let verify = Verify {
            token: &status.token,
            addresses: [address],
        };
        let status = self.post("request-verify", &verify).await?;
        match status.of(&read, name) {
            Some("pending") => Ok(Publication::Asked),
            Some("published") => Ok(Publication::Shown),
            _ => Err(Problem::Unexpected),
        }
    }

    async fn post(&self, what: &str, question: &impl Serialize) -> Result<Standing, Problem> {
        let question = serde_json::to_vec(question).map_err(|_| Problem::Unexpected)?;
        let answer = self.web.post(place(what)?, question, RULES).await?;
        serde_json::from_slice(&answer).map_err(|_| Problem::Unexpected)
    }
}

fn place(what: &str) -> Result<Url, Problem> {
    Url::parse(LIST)
        .and_then(|list| list.join(what))
        .map_err(|_| Problem::Unexpected)
}
