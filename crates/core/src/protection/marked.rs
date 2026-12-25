//! Whom the user always encrypts to, among the people a mail would go readable to: mails about meetings can't be encrypted, so whoever is
//! marked "Always encrypt" gets one only after the user said so (`docs/ARCHITECTURE.md` §9.2, "Mails about meetings").

use my_mail_compose::Recipient;
use my_mail_model::{ClaimedAddress, DisplayName, Mailbox, address_key};

use super::sealing::Protects;

/// People a mail doesn't go to by itself, because it would go readable and the user always encrypts to them.
///
/// `Debug` shows neither names nor addresses.
#[derive(Clone, PartialEq, Eq)]
pub struct Marked {
    /// Who they are. Never empty.
    pub people: Vec<Mailbox>,
    /// They are marked "Always encrypt". `false` when nobody can find out who is: then everybody counts as marked.
    pub is_certain: bool,
}

impl std::fmt::Debug for Marked {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Marked")
            .field("people", &self.people.len())
            .field("is_certain", &self.is_certain)
            .finish()
    }
}

impl Marked {
    /// Whether the user, who agreed to a readable mail to these, agreed to one to all of `others`, too.
    pub(crate) fn has_all(&self, others: &Self) -> bool {
        let is_here = |one: &Mailbox| self.has(one.address.as_str());
        others.people.iter().all(is_here)
    }

    /// Whether this address is one of theirs.
    pub(crate) fn has(&self, address: &str) -> bool {
        let wanted = address_key(address);
        let mut people = self.people.iter();
        people.any(|one| address_key(one.address.as_str()) == wanted)
    }
}

/// Who among `people` the user always encrypts to; `None` when it is nobody. **An error is not a no**: when it can't be found out, it is
/// all of them.
pub(crate) async fn marked_among(protects: &dyn Protects, people: &[Recipient]) -> Option<Marked> {
    let mut each: Vec<&Recipient> = Vec::new();
    for one in people {
        let is_same = |other: &&Recipient| {
            address_key(other.address().as_str()) == address_key(one.address().as_str())
        };
        if !each.iter().any(is_same) {
            each.push(one);
        }
    }
    if each.is_empty() {
        return None;
    }
    let addresses = each.iter().map(|one| one.address().as_str().to_owned());
    let (marked, is_certain) = match protects.marked(addresses.collect()).await {
        Ok(marked) => (Some(marked), true),
        Err(error) => {
            tracing::warn!(%error, "nobody can say who is always encrypted to");
            (None, false)
        }
    };
    let is_marked = |one: &&Recipient| {
        let marked = marked.as_ref();
        marked.is_none_or(|marked| marked.iter().any(|other| other == one.address().as_str()))
    };
    let people: Vec<Mailbox> = each
        .into_iter()
        .filter(is_marked)
        .map(|one| Mailbox {
            name: DisplayName::new(one.name().as_str()),
            address: ClaimedAddress::new(one.address().as_str()),
        })
        .collect();
    (!people.is_empty()).then_some(Marked { people, is_certain })
}

/// Who among `people` would get a readable mail though the user always encrypts to them and didn't agree to that; `None` when the mail can
/// go. Only tests have nobody to ask.
pub(crate) async fn not_agreed(
    protects: Option<&dyn Protects>,
    people: &[Recipient],
    agreed: Option<&Marked>,
) -> Option<Marked> {
    let marked = marked_among(protects?, people).await?;
    let is_agreed = agreed.is_some_and(|agreed| agreed.has_all(&marked));
    (!is_agreed).then_some(marked)
}

/// Nothing but marks, for tests: who is marked, or that nobody can say it. What it protects with is nothing.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct OnlyMarks {
    /// Addresses as they are written in mails.
    marked: std::sync::Mutex<Option<Vec<String>>>,
}

#[cfg(test)]
impl OnlyMarks {
    /// These are marked from now on.
    pub(crate) fn are(&self, addresses: &[&str]) {
        let all = addresses.iter().map(|one| (*one).to_owned()).collect();
        *self.marked.lock().unwrap() = Some(all);
    }

    /// Nobody can say it any more. So it is at first, too.
    pub(crate) fn are_unknown(&self) {
        *self.marked.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod only_marks {
    use my_mail_confine::Secret;
    use my_mail_mime::{Outgoing, Readers};
    use my_mail_store::{OwnKeyId, Protection};

    use super::super::open::Coming;
    use super::super::sealing::{
        NotProtected, OwnSealed, Protects, Ready, Standing, Unsure, Wish, WithoutKeys,
    };
    use super::OnlyMarks;

    impl Protects for OnlyMarks {
        fn standing(&self, wish: Wish) -> Coming<'_, Result<Standing, Unsure>> {
            WithoutKeys.standing(wish)
        }

        fn unlock(
            &self,
            key: OwnKeyId,
            words: Option<(Secret, bool)>,
        ) -> Coming<'_, Result<(), NotProtected>> {
            WithoutKeys.unlock(key, words)
        }

        fn always(&self, people: Vec<String>, is_on: bool) -> Coming<'_, Result<(), NotProtected>> {
            WithoutKeys.always(people, is_on)
        }

