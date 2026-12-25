//! Gmail with its labels: a message is in All Mail, in Spam or in the bin, once, and every other folder is a label and shows the messages
//! that have it. What a real mailbox does beyond that, and nobody wrote down, is seen in the live run.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::{ALL_MAIL, Fake, Folder, Mail, State, Token, mail, split};

/// What Gmail says it can do, as far as it matters here.
pub const LABELLED: &str = "IMAP4rev1 SASL-IR AUTH=PLAIN UNSELECT IDLE NAMESPACE UIDPLUS ENABLE MOVE CONDSTORE ESEARCH LIST-EXTENDED \
                            LIST-STATUS LITERAL- SPECIAL-USE X-GM-EXT-1";
pub const SPAM: &str = "[Gmail]/Spam";
pub const BIN: &str = "[Gmail]/Trash";
pub const SENT: &str = "[Gmail]/Sent Mail";
pub const DRAFTS: &str = "[Gmail]/Drafts";

/// Whether it holds messages that have no other folder.
pub fn is_aside(name: &str) -> bool {
    [SPAM, BIN, "Trash"].contains(&name)
}

/// The words of a list of labels, unquoted.
pub fn words(labels: &str) -> BTreeSet<String> {
    let mut tokens: Vec<Token> = Vec::new();
    split(labels.as_bytes(), &mut tokens, &mut 0);
    tokens.iter().map(Token::text).collect()
}

