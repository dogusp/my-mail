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

    /// Adds what is new.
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
    pub(crate) fn of(&self, places: &[Place]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let mut room = TOGETHER;
        let mut fits = |one: &&Vec<u8>| match room.checked_sub(one.len()) {
            Some(rest) => {
                room = rest;
                true
            }
            None => false,
        };
        let mut named: Vec<_> = places.iter().flat_map(|place| &place.lists).collect();
        named.sort();
        named.dedup();
        let lists = named.into_iter().filter_map(|at| self.lists.get(at));
        let lists = lists.filter(&mut fits).cloned().collect();
        let answers = places
            .iter()
            .filter_map(|place| self.answers.get(place.ask.as_ref()?));
        (lists, answers.filter(&mut fits).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(list: &str, ask: &str) -> Place {
        Place {
            lists: vec![list.into(), "http://example.org/other".into()],
            ask: Some((ask.into(), vec![1])),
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
        assert_eq!(
            kept.of(&[place("one", "ask")]),
            (vec![vec![1]], vec![vec![3]])
        );
        // One list for two certificates goes once.
        let two = [place("two", "none"), place("two", "none")];
        assert_eq!(kept.of(&two), (vec![vec![5]], vec![]));
        assert_eq!((kept.lists().count(), kept.answers().count()), (2, 2));
        assert_eq!(format!("{kept:?}"), "Kept(2 lists, 2 answers)");
    }

    #[test]
    fn what_is_too_much_for_the_helper_is_left_out() {
        let mut kept = Kept::default();
        kept.put_list("one".into(), vec![0; TOGETHER - 1]);
        kept.put_answer("ask".into(), vec![1], vec![0; 2]);
        let (lists, answers) = kept.of(&[place("one", "ask")]);
        assert_eq!((lists.len(), answers.len()), (1, 0));
    }
}