        fn marked(&self, people: Vec<String>) -> Coming<'_, Result<Vec<String>, NotProtected>> {
            let known = self.marked.lock().unwrap().clone();
            let marked: Result<Vec<String>, _> = known.ok_or(NotProtected::Passing).map(|known| {
                let is_marked = people.into_iter().filter(|one| known.contains(one));
                is_marked.collect()
            });
            Box::pin(std::future::ready(marked))
        }

        fn needed(&self, is_so: bool) {
            WithoutKeys.needed(is_so);
        }

        fn close(
            &self,
            account: String,
            content: Vec<u8>,
        ) -> Coming<'_, Result<OwnSealed, NotProtected>> {
            WithoutKeys.close(account, content)
        }

        fn closes_with(&self, account: String) -> Coming<'_, Result<OwnKeyId, NotProtected>> {
            WithoutKeys.closes_with(account)
        }

        fn draft(
            &self,
            account: String,
            message: Outgoing,
            mark: [u8; 16],
            note: Vec<u8>,
        ) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
            WithoutKeys.draft(account, message, mark, note)
        }

        fn open(&self, sealed: Vec<u8>) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
            WithoutKeys.open(sealed)
        }

        fn prepare(
            &self,
            wish: Wish,
            protection: Protection,
            accepted: Vec<String>,
        ) -> Coming<'_, Result<Ready, NotProtected>> {
            WithoutKeys.prepare(wish, protection, accepted)
        }

        fn protect<'a>(
            &'a self,
            ready: &'a Ready,
            message: Outgoing,
            cover: Readers,
            readers: Vec<String>,
        ) -> Coming<'a, Result<Vec<u8>, NotProtected>> {
            WithoutKeys.protect(ready, message, cover, readers)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::WithoutKeys;
    use super::*;

    fn person(name: &str, address: &str) -> Recipient {
        Recipient::new(name, address.parse().unwrap())
    }

    fn marked(addresses: &[&str]) -> Marked {
        let people = addresses.iter().map(|address| Mailbox {
            name: DisplayName::new("Somebody"),
            address: ClaimedAddress::new(address),
        });
        Marked {
            people: people.collect(),
            is_certain: true,
        }
    }

    #[tokio::test]
    async fn only_whoever_is_marked_is_named() {
        let marks = OnlyMarks::default();
        let people = [
            person("Mateo Silva", "mateo@example.org"),
            person("Sam", "sam@example.org"),
        ];
        assert!(!marked_among(&marks, &people).await.unwrap().is_certain);
        marks.are(&["sam@example.org", "lena@example.org"]);
        let one = marked_among(&marks, &people).await.unwrap();
        assert!(one.is_certain);
        assert_eq!(one.people.len(), 1);
        assert_eq!(one.people[0].label(), "Sam");
        assert_eq!(one.people[0].address.as_str(), "sam@example.org");
        marks.are(&[]);
        assert_eq!(marked_among(&marks, &people).await, None);
    }

    /// The keys can't be opened: nobody knows who is marked, and that never means that nobody is.
    #[tokio::test]
    async fn everybody_counts_as_marked_when_nobody_can_say_it() {
        let people = [
            person("Mateo Silva", "mateo@example.org"),
            person("", "sam@example.org"),
            person("Mateo", "Mateo@Example.org"),
        ];
        let all = marked_among(&WithoutKeys, &people).await.unwrap();
        assert!(!all.is_certain);
        let named: Vec<_> = all.people.iter().map(Mailbox::label).collect();
        assert_eq!(named, ["Mateo Silva", "sam@example.org"], "each once");
        assert_eq!(marked_among(&WithoutKeys, &[]).await, None);
    }

    #[test]
    fn a_yes_is_for_the_people_it_named() {
        let both = marked(&["mateo@example.org", "sam@example.org"]);
        let mateo = marked(&["Mateo@EXAMPLE.org"]);
        assert!(both.has_all(&mateo) && both.has_all(&both));
        assert!(!mateo.has_all(&both));
        assert!(!mateo.has_all(&marked(&["mateo@example.com"])));
        assert!(both.has("SAM@example.org") && !both.has("lena@example.org"));
    }

    #[tokio::test]
    async fn a_mail_goes_only_where_the_user_agreed_to_everybody_marked() {
        let marks = OnlyMarks::default();
        marks.are(&["mateo@example.org", "sam@example.org"]);
        let people = [
            person("Mateo Silva", "mateo@example.org"),
            person("Sam", "sam@example.org"),
        ];
        let mateo = marked(&["mateo@example.org"]);
        let both = marked(&["mateo@example.org", "sam@example.org"]);
        for agreed in [None, Some(&mateo)] {
            let asks = not_agreed(Some(&marks), &people, agreed).await.unwrap();
            assert_eq!(asks.people.len(), 2, "all of them are named");
        }
        assert_eq!(not_agreed(Some(&marks), &people, Some(&both)).await, None);
        assert_eq!(
            not_agreed(Some(&marks), &people[..1], Some(&mateo)).await,
            None
        );
        marks.are(&[]);
        assert_eq!(not_agreed(Some(&marks), &people, None).await, None);
        assert_eq!(not_agreed(None, &people, None).await, None);
    }

    #[test]
    fn nobody_is_named_in_a_log() {
        let shown = format!("{:?}", marked(&["mateo@example.org"]));
        assert_eq!(shown, "Marked { people: 1, is_certain: true }");
    }
}
