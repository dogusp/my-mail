//! What was looked up about certificates that were taken back, and is used until it is too old.

use std::collections::BTreeMap;
use std::fmt;

use my_mail_seal::facts::Place;

/// The most that goes to the helper at once, in bytes. It takes 64 MiB, with the certificates.
const TOGETHER: usize = 40 * 1024 * 1024;

/// Lists by their address, and answers by their address and the question. **As they came:** the helper finds out whether
/// each was made by the one who may, for this certificate, and whether it is still good.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Kept {
    lists: BTreeMap<String, Vec<u8>>,
    answers: BTreeMap<(String, Vec<u8>), Vec<u8>>,
}

impl fmt::Debug for Kept {
    /// Numbers only: the addresses say whose certificates were looked up.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (lists, answers) = (self.lists.len(), self.answers.len());
        write!(formatter, "Kept({lists} lists, {answers} answers)")
    }
}

impl Kept {
    /// Keeps a list, in place of the one that was there.
    pub fn put_list(&mut self, address: String, list: Vec<u8>) {
        self.lists.insert(address, list);
    }

    /// Keeps the answer to a question, in place of the one that was there.
    pub fn put_answer(&mut self, address: String, question: Vec<u8>, answer: Vec<u8>) {
        self.answers.insert((address, question), answer);
    }

    /// Adds what is new. What came from the internet goes through [`Judge::sift`](crate::Judge::sift) first.
    pub fn add(&mut self, news: Self) {
        self.lists.extend(news.lists);
        self.answers.extend(news.answers);
    }

    /// Every list with its address, to be stored.
    pub fn lists(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.lists.iter().map(|(at, list)| (&at[..], &list[..]))
    }

    /// Every answer with its address and the question, to be stored.
    pub fn answers(&self) -> impl Iterator<Item = (&str, &[u8], &[u8])> {
        let all = self.answers.iter();
        all.map(|((at, question), answer)| (&at[..], &question[..], &answer[..]))
    }

    /// Whether there is nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty() && self.answers.is_empty()
    }

    /// The lists and the answers for these places, as far as they go to the helper together.
    pub(crate) fn of(&self, places: &[Place]) -> Found<'_> {
        let mut room = TOGETHER;
        let mut fits = |one: &[u8]| match room.checked_sub(one.len()) {
            Some(rest) => {
                room = rest;
                true
            }
            None => false,
        };
        let mut named: Vec<_> = places.iter().flat_map(|place| &place.lists).collect();
        named.sort();
        named.dedup();
        let lists = named
            .into_iter()
            .filter_map(|at| self.lists.get_key_value(at));
        let lists = lists.filter(|(_, one)| fits(one)).collect();
        let answers = places
            .iter()
            .filter_map(|place| self.answers.get_key_value(place.ask.as_ref()?));
        let answers = answers.filter(|(_, one)| fits(one)).collect();
        Found { lists, answers }
    }

    /// What of this may take the place of what `before` has: each with when it was made. **Everybody on the way of plain HTTP can
    /// give another file**, so what isn't by whoever may say it goes, and so does what is older than the one that is here.
    pub(crate) fn newer(found: &Found<'_>, made: &Made, before: &Made) -> Self {
        let mut kept = Self::default();
        for (at, list) in &found.lists {
            if is_newer(made.lists.get(*at), before.lists.get(*at)) {
                kept.lists.insert((*at).clone(), (*list).clone());
            }
        }
        for (at, answer) in &found.answers {
            if is_newer(made.answers.get(*at), before.answers.get(*at)) {
                kept.answers.insert((*at).clone(), (*answer).clone());
            }
        }
        kept
    }
}

fn is_newer(new: Option<&i64>, here: Option<&i64>) -> bool {
    new.is_some_and(|new| here.is_none_or(|here| new >= here))
}

/// What is kept for some places.
pub(crate) struct Found<'k> {
    lists: Vec<(&'k String, &'k Vec<u8>)>,
    answers: Vec<KeptAnswer<'k>>,
}

/// An answer, by the place it came from and the certificate it is about.
type KeptAnswer<'k> = (&'k (String, Vec<u8>), &'k Vec<u8>);

/// When each was made that is by whoever may say it. The others aren't in it.
#[derive(Default)]
pub(crate) struct Made {
    lists: BTreeMap<String, i64>,
    answers: BTreeMap<(String, Vec<u8>), i64>,
}

