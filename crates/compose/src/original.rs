//! The message that is answered or forwarded, and what follows from it for the new one: who it goes
//! to, from which address, its subject and its place in the conversation.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::{Mailbox, Subject};

use crate::date::SentAt;
use crate::recipient::{AddressKey, Recipient, RecipientEntry, RecipientList};
use crate::thread::MessageIdHeader;

/// How a message is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnswerKind {
    /// To whoever wrote it.
    Reply,
    /// To everybody on it.
    ReplyAll,
    /// To somebody else, with its files.
    Forward,
}

/// The body of the original.
#[derive(Clone, Copy)]
pub enum OriginalBody<'a> {
    /// HTML as the server gave it. It is sanitised here.
    Html(&'a str),
    /// Plain text.
    Text(&'a str),
}

impl fmt::Debug for OriginalBody<'_> {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Html(html) => write!(formatter, "Html({} bytes)", html.len()),
            Self::Text(text) => write!(formatter, "Text({} bytes)", text.len()),
        }
    }
}

/// The message that is answered or forwarded.
#[derive(Debug, Clone)]
pub struct Original<'a> {
    /// Who it says it is from.
    pub from: Option<Mailbox>,
    /// Who sent it, when somebody did for the `from` person.
    pub sender: Option<Mailbox>,
    /// Where answers should go (`Reply-To`).
    pub reply_to: Vec<Mailbox>,
    /// Its To recipients.
    pub to: Vec<Mailbox>,
    /// Its Cc recipients.
    pub cc: Vec<Mailbox>,
    /// The address of the mailing list it came through (`List-Post`), if it did.
    pub list_post: Option<Mailbox>,
    /// Its subject.
    pub subject: Subject,
    /// When it was sent.
    pub sent: Option<SentAt>,
    /// Its `Message-ID`.
    pub message_id: Option<MessageIdHeader>,
    /// Its `References`.
    pub references: Vec<MessageIdHeader>,
    /// Its text.
    pub body: OriginalBody<'a>,
}

/// The addresses mail for an account arrives at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnAddresses {
    primary: Recipient,
    aliases: Vec<Recipient>,
}

impl OwnAddresses {
    /// The account's own address and its aliases.
    #[must_use]
    pub fn new(primary: Recipient, aliases: Vec<Recipient>) -> Self {
        Self { primary, aliases }
    }

    /// The account's own address.
    #[must_use]
    pub const fn primary(&self) -> &Recipient {
        &self.primary
    }

    /// Every address, the account's own first.
    pub fn all(&self) -> impl Iterator<Item = &Recipient> {
        std::iter::once(&self.primary).chain(&self.aliases)
    }

    fn keys(&self) -> HashSet<AddressKey> {
        self.all().map(Recipient::key).collect()
    }
}

/// Who an answer goes to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AnswerRecipients {
    /// To.
    pub to: RecipientList,
    /// Cc.
    pub cc: RecipientList,
}