/// The list as Gmail writes it: its own in quotation marks, too.
fn written(words: &BTreeSet<String>) -> String {
    let escaped = |word: &String| word.replace('\\', "\\\\").replace('"', "\\\"");
    let quoted = |word: &String| format!("\"{}\"", escaped(word));
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// The label a folder is. `None` where it is none.
fn label_of(name: &str, folder: &Folder) -> Option<String> {
    if name == ALL_MAIL || is_aside(name) || folder.attributes.contains("oselect") {
        return None;
    }
    match folder.attributes.as_str() {
        "\\Sent" => Some("\\Sent".to_owned()),
        "\\Drafts" => Some("\\Draft".to_owned()),
        "\\Important" => Some("\\Important".to_owned()),
        "\\Flagged" => None,
        _ if name == "INBOX" => Some("\\Inbox".to_owned()),
        _ => Some(name.to_owned()),
    }
}

impl State {
    /// The message with this number in one of the three folders.
    pub fn held(&mut self, id: u64) -> Option<(&str, &mut Mail)> {
        let is = |mail: &Mail| mail.gmail.is_some_and(|(own, _)| own == id);
        let (name, at) = [ALL_MAIL, SPAM, BIN].into_iter().find_map(|name| {
            let at = self.folders.get(name)?.mails.iter().position(is)?;
            Some((name, at))
        })?;
        Some((name, &mut self.folders.get_mut(name)?.mails[at]))
    }

    /// Gives a message a label or takes it off, as somebody at Gmail's page does.
    pub fn relabel(&mut self, id: u64, label: &str, set: bool) {
        let quiet = self.quiet_labels;
        let Some((name, held)) = self.held(id) else {
            return;
        };
        let name = name.to_owned();
        let mut labels = words(&held.labels);
        let changed = if set {
            labels.insert(label.to_owned())
        } else {
            labels.remove(label)
        };
        held.labels = written(&labels);
        let uid = held.uid;
        if changed && !quiet {
            self.folders.get_mut(&name).unwrap().touch(uid);
        }
        if set && !label.starts_with('\\') {
            self.folders
                .entry(label.to_owned())
                .or_insert_with(|| Folder::new(""));
        }
        self.settle();
    }

    /// A label is no more: every message keeps the others.
    pub fn forget_label(&mut self, name: &str) {
        let has = |mail: &&Mail| words(&mail.labels).contains(name);
        let mails = self.folders.values().flat_map(|folder| &folder.mails);
        let ids: BTreeSet<u64> = mails
            .filter(has)
            .filter_map(|mail| Some(mail.gmail?.0))
            .collect();
        for id in ids {
            self.relabel(id, name, false);
        }
    }

    /// Sets a flag of a message, which is the same in every folder that shows it.
    pub fn flag_at_gmail(&mut self, id: u64, flag: &str, set: bool) {
        for folder in self.folders.values_mut() {
            let uid = folder.uid_at_gmail(id);
            if let Some(uid) = uid {
                folder.flag(uid, flag, set);
            }
        }
    }

    /// Puts it into another folder as `MOVE` does. Its number there.
    pub fn move_at_gmail(&mut self, id: u64, from: &str, to: &str) -> u32 {
        let label = |state: &Self, name: &str| label_of(name, &state.folders[name]);
        let (off, on) = (label(self, from), label(self, to));
        let (holder, held) = self.held(id).unwrap();
        let (holder, mut taken) = (holder.to_owned(), held.clone());
        let mut labels = words(&taken.labels);
        if let Some(off) = off {
            labels.remove(&off);
        }
        labels.extend(on);
        if is_aside(to) {
            labels.remove("\\Inbox");
        }
        taken.labels = written(&labels);
        taken.flags.remove("\\Deleted");
        let target = if is_aside(to) { to } else { ALL_MAIL };
        if holder == target {
            let folder = self.folders.get_mut(target).unwrap();
            let uid = folder.uid_at_gmail(id).unwrap();
            let own = folder.mails.iter_mut().find(|mail| mail.uid == uid);
            own.unwrap().labels = taken.labels;
            folder.touch(uid);
        } else {
            let folder = self.folders.get_mut(&holder).unwrap();
            folder.remove(taken.uid);
            self.folders.get_mut(target).unwrap().take_in(&taken);
        }
        self.settle();
        self.folders[to].uid_at_gmail(id).unwrap()
    }

    /// Has every folder that is a label show what has it, with the flags it has.
    pub fn settle(&mut self) {
        if !self.labelled {
            return;
        }
        let all = self.folders[ALL_MAIL].mails.clone();
        for (name, folder) in &mut self.folders {
            let Some(label) = label_of(name, folder) else {
                continue;
            };
            let there: Vec<&Mail> = all
                .iter()
                .filter(|mail| words(&mail.labels).contains(&label))
                .collect();
            for uid in folder.uids() {
                let own = folder.mails.iter().find(|mail| mail.uid == uid).unwrap();
                if !there.iter().any(|mail| mail.gmail == own.gmail) {
                    folder.remove(uid);
                }
            }
            for mail in there {
                match folder.mails.iter_mut().find(|own| own.gmail == mail.gmail) {
                    Some(own) => own.labels.clone_from(&mail.labels),
                    None => folder.take_in(mail),
                }
            }
        }
    }

    /// The labels a message shows in an open folder: all but that of the folder.
    pub fn shown_labels(&self, open: &str, mail: &Mail) -> String {
        let own = self.folders.get(open).and_then(|at| label_of(open, at));
        let Some(own) = own.filter(|_| self.labelled) else {
            return mail.labels.clone();
        };
        let mut labels = words(&mail.labels);
        labels.remove(&own);
        written(&labels)
    }

    /// Whether it is this label by which a new message in `folder` is there.
    pub fn label_appended(&mut self, folder: &str, uid: u32) {
        let own = self.folders[folder].mails.iter().find(|one| one.uid == uid);
        let own = own.unwrap().clone();
        let label = label_of(folder, &self.folders[folder]);
        let Some((_, held)) = self.held(own.gmail.unwrap().0) else {
            return;
        };
        held.flags.clone_from(&own.flags);
        held.received.clone_from(&own.received);
        if let Some(label) = label {
            let mut labels = words(&held.labels);
            labels.insert(label);
            held.labels = written(&labels);
        }
        self.settle();
    }
}

impl Folder {
    fn touch(&mut self, uid: u32) {
        self.modseq += 1;
        let modseq = self.modseq;
        if let Some(mail) = self.mails.iter_mut().find(|mail| mail.uid == uid) {
            mail.modseq = modseq;
        }
    }

    pub fn uid_at_gmail(&self, id: u64) -> Option<u32> {
        let is = |mail: &&Mail| mail.gmail.is_some_and(|(own, _)| own == id);
        self.mails.iter().find(is).map(|mail| mail.uid)
    }

    /// Adds a message of another folder with everything it has.
    fn take_in(&mut self, mail: &Mail) {
        let uid = self.add(&mail.raw);
        let own = self.mails.last_mut().unwrap();
        *own = Mail {
            uid,
            modseq: own.modseq,
            ..mail.clone()
        };
    }
}

impl Fake {
    /// Gmail as the user sees it: labels are folders, and messages have one, several or none.
    pub fn labelled() -> Self {
        let fake = Self::new(LABELLED);
        {
            let mut state = fake.state();
            state.labelled = true;
            state.folders = [
                ("INBOX", ""),
                ("Travel", ""),
                ("Travel/K&APY-ln", ""),
                ("Work", "\\Noselect"),
                ("Work/Plans", ""),
                ("[Gmail]", "\\Noselect"),
                (ALL_MAIL, "\\All"),
                (DRAFTS, "\\Drafts"),
                ("[Gmail]/Important", "\\Important"),
                (SENT, "\\Sent"),
                (SPAM, "\\Junk"),
                ("[Gmail]/Starred", "\\Flagged"),
                (BIN, "\\Trash"),
            ]
            .map(|(name, attributes)| (name.to_owned(), Folder::new(attributes)))
            .into();
        }
        fake
    }

    /// A mail that came in, with these labels; its number in the folder it is in (`ALL_MAIL`, `SPAM` or `BIN`). Its number at Gmail is `id`,
    /// and its conversation has that and a thousand.
    pub fn deliver(&self, holder: &str, id: u32, labels: &[&str]) -> u32 {
        let numbers = (u64::from(id), 1_000 + u64::from(id));
        self.put_in(holder, &mail(id), numbers, labels)
    }

    /// The same for any mail, with its number at Gmail and that of its conversation.
    pub fn put_in(&self, holder: &str, raw: &[u8], numbers: (u64, u64), labels: &[&str]) -> u32 {
        let mut state = self.state();
        let folder = state.folders.get_mut(holder).unwrap();
        let uid = folder.add(raw);
        let own = folder.mails.last_mut().unwrap();
        own.gmail = Some(numbers);
        own.labels = written(&labels.iter().map(ToString::to_string).collect());
        state.settle();
        uid
    }

    /// Every message is gone from All Mail, and so from everywhere it was shown.
    pub fn empty_all_mail(&self) {
        let mut state = self.state();
        let all = state.folders.get_mut(ALL_MAIL).unwrap();
        for uid in all.uids() {
            all.remove(uid);
        }
        state.settle();
    }

    /// Where a message is and what it has, for a test to compare: its folder, and its labels.
    pub fn whereabouts(&self, id: u32) -> Option<(String, Vec<String>)> {
        let mut state = self.state();
        let (name, held) = state.held(u64::from(id))?;
        Some((name.to_owned(), words(&held.labels).into_iter().collect()))
    }

    /// How many messages there are at all, each counted once.
    pub fn count_at_gmail(&self) -> usize {
        let state = self.state();
        let count = |name: &str| state.folders[name].mails.len();
        count(ALL_MAIL) + count(SPAM) + count(BIN)
    }
}

/// What `STORE` says of a message after a change of its labels.
pub(super) fn shown(place: usize, uid: u32, labels: &str) -> String {
    let mut said = String::new();
    write!(
        said,
        "* {place} FETCH (UID {uid} X-GM-LABELS ({labels}))\r\n"
    )
    .unwrap();
    said
}