impl Found<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.lists.is_empty() && self.answers.is_empty()
    }

    /// The lists for the helper.
    pub(crate) fn lists(&self) -> Vec<Vec<u8>> {
        self.lists.iter().map(|(_, one)| (*one).clone()).collect()
    }

    /// The answers for it.
    pub(crate) fn answers(&self) -> Vec<Vec<u8>> {
        self.answers.iter().map(|(_, one)| (*one).clone()).collect()
    }

    /// Puts what the helper said of each, in the order they were given, to where they are from. **It has to be about a certificate
    /// that names this place**: the root's list is a good one too, and says nothing where the authority's below it is wanted.
    pub(crate) fn made(&self, places: &[Place]) -> Made {
        let mut found = Made::default();
        for place in places {
            for ((at, _), made) in self.lists.iter().zip(&place.by_lists) {
                if let Some(made) = made
                    && place.lists.contains(at)
                {
                    found.lists.insert((*at).clone(), *made);
                }
            }
            for ((at, _), made) in self.answers.iter().zip(&place.by_answers) {
                if let Some(made) = made
                    && place.ask.as_ref() == Some(*at)
                {
                    found.answers.insert((*at).clone(), *made);
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(list: &str, ask: &str) -> Place {
        Place {
            certificate: [0; 32],
            withdrawn: None,
            lists: vec![list.into(), "http://example.org/other".into()],
            ask: Some((ask.into(), vec![1])),
            by_lists: Vec::new(),
            by_answers: Vec::new(),
        }
    }

    #[test]
    fn only_what_belongs_to_a_place_is_given() {
        let mut kept = Kept::default();
        assert!(kept.is_empty());
        kept.put_list("one".into(), vec![1]);
        kept.put_list("two".into(), vec![2]);
        kept.put_answer("ask".into(), vec![1], vec![3]);
        kept.put_answer("ask".into(), vec![2], vec![4]);
        let mut news = Kept::default();
        news.put_list("two".into(), vec![5]);
        kept.add(news);
        let found = kept.of(&[place("one", "ask")]);
        assert_eq!(
            (found.lists(), found.answers()),
            (vec![vec![1]], vec![vec![3]])
        );
        // One list for two certificates goes once.
        let found = kept.of(&[place("two", "none"), place("two", "none")]);
        assert_eq!((found.lists(), found.answers()), (vec![vec![5]], vec![]));
        assert!(!found.is_empty() && kept.of(&[]).is_empty());
        assert_eq!((kept.lists().count(), kept.answers().count()), (2, 2));
        assert_eq!(format!("{kept:?}"), "Kept(2 lists, 2 answers)");
    }

    #[test]
    fn what_is_too_much_for_the_helper_is_left_out() {
        let mut kept = Kept::default();
        kept.put_list("one".into(), vec![0; TOGETHER - 1]);
        kept.put_answer("ask".into(), vec![1], vec![0; 2]);
        let found = kept.of(&[place("one", "ask")]);
        assert_eq!((found.lists().len(), found.answers().len()), (1, 0));
    }

    /// `[list, answer]`, by when each was made, and what is here already.
    #[test]
    fn only_what_counts_and_is_not_older_takes_the_place_of_another() {
        let mut news = Kept::default();
        news.put_list("one".into(), vec![1]);
        news.put_answer("ask".into(), vec![1], vec![2]);
        let places = [place("one", "ask")];
        let found = news.of(&places);
        let made = |list, answer| {
            let mut place = place("one", "ask");
            (place.by_lists, place.by_answers) = (vec![list], vec![answer]);
            found.made(&[place])
        };
        let taken = |new: [Option<i64>; 2], here: [Option<i64>; 2]| {
            let [new, here] = [new, here].map(|[list, answer]| made(list, answer));
            let taken = Kept::newer(&found, &new, &here);
            [taken.lists().count(), taken.answers().count()]
        };
        assert_eq!(taken([Some(5), Some(5)], [None, None]), [1, 1]);
        assert_eq!(taken([Some(5), Some(5)], [Some(4), Some(5)]), [1, 1]);
        // Older, each beside one that isn't.
        assert_eq!(taken([Some(5), Some(5)], [Some(6), Some(1)]), [0, 1]);
        assert_eq!(taken([Some(5), Some(5)], [Some(1), Some(6)]), [1, 0]);
        // By somebody who may not say it, whatever is here.
        assert_eq!(taken([None, Some(5)], [None, None]), [0, 1]);
        assert_eq!(taken([Some(5), None], [Some(1), Some(1)]), [1, 0]);
        // It is good for another certificate, which has its list elsewhere.
        let mut other = place("two", "else");
        (other.by_lists, other.by_answers) = (vec![Some(5)], vec![Some(5)]);
        let made = found.made(&[other]);
        assert!(made.lists.is_empty() && made.answers.is_empty());
    }
}