impl Original<'_> {
    /// Who an answer goes to.
    ///
    /// - A reply goes to the `Reply-To` addresses, or to whoever the message is from. That is so for
    ///   a message from the user's own address too: a contact form writes to its owner in their own
    ///   name, and only `Reply-To` says who filled it in. Without one, a reply to the user's own
    ///   message (from Sent Items) goes on to the people it was sent to.
    /// - A reply to all goes to those and the others in To, and keeps the ones in Cc there. The
    ///   user's own addresses are left out, and nobody is in it twice.
    /// - Some mailing lists set `Reply-To` to the list itself, alone or beside the author. "Reply"
    ///   goes to the author only, as in Thunderbird: a private answer sent to a whole list cannot be
    ///   taken back, while "Reply all" is one key away and goes to both.
    /// - Somebody whose address is none stays in the field, marked, so that they are not lost
    ///   without a word.
    /// - Only when nobody would be left does it go to the user's own address: they wrote to
    ///   themselves.
    /// - A forwarded message goes to nobody yet.
    #[must_use]
    pub fn answer_recipients(&self, kind: AnswerKind, own: &OwnAddresses) -> AnswerRecipients {
        let mut answer = AnswerRecipients::default();
        if kind == AnswerKind::Forward {
            return answer;
        }
        let own = own.keys();
        let is_own = |mailbox: &Mailbox| {
            RecipientEntry::from(mailbox)
                .recipient()
                .is_some_and(|recipient| own.contains(&recipient.key()))
        };
        let others = |mailboxes: &[Mailbox]| {
            mailboxes
                .iter()
                .filter(|mailbox| !is_own(mailbox))
                .filter_map(entry)
                .collect::<Vec<_>>()
        };
        let author = self.from.as_ref().or(self.sender.as_ref());
        let is_from_user = author.is_some_and(is_own);
        let reply_to = others(&self.reply_to);
        let is_lists_doing = self.goes_to_list(&reply_to, author);
        if is_from_user && (reply_to.is_empty() || is_lists_doing) {
            // The user's own message: on to the people it was sent to.
            answer.to.extend(others(&self.to));
            if kind == AnswerKind::ReplyAll || answer.to.is_empty() {
                answer.cc.extend(others(&self.cc));
            }
            if answer.to.is_empty() {
                answer.to = std::mem::take(&mut answer.cc);
            }
        } else {
            if is_lists_doing || reply_to.is_empty() {
                answer.to.extend(author.and_then(entry));
            }
            if !is_lists_doing || kind == AnswerKind::ReplyAll {
                answer.to.extend(reply_to);
            }
            if kind == AnswerKind::ReplyAll {
                answer.to.extend(others(&self.to));
                let keys = answer.to.recipients().map(Recipient::key);
                let in_to = keys.collect::<HashSet<_>>();
                answer
                    .cc
                    .extend(others(&self.cc).into_iter().filter(|entry| {
                        entry
                            .recipient()
                            .is_none_or(|recipient| !in_to.contains(&recipient.key()))
                    }));
            }
        }
        if answer.to.is_empty() && answer.cc.is_empty() {
            answer.to.extend(author.and_then(entry));
        }
        answer
    }

    /// Whether `reply_to` is what a mailing list made of it: the list, with nobody else but the
    /// `author`, who can be written to instead.
    fn goes_to_list(&self, reply_to: &[RecipientEntry], author: Option<&Mailbox>) -> bool {
        let key = |mailbox: Option<&Mailbox>| {
            let entry = RecipientEntry::from(mailbox?);
            entry.recipient().map(Recipient::key)
        };
        let (Some(list), Some(author)) = (key(self.list_post.as_ref()), key(author)) else {
            return false;
        };
        let keys = reply_to
            .iter()
            .map(|entry| entry.recipient().map(Recipient::key))
            .collect::<Vec<_>>();
        keys.contains(&Some(list.clone()))
            && keys
                .iter()
                .flatten()
                .all(|key| *key == list || *key == author)
            && !keys.contains(&None)
    }

    /// The user's address an answer is from: the one the message was sent to (To before Cc), or the
    /// one it was sent from when it is the user's own, or else the account's.
    #[must_use]
    pub fn answer_from<'o>(&self, own: &'o OwnAddresses) -> &'o Recipient {
        self.from
            .iter()
            .chain(&self.to)
            .chain(&self.cc)
            .find_map(|mailbox| {
                let key = RecipientEntry::from(mailbox).recipient()?.key();
                own.all().find(|own| own.key() == key)
            })
            .unwrap_or(own.primary())
    }

    /// The subject of an answer: `Re: ` or `Fw: `, as Outlook writes them, once, whatever markers
    /// the original had.
    #[must_use]
    pub fn answer_subject(&self, kind: AnswerKind) -> Subject {
        let marker = match kind {
            AnswerKind::Reply | AnswerKind::ReplyAll => "Re:",
            AnswerKind::Forward => "Fw:",
        };
        Subject::new(&format!("{marker} {}", self.subject.without_markers()))
    }
}

/// The entry for somebody the original names, or `None` when it names nobody.
fn entry(mailbox: &Mailbox) -> Option<RecipientEntry> {
    (!mailbox.label().is_empty()).then(|| mailbox.into())
}

#[cfg(test)]
mod tests {
    use my_mail_model::ClaimedAddress;

    use super::*;

    fn mailbox(address: &str) -> Mailbox {
        Mailbox {
            name: "".into(),
            address: ClaimedAddress::new(address),
        }
    }

    fn mailboxes(addresses: &str) -> Vec<Mailbox> {
        addresses.split_whitespace().map(mailbox).collect()
    }

    fn original(from: &str, to: &str, cc: &str) -> Original<'static> {
        Original {
            from: Some(mailbox(from)),
            sender: None,
            reply_to: Vec::new(),
            to: mailboxes(to),
            cc: mailboxes(cc),
            list_post: None,
            subject: Subject::new("Plans"),
            sent: None,
            message_id: None,
            references: Vec::new(),
            body: OriginalBody::Text(""),
        }
    }

    fn own() -> OwnAddresses {
        let address = |text: &str| Recipient::new("Me", text.parse().unwrap());
        OwnAddresses::new(
            address("me@example.com"),
            vec![address("alias@example.com")],
        )
    }

    /// `to | cc` of an answer.
    fn answer(original: &Original<'_>, kind: AnswerKind) -> String {
        let answer = original.answer_recipients(kind, &own());
        let line = |list: &RecipientList| {
            let labels = list.entries().iter().map(RecipientEntry::label);
            labels.collect::<Vec<_>>().join(" ")
        };
        format!("{} | {}", line(&answer.to), line(&answer.cc))
    }

    use AnswerKind::{Forward, Reply, ReplyAll};

    #[test]
    fn a_reply_goes_to_the_author() {
        let message = original("a@x.example", "me@example.com b@x.example", "c@x.example");
        assert_eq!(answer(&message, Reply), "a@x.example | ");
        assert_eq!(answer(&message, Forward), " | ");
        assert_eq!(
            answer(&message, ReplyAll),
            "a@x.example b@x.example | c@x.example"
        );
    }

    #[test]
    fn own_addresses_and_repeated_ones_are_left_out() {
        let message = original(
            "a@x.example",
            "ALIAS@example.com A@x.example b@x.example",
            "me@EXAMPLE.com b@X.example c@x.example c@x.example",
        );
        assert_eq!(
            answer(&message, ReplyAll),
            "a@x.example b@x.example | c@x.example"
        );
    }

    #[test]
    fn reply_to_comes_before_the_author() {
        let mut message = original("a@x.example", "me@example.com", "c@x.example");
        message.reply_to = mailboxes("desk@x.example me@example.com");
        assert_eq!(answer(&message, Reply), "desk@x.example | ");
        assert_eq!(answer(&message, ReplyAll), "desk@x.example | c@x.example");
        // Only the user's own address there: it says nothing.
        message.reply_to = mailboxes("me@example.com");
        assert_eq!(answer(&message, Reply), "a@x.example | ");
    }

    #[test]
    fn a_private_answer_does_not_go_to_a_whole_list() {
        let mut message = original("a@x.example", "list@x.example", "");
        message.reply_to = mailboxes("list@x.example");
        // Nothing says it is a list.
        assert_eq!(answer(&message, Reply), "list@x.example | ");
        message.list_post = Some(mailbox("List@x.example"));
        assert_eq!(answer(&message, Reply), "a@x.example | ");
        assert_eq!(answer(&message, ReplyAll), "a@x.example list@x.example | ");
        // The list added itself to the author, as Mailman does: that is the list's doing too.
        message.reply_to = mailboxes("list@x.example A@x.example");
        assert_eq!(answer(&message, Reply), "a@x.example | ");
        assert_eq!(answer(&message, ReplyAll), "a@x.example list@x.example | ");
        // Reply-To names somebody else too: that is meant.
        message.reply_to = mailboxes("list@x.example desk@x.example");
        assert_eq!(answer(&message, Reply), "list@x.example desk@x.example | ");
        message.list_post = Some(mailbox("nothing"));
        assert_eq!(answer(&message, Reply), "list@x.example desk@x.example | ");
    }

    #[test]
    fn an_answer_to_a_contact_form_goes_to_who_filled_it_in() {
        let mut message = original("me@example.com", "me@example.com", "team@example.com");
        message.reply_to = mailboxes("customer@x.example");
        assert_eq!(answer(&message, Reply), "customer@x.example | ");
        assert_eq!(
            answer(&message, ReplyAll),
            "customer@x.example | team@example.com"
        );
        // An own message that came back from a list that wants the answers.
        let mut message = original("me@example.com", "list@x.example b@x.example", "");
        message.reply_to = mailboxes("list@x.example me@example.com");
        message.list_post = Some(mailbox("list@x.example"));
        assert_eq!(answer(&message, Reply), "list@x.example b@x.example | ");
    }

    #[test]
    fn an_answer_to_an_own_message_goes_to_its_recipients() {
        let mut message = original(
            "alias@example.com",
            "a@x.example me@example.com",
            "c@x.example",
        );
        assert_eq!(answer(&message, Reply), "a@x.example | ");
        assert_eq!(answer(&message, ReplyAll), "a@x.example | c@x.example");
        message.to.clear();
        assert_eq!(answer(&message, Reply), "c@x.example | ");
        message.cc.clear();
        assert_eq!(answer(&message, ReplyAll), "alias@example.com | ");
    }

    #[test]
    fn who_cannot_be_written_to_is_not_dropped() {
        let message = original("/o=Example/cn=a", "me@example.com", "bad");
        assert_eq!(answer(&message, ReplyAll), "/o=Example/cn=a | bad");
        let mut nobody = original("", "", "");
        assert_eq!(answer(&nobody, Reply), " | ");
        nobody.from = None;
        nobody.sender = Some(mailbox("s@x.example"));
        assert_eq!(answer(&nobody, Reply), "s@x.example | ");
    }

    #[test]
    fn an_answer_is_from_the_address_that_was_written_to() {
        let from = |message: &Original<'_>| message.answer_from(&own()).address().to_string();
        let mut message = original(
            "a@x.example",
            "b@x.example Alias@example.com",
            "me@example.com",
        );
        assert_eq!(from(&message), "alias@example.com");
        message.to.clear();
        assert_eq!(from(&message), "me@example.com");
        message.cc.clear();
        assert_eq!(from(&message), "me@example.com");
        assert_eq!(
            from(&original("alias@example.com", "", "")),
            "alias@example.com"
        );
    }

    #[test]
    fn a_subject_has_one_marker() {
        let mut message = original("a@x.example", "", "");
        for (subject, reply, forward) in [
            ("Plans", "Re: Plans", "Fw: Plans"),
            ("RE: Fwd: Plans", "Re: Plans", "Fw: Plans"),
            ("AW: Pläne", "Re: Pläne", "Fw: Pläne"),
            ("Note: re: x", "Re: Note: re: x", "Fw: Note: re: x"),
            ("", "Re:", "Fw:"),
        ] {
            message.subject = Subject::new(subject);
            assert_eq!(message.answer_subject(ReplyAll).as_str(), reply);
            assert_eq!(message.answer_subject(Forward).as_str(), forward);
        }
    }

    #[test]
    fn debug_output_holds_no_text() {
        let shown = format!(
            "{:?}{:?}",
            OriginalBody::Html("secret"),
            OriginalBody::Text("secret")
        );
        assert_eq!(shown, "Html(6 bytes)Text(6 bytes)");
    }
}
