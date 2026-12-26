//! A provider of mail with an outgoing server (SMTP) and a mailbox behind it (IMAP), as a [`World`]: one [`PostOffice`] for each
//! account, and [`super::wire`] in front of each, where whatever goes wrong or happens elsewhere happens at the moment a story names.
//!
//! - A message is known by its `Message-ID`, never by its words, and everything an outgoing server took is counted.
//! - Every version of a draft is another message there. What my-mail took away is remembered as gone.
//! - With `IS_MIXED` the second account is at Microsoft: a draft can move between servers of both kinds.
//! - What the post office can do besides ([`Office::post`]) is for tests that name it: a trouble at any step of a sending, a connection
//!   that ends after any byte, copies in Sent that come at once, late or never, a search that is behind, a stranger's twin.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_imap::{CredentialProblem, CredentialUnavailable, Credentials, ImapServer, Pipes};
use my_mail_mime::{Disposition, Mime, Part};
use my_mail_model::{
    AccountId, Capabilities, ConfirmedFolders, DavServers, DeltaCursor, DisplayName, Encryption,
    FolderRole, MailAccess, MailServer, MailServers, MessageId, NewAccess, NewAccount, Origin,
    Permissions, ServerId,
};
use my_mail_net::{Credential, TlsClient};
use my_mail_provider::Roles;
use my_mail_provider::imap::{AnyCredentials, ImapMailbox};
use my_mail_provider::post::Post;
use my_mail_store::{DraftFile, DraftRow, FolderChange, FolderPage, Store};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::desk::theirs_in;
use super::post_office::imap::{EVERYTHING, Folder, PASSWORD, Parts, Passwords, USER};
use super::post_office::{By, Keeps, PostOffice, Taken};
use super::support::{Act, Attached, Bench, Gate, Graph, Mail, Record, Tokens};
use super::wire::{self, Asked, Fate, Listener, Spot};
use super::world::{Moment, World, Wrong};
use crate::accounts::tokens::Reached;

/// The folders my-mail has to do with when it writes, as the post office calls them.
pub(super) const DRAFTS: &str = "Drafts";
pub(super) const SENT: &str = "Sent";
const TRASH: &str = "Trash";
/// A little less than the tests' `late_patience`, which my-mail counts from a moment before the request.
const NEARLY_GIVEN_UP: Duration = Duration::from_millis(300);
pub(super) const INBOX: &str = "INBOX";

/// What happens at a moment that comes.
#[derive(Debug, Clone)]
enum Happening {
    Goes(Fate),
    Act {
        is_after: bool,
        act: Act,
        word: String,
    },
    Hold {
        is_after: bool,
        gate: Arc<Gate>,
    },
}

struct Rule {
    spot: Spot,
    /// How many such moments pass before.
    skip: usize,
    what: Happening,
}

/// What takes long.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Slow {
    At(Spot),
    /// Whatever is about this draft.
    Draft(usize, u32),
}

/// What another device did that my-mail has not looked at since.
struct Unseen {
    side: usize,
    word: String,
    /// The message that was sent by it.
    sent: Option<String>,
}

/// What is planned and what happened, at all servers.
#[derive(Default)]
struct Book {
    rules: Vec<Rule>,
    /// Once there was the first, the next of the second goes wrong.
    after: Option<(Spot, Spot, Fate)>,
    slow: Option<(Slow, Duration)>,
    log: Vec<String>,
    record: Record,
    /// How much of what each outgoing server took is in the record, and of what the other provider has.
    taken: [usize; 2],
    others: (usize, usize),
    /// The `Message-ID`s of what my-mail put into a mailbox.
    ours: BTreeSet<String>,
    /// The ones whose copy came into Sent after nobody waited for it any more.
    late_copies: BTreeSet<String>,
    /// The drafts that were asked for and arrive later, with when that was, and those that came when nobody waited for them any more
    /// (`late_patience`): they stay, as nobody knows of them.
    on_their_way: BTreeMap<String, Instant>,
    late_drafts: BTreeSet<String>,
    /// The last copy my-mail put into Sent, at each side.
    last_copies: BTreeMap<usize, String>,
    /// The drafts as they were at the last look, and the ones another device took away since.
    drafts: BTreeMap<String, Mail>,
    taken_elsewhere: BTreeSet<String>,
    gone: Vec<Mail>,
    unseen: Vec<Unseen>,
    /// What another device sent, at which server and at which line of the log: a mail that was just going could not know of it.
    crossed: Vec<(usize, usize, String)>,
    /// The drafts others made of one whose upload had no answer. By its name alone nobody can say whose it is.
    of_unheard: BTreeSet<String>,
    /// Those of them that others sent: the side, how many had gone by then, and the sent message.
    strays: Vec<(usize, usize, String)>,
}

/// The servers of one account, and the way to them.
struct Side {
    post: PostOffice,
    /// What an `ImapMailbox` calls the folders, and the store's changes that say so.
    tokens: BTreeMap<String, ServerId>,
    folders: Vec<FolderChange>,
    tls: TlsClient,
    /// Where my-mail sends to.
    outlet: u16,
    accepting: JoinHandle<()>,
}

impl Drop for Side {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

struct Inner {
    sides: Vec<Side>,
    /// The other provider, where the second account is with `IS_MIXED`.
    graph: Option<Graph>,
    book: Mutex<Book>,
    /// How many commands came, and how often everything was made well.
    time: watch::Sender<(usize, usize)>,
}

/// The provider. Cheap to clone; every clone is the same one.
pub(super) struct Office<const IS_MIXED: bool>(Arc<Inner>);

impl<const IS_MIXED: bool> Clone for Office<IS_MIXED> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// What an account there signs in with: as fast and as well as a test says of its tokens.
struct Keys(Tokens, Passwords);

impl Credentials for Keys {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        let wait = *self.0.wait.lock().unwrap();
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        if self.0.problem.lock().unwrap().is_some() {
            return Err(CredentialUnavailable::new(CredentialProblem::Other, None));
        }
        self.1.credential().await
    }

    async fn refused(&self, given: &Credential) -> bool {
        *self.0.refused.lock().unwrap() += 1;
        self.1.refused(given).await
    }
}

/// Hears one conversation. It does not keep the servers alive.
#[derive(Clone)]
struct Ear {
    inner: Weak<Inner>,
    side: usize,
}

// ----- Messages -----

fn text_of(part: &Part<'_>) -> String {
    part.text().map(|text| text.text).unwrap_or_default()
}

/// A `Message-ID` without its brackets.
fn bare(id: &str) -> String {
    id.trim_matches(['<', '>']).to_owned()
}

/// A message as its bytes say it. Its id, and where it is, the caller knows.
pub(super) fn read(raw: &[u8]) -> Mail {
    let mime = Mime::read(raw.to_vec()).unwrap();
    let view = mime.message();
    let addresses = |all: my_mail_mime::Addresses| -> Vec<String> {
        let all = all
            .mailboxes
            .iter()
            .map(|one| one.address.as_str().to_owned());
        all.collect()
    };
    let mut mail = Mail {
        subject: view.subject().as_str().to_owned(),
        to: addresses(view.to()),
        cc: addresses(view.cc()),
        bcc: addresses(view.bcc()),
        internet_id: view.message_id().map(|id| bare(id.as_str())),
        raw: Some(raw.to_vec()),
        answers: view.in_reply_to().first().map(|id| bare(id.as_str())),
        ..Mail::default()
    };
    let (mut html, mut text) = (None, None);
    for part in view.parts().filter(|part| !part.is_multipart()) {
        let kind = part.media_type();
        let is_file =
            part.disposition() == Some(Disposition::Attachment) || part.content_id().is_some();
        match kind.as_str() {
            "text/html" if !is_file && html.is_none() => html = Some(text_of(&part)),
            "text/plain" if !is_file && text.is_none() => text = Some(text_of(&part)),
            _ => mail.files.push(Attached {
                id: part.path().map(ToString::to_string).unwrap_or_default(),
                name: part.file_name().as_str().to_owned(),
                content_id: part.content_id(),
                bytes: part.decode(),
            }),
        }
    }
    mail.html = html.or(text).unwrap_or_default();
    mail
}

/// A message as another program writes it: nothing here is my-mail's own writer.
pub(super) fn written(mail: &Mail) -> Vec<u8> {
    let encoded = |bytes: &[u8]| -> String {
        let all = BASE64_STANDARD.encode(bytes);
        let lines = all.as_bytes().chunks(76);
        lines.fold(String::new(), |mut text, line| {
            text.push_str(std::str::from_utf8(line).unwrap());
            text.push_str("\r\n");
            text
        })
    };
    let mut text = format!("From: Ann <{USER}>\r\nDate: Thu, 24 Dec 2026 08:00:00 +0000\r\n");
    for (name, all) in [("To", &mail.to), ("Cc", &mail.cc), ("Bcc", &mail.bcc)] {
        if !all.is_empty() {
            write!(text, "{name}: {}\r\n", all.join(",\r\n ")).unwrap();
        }
    }
    write!(text, "Subject: {}\r\n", mail.subject).unwrap();
    if let Some(id) = &mail.internet_id {
        write!(text, "Message-ID: <{id}>\r\n").unwrap();
    }
    if let Some(id) = &mail.answers {
        write!(text, "In-Reply-To: <{id}>\r\n").unwrap();
    }
    text.push_str("MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"next\"\r\n\r\n");
    write!(
        text,
        "--next\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
        encoded(mail.html.as_bytes())
    )
    .unwrap();
    for file in &mail.files {
        let id = file.content_id.as_ref();
        let id = id.map(|id| format!("Content-ID: <{id}>\r\n"));
        write!(
            text,
            "--next\r\nContent-Type: application/octet-stream\r\n{}\
             Content-Disposition: attachment; filename=\"{}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
            id.unwrap_or_default(),
            file.name,
            encoded(&file.bytes)
        )
        .unwrap();
    }
    text.push_str("--next--\r\n");
    text.into_bytes()
}

/// What the mailbox says of the parts of a message, as RFC 3501 has it.
fn described(raw: &[u8]) -> Parts {
    fn quoted(word: Option<&str>) -> String {
        word.map_or_else(|| "NIL".to_owned(), |word| format!("\"{word}\""))
    }
    fn structure(part: &Part<'_>, sections: &mut BTreeMap<String, Vec<u8>>) -> String {
        let kind = part.media_type();
        let (kind, sub) = kind.as_str().split_once('/').unwrap();
        if part.is_multipart() {
            let children: String = part
                .children()
                .map(|child| structure(&child, sections))
                .collect();
            return format!("({children} \"{sub}\" NIL NIL NIL NIL)");
        }
        let body = part.raw_body().to_vec();
        let given = ["charset", "name"].map(|name| {
            let value = part.parameter(name);
            value.map(|value| format!("\"{name}\" \"{value}\""))
        });
        let given: Vec<String> = given.into_iter().flatten().collect();
        let given = if given.is_empty() {
            "NIL".to_owned()
        } else {
            format!("({})", given.join(" "))
        };
        let view = part.raw_header();
        let header = String::from_utf8_lossy(view).to_ascii_lowercase();
        let encoding = header
            .lines()
            .find_map(|line| line.strip_prefix("content-transfer-encoding:"))
            .map_or("7bit", str::trim)
            .to_owned();
        let lines = if kind == "text" {
            format!(" {}", body.split(|byte| *byte == b'\n').count() - 1)
        } else {
            String::new()
        };
        let id = part.content_id().map(|id| format!("<{id}>"));
        let disposition = match part.disposition() {
            None => "NIL".to_owned(),
            Some(how) => {
                let how = if how == Disposition::Attachment {
                    "attachment"
                } else {
                    "inline"
                };
                format!(
                    "(\"{how}\" (\"filename\" \"{}\"))",
                    part.file_name().as_str()
                )
            }
        };
        let said = format!(
            "(\"{kind}\" \"{sub}\" {given} {} NIL \"{encoding}\" {}{lines} NIL {disposition} NIL NIL)",
            quoted(id.as_deref()),
            body.len()
        );
        let name = part.path().map(ToString::to_string).unwrap_or_default();
        sections.insert(name.clone(), body);
        sections.insert(format!("{name}.MIME"), view.to_vec());
        said
    }
    let mime = Mime::read(raw.to_vec()).unwrap();
    let mut sections = BTreeMap::new();
    let root = mime.parts().next().unwrap();
    let structure = structure(&root, &mut sections);
    Parts {
        structure,
        sections,
    }
}

// ----- What happens -----

/// Says of each message in it what its parts are: the post office does not look into one by itself.
fn describe(folder: &mut Folder) {
    for mail in folder.mails.iter_mut().filter(|mail| mail.parts.is_none()) {
        mail.parts = Some(described(&mail.raw));
    }
}

fn spots(what: Moment) -> Option<Spot> {
    Some(match what {
        Moment::Write => Spot::Write,
        Moment::Make => Spot::Make,
        Moment::Send => Spot::End,
        Moment::Bin => Spot::Bin,
        Moment::Look => Spot::Look,
        Moment::Copy => Spot::Copy,
        // A draft goes with its files or not at all.
        Moment::Files | Moment::Upload | Moment::TakeOut => return None,
    })
}

fn fate(spot: Spot, how: Wrong) -> Fate {
    let is_sending = spot == Spot::End;
    match how {
        Wrong::Lost => Fate::Lost,
        Wrong::NotDone => Fate::NotDone,
        Wrong::Late => Fate::Late,
        Wrong::Busy if is_sending => Fate::Refused("451 4.3.2 too much at once"),
        Wrong::Conflict if is_sending => Fate::Refused("450 4.2.1 something else goes on"),
        Wrong::Refused if is_sending => Fate::Refused("554 5.7.1 not this"),
        Wrong::Busy => Fate::Refused("[UNAVAILABLE] too much at once"),
        Wrong::Conflict => Fate::Refused("[INUSE] something else changes it"),
        Wrong::Refused => Fate::Refused("[NOPERM] not this"),
    }
}

impl Inner {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap()
    }

    /// The messages of a folder, as [`Mail`]s.
    fn folder(&self, side: usize, name: &str) -> Vec<Mail> {
        let at = &self.sides[side];
        let (validity, mails) = at
            .post
            .imap
            .folder(name, |folder| (folder.validity, folder.mails.clone()));
        let token = &at.tokens[name];
        let owner = u8::try_from(side + 1).unwrap();
        mails
            .into_iter()
            .map(|mail| Mail {
                id: format!("{}.{validity}.{}", token.as_str(), mail.uid),
                is_draft: name == DRAFTS,
                is_deleted: name == TRASH || mail.flags.contains("\\Deleted"),
                owner,
                ..read(&mail.raw)
            })
            .collect()
    }

    /// Whose draft this is, and its number.
    fn place_of(&self, id: &str) -> Option<(usize, u32)> {
        self.sides.iter().enumerate().find_map(|(side, at)| {
            let rest = id.strip_prefix(at.tokens[DRAFTS].as_str())?;
            let (_, uid) = rest.strip_prefix('.')?.split_once('.')?;
            Some((side, uid.parse().ok()?))
        })
    }

    /// Brings the record up to date: what was taken, and which drafts are gone though no other device took them.
    fn look_around(&self, book: &mut Book) {
        for (side, at) in self.sides.iter().enumerate() {
            let taken = at.post.taken();
            for one in &taken[book.taken[side]..] {
                Self::note_taken(book, side, one);
            }
            book.taken[side] = taken.len();
        }
        if let Some(graph) = &self.graph {
            let (record, asked) = (graph.record(), graph.asked());
            let new = record.went[book.others.0..].iter().cloned();
            book.record.went.extend(new);
            book.log.extend_from_slice(&asked[book.others.1..]);
            book.others = (record.went.len(), asked.len());
        }
        let now: BTreeMap<String, Mail> = (0..self.sides.len())
            .flat_map(|side| self.folder(side, DRAFTS))
            .filter(|mail| !mail.is_deleted)
            .map(|mail| (mail.id.clone(), mail))
            .collect();
        for (id, mail) in std::mem::replace(&mut book.drafts, now) {
            if book.drafts.contains_key(&id) || book.taken_elsewhere.remove(&id) {
                continue;
            }
            book.record.moved.push(id);
            book.gone.push(Mail {
                is_gone: true,
                is_deleted: true,
                ..mail
            });
        }
    }

    fn note_taken(book: &mut Book, side: usize, taken: &Taken) {
        let is_ours = taken.by == By::Us;
        let mut mail = read(&taken.message);
        mail.id = format!("taken-{}", book.record.went.len());
        mail.owner = u8::try_from(side + 1).unwrap();
        if is_ours {
            // Who is only on the envelope is in Bcc.
            let shown = |one: &&String| !mail.to.contains(one) && !mail.cc.contains(one);
            mail.bcc = taken.to.iter().filter(shown).cloned().collect();
            // What came after the last look cannot be known.
            for unseen in book.unseen.extract_if(.., |one| one.side == side) {
                book.record.excused.push(unseen.word);
                book.record.excused.extend(unseen.sent);
            }
        } else if let Some(unseen) = book.unseen.last_mut() {
            unseen.sent = Some(mail.id.clone());
        }
        book.record.went.push((is_ours, mail));
    }

    /// Another device does something to a draft. Whether it could.
    fn act(&self, book: &mut Book, (side, uid): (usize, u32), act: Act, word: &str) -> bool {
        self.look_around(book);
        let post = &self.sides[side].post;
        let raw = post.imap.folder(DRAFTS, |drafts| {
            let mail = drafts.mails.iter().find(|mail| mail.uid == uid)?;
            (!mail.flags.contains("\\Deleted")).then(|| mail.raw.clone())
        });
        let Some(raw) = raw else {
            return false;
        };
        let mut mail = read(&raw);
        let alike = mail.files.last().map(|file| file.name.clone());
        if act == Act::Alike && alike.is_none() {
            return false;
        }
        let own_name = format!("{word}.txt");
        let file = |name: String| Attached {
            id: String::new(),
            name,
            content_id: None,
            bytes: own_name.clone().into_bytes(),
        };
        match act {
            Act::Text | Act::TextAndSent => {
                mail.html += &["<p>", word, "</p>"].concat();
            }
            Act::Person => mail.to.push(format!("{word}@example.com")),
            Act::File => mail.files.push(file(own_name.clone())),
            Act::Alike => mail.files.push(file(alike.unwrap())),
            Act::Sent | Act::Deleted => {}
        }
        let old = self.id(side, DRAFTS, uid);
        // Whatever else they made of it before they sent it.
        let was_sent = matches!(act, Act::Sent | Act::TextAndSent);
        let is_unheard = Self::is_unheard(book, side, uid);
        let is_of_unheard = is_unheard || book.of_unheard.contains(&old);
        // The server goes on while we look: it may have gone since.
        let mut new = None;
        let was_there = match act {
            Act::Deleted => post.delete_elsewhere(uid),
            Act::Sent => post.send_elsewhere(uid),
            _ => {
                new = post.edit_elsewhere(uid, &written(&mail));
                new.is_some()
            }
        };
        if !was_there {
            return false;
        }
        // A server says "OK" also when there was nothing left to replace: between the look before that and the command nobody can know.
        let side_name = format!("{}: ", side + 1);
        let last = book.log.iter().rfind(|line| line.starts_with(&side_name));
        let is_being_replaced =
            last.is_some_and(|line| line.contains(&format!("UID REPLACE {uid} ")));
        if let (Some(new), true) = (new, is_being_replaced) {
            book.record.apart.push(self.id(side, DRAFTS, new));
        }
        book.log
            .push(format!("another device: {act:?} {word} in {old}"));
        book.record.acts.push((act, word.to_owned()));
        book.taken_elsewhere.insert(old.clone());
        book.unseen.push(Unseen {
            side,
            word: word.to_owned(),
            sent: None,
        });
        if act == Act::Deleted {
            // Its server keeps nothing of it, unlike others. Whoever deletes it knows what is in it.
            book.gone.push(Mail {
                id: old,
                is_gone: true,
                is_deleted: true,
                ..mail
            });
        } else if let Some(new) = new {
            if book.record.apart.contains(&old) {
                book.record.apart.push(self.id(side, DRAFTS, new));
            }
            if is_of_unheard {
                book.of_unheard.insert(self.id(side, DRAFTS, new));
            }
            if act == Act::TextAndSent {
                assert!(post.send_elsewhere(new));
            }
        }
        self.look_around(book);
        if was_sent && let Some((_, mail)) = book.record.went.last() {
            let id = mail.id.clone();
            if is_unheard {
                book.record.excused.push(id);
            } else {
                if is_of_unheard {
                    book.strays.push((side, book.record.went.len(), id.clone()));
                }
                book.crossed.push((side, book.log.len(), id));
            }
        }
        true
    }

    /// Whether the mail that was just being handed over at this line of the log arrived in the same attempt. Its draft was looked at right
    /// before, and is not again; another attempt has to look again.
    fn went_on(log: &[String], side: usize, at: usize) -> bool {
        let side = format!("{}: ", side + 1);
        let steps = ["EHLO", "(the end of a message)", "QUIT", "RSET"];
        let is_step = |line: &&String| {
            line.starts_with(&side) && steps.iter().any(|step| line.contains(step))
        };
        let last = log[..at].iter().rev().find(is_step);
        let mut after = log[at..].iter().filter(|line| line.starts_with(&side));
        if last.is_some_and(|line| line.contains("(the end of")) {
            // The server had all of it already, and only its answer was on the way. Where that was a no, another attempt begins anew.
            return after
                .find(is_step)
                .is_some_and(|line| !line.contains("EHLO"));
        }
        let had_begun = last.is_some_and(|line| line.contains("EHLO"));
        let next = after.find(|line| line.contains("EHLO") || line.contains("(the end of"));
        had_begun && next.is_some_and(|line| !line.contains("EHLO"))
    }

    /// Whether my-mail never heard that this message is there: its upload had no answer, and nobody can know then that somebody else sent
    /// it. What the server took it has asked for by its number.
    fn is_unheard(book: &Book, side: usize, uid: u32) -> bool {
        let side = format!("{}: ", side + 1);
        let lines = book.log.iter().rev().filter(|line| line.starts_with(&side));
        let mut lines = lines.take_while(|line| {
            !line.contains("APPEND \"Drafts\"") && !line.contains("UID REPLACE")
        });
        !lines.any(|line| line.contains(&format!("UID FETCH {uid} (")))
    }

    fn id(&self, side: usize, folder: &str, uid: u32) -> String {
        let at = &self.sides[side];
        let validity = at.post.imap.folder(folder, |folder| folder.validity);
        format!("{}.{validity}.{uid}", at.tokens[folder].as_str())
    }

    /// The draft a command is about: the one it names, the one of the mail it carries, or the last one there.
    fn draft_of(&self, side: usize, asked: &Asked) -> Option<u32> {
        let drafts = &self.sides[side].post.imap;
        let known = asked
            .uid
            .filter(|_| asked.folder.as_deref() == Some(DRAFTS));
        let subject = (!asked.message.is_empty()).then(|| read(&asked.message).subject);
        drafts.folder(DRAFTS, |drafts| {
            let there = |uid: &u32| drafts.mails.iter().any(|mail| mail.uid == *uid);
            known.filter(there).or_else(|| {
                let mut newest = drafts.mails.iter().rev();
                let of_it = newest.find(|mail| Some(read(&mail.raw).subject) == subject);
                of_it.or(drafts.mails.last()).map(|mail| mail.uid)
            })
        })
    }

    /// What was planned for this moment. What is only once is taken out of the plan.
    fn due(&self, book: &mut Book, side: usize, asked: &Asked, is_after: bool) -> Due {
        let mut due = Due::default();
        let mut has_acted = false;
        let mut stays = Vec::new();
        for mut rule in std::mem::take(&mut book.rules) {
            let is_now = match &rule.what {
                Happening::Goes(_) => !is_after && due.fate.is_none(),
                Happening::Act { is_after: when, .. } => *when == is_after && !has_acted,
                Happening::Hold { is_after: when, .. } => *when == is_after,
            };
            if rule.spot != asked.spot || !is_now {
                stays.push(rule);
                continue;
            }
            if rule.skip > 0 {
                rule.skip -= 1;
                stays.push(rule);
                continue;
            }
            match &rule.what {
                Happening::Goes(fate) => due.fate = Some(fate.clone()),
                Happening::Hold { gate, .. } => due.holds.push(Arc::clone(gate)),
                Happening::Act { .. } => {
                    // The next one may be about a draft.
                    if self.draft_of(side, asked).is_none() {
                        stays.push(rule);
                        continue;
                    }
                    has_acted = true;
                    due.act = Some(rule);
                }
            }
        }
        book.rules = stays;
        due
    }

    /// `is_after`: the server has done it; `is_unheard`: and it had no answer.
    fn do_act(
        &self,
        side: usize,
        asked: &Asked,
        rule: Option<Rule>,
        (is_after, is_unheard): (bool, bool),
    ) {
        let mut book = self.book();
        if let Some(Rule {
            what: Happening::Act { act, word, .. },
            ..
        }) = rule
            && let Some(uid) = self.draft_of(side, asked)
        {
            let is_done = self.act(&mut book, (side, uid), act, &word);
            let is_another = is_done && !matches!(act, Act::Sent | Act::Deleted);
            if is_another && !is_after && asked.line.contains("UID REPLACE") {
                // Between the last look and the request: the server replaces nothing, says `OK`, and nobody can know that two are there.
                let new = self.folder(side, DRAFTS).last().map(|mail| mail.id.clone());
                book.record.apart.extend(new);
            }
            let was_sent = matches!(act, Act::Sent | Act::TextAndSent);
            if is_done && was_sent && is_unheard && asked.spot == Spot::Bin {
                // my-mail asked for this draft to be deleted and heard nothing. It is gone, and nobody can know by whom.
                let id = book.record.went.last().map(|(_, mail)| mail.id.clone());
                book.record.excused.extend(id);
            }
        }
    }
}

/// What happens at one moment.
#[derive(Default)]
struct Due {
    fate: Option<Fate>,
    holds: Vec<Arc<Gate>>,
    act: Option<Rule>,
}

impl Listener for Ear {
    fn spot(&self, command: &str, folder: Option<&str>) -> Spot {
        let mut words = command.split(' ').skip(1);
        let mut name = words.next().unwrap_or_default();
        if name == "UID" {
            name = words.next().unwrap_or_default();
        }
        let is_draft = folder == Some(DRAFTS);
        match name {
            "APPEND" | "REPLACE" if folder == Some(SENT) => Spot::Copy,
            "REPLACE" if is_draft => Spot::Write,
            "APPEND" if is_draft => {
                let Some(inner) = self.inner.upgrade() else {
                    return Spot::Other;
                };
                let ours = inner.book().ours.clone();
                let drafts = inner.folder(self.side, DRAFTS);
                let is_ours = |mail: &Mail| {
                    mail.internet_id
                        .as_ref()
                        .is_some_and(|id| ours.contains(id))
                };
                if drafts.iter().any(is_ours) {
                    Spot::Write
                } else {
                    Spot::Make
                }
            }
            "MOVE" | "EXPUNGE" if is_draft => Spot::Bin,
            "STORE" if is_draft && command.contains("+FLAGS") && command.contains("\\DELETED") => {
                Spot::Bin
            }
            "FETCH" | "SEARCH" => Spot::Look,
            _ => Spot::Other,
        }
    }

    async fn asked(&self, asked: &Asked) -> Fate {
        let (due, wait) = {
            let Some(inner) = self.inner.upgrade() else {
                return Fate::NotDone;
            };
            for name in [INBOX, DRAFTS, SENT, TRASH] {
                inner.sides[self.side].post.imap.folder(name, describe);
            }
            let mut book = inner.book();
            inner.look_around(&mut book);
            book.log.push(format!("{}: {}", self.side + 1, asked.line));
            if matches!(asked.spot, Spot::Make | Spot::Write | Spot::Copy) {
                let id = read(&asked.message).internet_id;
                book.ours.extend(id);
            }
            inner.time.send_modify(|(commands, _)| *commands += 1);
            let wait = book.slow.as_ref().filter(|(what, _)| match what {
                Slow::At(spot) => *spot == asked.spot,
                Slow::Draft(side, uid) => {
                    *side == self.side
                        && asked.folder.as_deref() == Some(DRAFTS)
                        && asked.uid == Some(*uid)
                }
            });
            let wait = wait.map(|(_, wait)| *wait);
            (inner.due(&mut book, self.side, asked, false), wait)
        };
        for gate in &due.holds {
            gate.pass().await;
        }
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
        let Some(inner) = self.inner.upgrade() else {
            return Fate::NotDone;
        };
        inner.do_act(self.side, asked, due.act, (false, false));
        let fate = due.fate.unwrap_or(Fate::Goes);
        let mut book = inner.book();
        if asked.spot == Spot::Copy
            && let Some(id) = read(&asked.message).internet_id
        {
            book.last_copies.insert(self.side, id);
        }
        if asked.spot == Spot::Copy && fate == Fate::Late {
            book.late_copies.extend(read(&asked.message).internet_id);
        }
        if matches!(asked.spot, Spot::Make | Spot::Write)
            && fate == Fate::Late
            && let Some(id) = read(&asked.message).internet_id
        {
            book.on_their_way.insert(id, Instant::now());
        }
        if asked.spot == Spot::Look && asked.folder.as_deref() == Some(DRAFTS) && fate == Fate::Goes
        {
            book.unseen.retain(|one| one.side != self.side);
        }
        fate
    }

    async fn answered(&self, asked: &Asked, is_told: bool) {
        let due = {
            let Some(inner) = self.inner.upgrade() else {
                return;
            };
            let mut book = inner.book();
            inner.look_around(&mut book);
            if matches!(asked.spot, Spot::Make | Spot::Write)
                && let Some(id) = read(&asked.message).internet_id
                && let Some((id, begun)) = book.on_their_way.remove_entry(&id)
                && begun.elapsed() >= NEARLY_GIVEN_UP
            {
                book.late_drafts.insert(id);
            }
            if asked.spot == Spot::End && !is_told {
                book.record.unanswered += 1;
            }
            if let Some((_, spot, fate)) = book.after.take_if(|(first, ..)| *first == asked.spot) {
                // The client may ask a second time by itself.
                let again = || Rule {
                    spot,
                    skip: 0,
                    what: Happening::Goes(fate.clone()),
                };
                book.rules.extend([again(), again()]);
            }
            inner.due(&mut book, self.side, asked, true)
        };
        if let Some(inner) = self.inner.upgrade() {
            inner.do_act(self.side, asked, due.act, (true, !is_told));
        }
        for gate in &due.holds {
            gate.pass().await;
        }
    }

    async fn arrives(&self) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let mut time = inner.time.subscribe();
        drop(inner);
        let (commands, heals) = *time.borrow();
        let is_now = |now: &(usize, usize)| now.0 >= commands + 3 || now.1 > heals;
        // An error is the end of the servers.
        let _ = time.wait_for(is_now).await;
    }
}

// ----- The world -----

impl<const IS_MIXED: bool> Office<IS_MIXED> {
    /// It with such mailboxes (`EVERYTHING`, `BARE` …), and with copies in Sent that come by themselves or not.
    pub(super) async fn with(capabilities: &str, keeps: Keeps) -> (Self, Bench) {
        let bench_at = Bench::new().await;
        let count = if IS_MIXED { 1 } else { 2 };
        let mut parts = Vec::new();
        for _ in 0..count {
            let post = PostOffice::open(capabilities, keeps).await;
            // Little of a long message fits on the way: my-mail is still in the middle of it when the server is.
            let socket = TcpSocket::new_v4().unwrap();
            socket.set_recv_buffer_size(8 * 1024).unwrap();
            socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            parts.push((post, socket.listen(16).unwrap()));
        }
        let tls = TlsClient::load().await.unwrap();
        let mut opened = Vec::new();
        for (post, listener) in parts {
            let keys = AnyCredentials::new(Passwords::new(&[PASSWORD]));
            let mailbox = ImapMailbox::new(post.imap.client_with(keys).await, Capabilities::IMAP);
            let (_, round) = mailbox.folder_round(None).await.unwrap();
            let changes = mailbox.folder_changes(&round, &[], &mut Roles::stored(&[]));
            let folders = changes.unwrap().changes;
            let tokens = [INBOX, DRAFTS, SENT, TRASH].map(|name| {
                let token = folders.iter().find_map(|change| match change {
                    FolderChange::UpsertAt(folder, path) => path
                        .ends_with(&format!(":{name}"))
                        .then(|| folder.server_id.clone()),
                    _ => None,
                });
                (name.to_owned(), token.expect(name))
            });
            opened.push((post, listener, BTreeMap::from(tokens), folders));
        }
        let graph = IS_MIXED.then(|| bench_at.graph.clone());
        let inner = Arc::new_cyclic(|inner: &Weak<Inner>| {
            let sides = opened
                .into_iter()
                .enumerate()
                .map(|(side, (post, listener, tokens, folders))| {
                    let ear = Ear {
                        inner: Weak::clone(inner),
                        side,
                    };
                    let (outlet, target) =
                        (listener.local_addr().unwrap().port(), post.server().port);
                    Side {
                        accepting: tokio::spawn(accept(listener, target, ear)),
                        post,
                        tokens,
                        folders,
                        tls: tls.clone(),
                        outlet,
                    }
                })
                .collect();
            Inner {
                sides,
                graph,
                book: Mutex::default(),
                time: watch::Sender::default(),
            }
        });
        let office = Self(inner);
        let mut bench = bench_at;
        // The account the bench began with is at Microsoft, and nothing was asked of it yet.
        bench.stop().await;
        let account = office.add_account(&bench.store, 1).await;
        office.store_folders(&bench.store, account, 1).await;
        let mailboxes = vec![(account, office.tokens(1))];
        bench.mailboxes.send_replace(mailboxes);
        bench.start();
        (office, bench)
    }

    async fn add_account(&self, store: &Store, owner: u8) -> AccountId {
        let server = |host: &str| {
            let port = 993.try_into().unwrap();
            MailServer::new(host, port, Encryption::Tls, &format!("me{owner}")).unwrap()
        };
        let mail = MailServers::new(
            server("imap.example.org"),
            server("smtp.example.org"),
            Origin::Table,
        );
        let address = if owner == 1 {
            USER.to_owned()
        } else {
            format!("ann{owner}@example.org")
        };
        let new = NewAccount {
            identity: mail.mailbox().into(),
            address: address.parse().unwrap(),
            display_name: DisplayName::new("Test Person"),
            registration: my_mail_model::AppRegistration::MyMail,
            access: NewAccess::Imap {
                mail: Box::new(mail),
                dav: Box::<DavServers>::default(),
            },
            capabilities: Some(Capabilities::of(MailAccess::Imap)),
            permissions: Permissions::default(),
            folders: ConfirmedFolders::default(),
        };
        store.add_account(new).await.unwrap().id
    }

    /// What the account of `owner` signs in with, and where: at the servers behind the wires.
    fn tokens(&self, owner: u8) -> Tokens {
        let side = usize::from(owner) - 1;
        let Some(at) = self.0.sides.get(side) else {
            return Tokens::of(owner);
        };
        let ear = Ear {
            inner: Arc::downgrade(&self.0),
            side,
        };
        let mut server: ImapServer = super::post_office::imap::Fake::server(143);
        server.pipes = Some(Pipes::new(move || {
            let (client, near) = tokio::io::duplex(256 * 1024);
            let (far, behind) = tokio::io::duplex(256 * 1024);
            if let Some(inner) = ear.inner.upgrade() {
                tokio::spawn(inner.sides[side].post.imap.clone().serve(behind));
                tokio::spawn(wire::mailbox(near, far, ear.clone()));
            }
            client
        }));
        let port = 993.try_into().unwrap();
        let kept = |host| MailServer::new(host, port, Encryption::Tls, "me").unwrap();
        let outgoing = my_mail_smtp::Server {
            port: at.outlet,
            ..at.post.server()
        };
        let reached = Reached {
            server,
            tls: at.tls.clone(),
            kept: kept("imap.example.org"),
            outgoing,
            outgoing_kept: kept("smtp.example.org"),
            can: Capabilities::IMAP,
        };
        let paths = at.folders.iter().filter_map(|change| match change {
            FolderChange::UpsertAt(folder, path) => Some((folder.server_id.clone(), path.clone())),
            _ => None,
        });
        Tokens::of(owner).at_server(reached, paths.collect::<HashMap<_, _>>(), |tokens| {
            AnyCredentials::new(Keys(tokens, Passwords::new(&[PASSWORD])))
        })
    }

    /// The outgoing server of `owner`, as my-mail reaches it.
    pub(super) fn outlet(&self, owner: u8) -> Post {
        let side = &self.0.sides[usize::from(owner) - 1];
        let mut server = side.post.server();
        server.port = side.outlet;
        let keys = AnyCredentials::new(Passwords::new(&[PASSWORD]));
        Post::new(side.tls.clone(), server, keys)
    }

    /// What an `ImapMailbox` calls this folder.
    pub(super) fn token(&self, owner: u8, folder: &str) -> ServerId {
        self.0.sides[usize::from(owner) - 1].tokens[folder].clone()
    }

    /// The servers of `owner`, for what only they can do.
    pub(super) fn post(&self, owner: u8) -> &PostOffice {
        &self.0.sides[usize::from(owner) - 1].post
    }

    /// Holds the command that comes to this spot after `skip` others: before it arrives, or before its answer is told.
    pub(super) fn hold(&self, spot: Spot, skip: usize, is_after: bool) -> Arc<Gate> {
        let gate = Arc::<Gate>::default();
        let what = Happening::Hold {
            is_after,
            gate: Arc::clone(&gate),
        };
        self.0.book().rules.push(Rule { spot, skip, what });
        gate
    }

    /// This happens to the next command at such a spot.
    pub(super) fn goes_wrong(&self, spot: Spot, fate: Fate) {
        let what = Happening::Goes(fate);
        let rule = Rule {
            spot,
            skip: 0,
            what,
        };
        self.0.book().rules.push(rule);
    }

    /// Of this message the server has only the beginning, up to the middle of its first part, and says of it what it said before.
    pub(super) fn cut_short(&self, owner: u8, folder: &str, uid: u32) {
        self.post(owner).imap.folder(folder, |folder| {
            describe(folder);
            let mail = folder.mails.iter_mut().find(|mail| mail.uid == uid);
            let mail = mail.unwrap();
            let first = mail.parts.as_mut().unwrap().sections.get_mut("1");
            let first = first.unwrap();
            let mut places = mail.raw.windows(first.len());
            let at = places.position(|bytes| bytes == first).unwrap();
            mail.said_size = Some(mail.raw.len());
            mail.raw.truncate(at + first.len() / 2);
            first.truncate(first.len() / 2);
        });
    }

    async fn store_folders(&self, store: &Store, account: AccountId, owner: u8) {
        let page = FolderPage {
            changes: self.0.sides[usize::from(owner) - 1].folders.clone(),
            cursor: DeltaCursor::Next("folders".parse().unwrap()),
        };
        store.apply_folder_page(account, page).await.unwrap();
    }

    /// What the servers were promised and what the user is: true at the end of every story.
    fn check(&self, is_doubled: bool) {
        let late_copies = self.0.book().late_copies.clone();
        for (number, side) in self.0.sides.iter().enumerate() {
            let copies = self.0.folder(number, SENT);
            let mut in_sent = BTreeSet::new();
            for copy in copies.iter().filter(|copy| !copy.is_deleted) {
                let is_new = in_sent.insert(copy.internet_id.clone());
                // Ours can come after every look, when the server's own is there as well.
                let is_late = copy.internet_id.as_ref();
                let is_late = is_late.is_some_and(|id| late_copies.contains(id));
                assert!(
                    is_new || is_doubled || is_late,
                    "a copy is in Sent twice: {copy:?}"
                );
            }
            let mut names = BTreeSet::new();
            for taken in side.post.taken().iter().filter(|taken| taken.by == By::Us) {
                let mail = read(&taken.message);
                let name = mail.internet_id.clone().expect("a message with a name");
                assert!(
                    names.insert(name.clone()) || is_doubled,
                    "{name} was taken twice"
                );
                let bytes = String::from_utf8_lossy(&taken.message).to_ascii_lowercase();
                assert!(mail.bcc.is_empty(), "it names its Bcc");
                for one in &taken.to {
                    let is_shown = mail.to.contains(one) || mail.cc.contains(one);
                    let is_named = bytes.contains(&one.to_ascii_lowercase());
                    assert!(
                        is_shown || !is_named,
                        "somebody in Bcc stands in the message"
                    );
                }
                let envelope: BTreeSet<_> = taken.to.iter().collect();
                assert!(
                    mail.to
                        .iter()
                        .chain(&mail.cc)
                        .all(|one| envelope.contains(one)),
                    "somebody is named and does not get it"
                );
            }
        }
    }
}

async fn accept(listener: TcpListener, target: u16, ear: Ear) {
    while let Ok((client, _)) = listener.accept().await {
        if let Ok(server) = TcpStream::connect(("127.0.0.1", target)).await {
            tokio::spawn(wire::outgoing(client, server, ear.clone()));
        }
    }
}

impl<const IS_MIXED: bool> World for Office<IS_MIXED> {
    const SAVES_PAST_STORE: bool = false;

    /// The server puts a copy of what it takes into Sent by itself, until a story says something else.
    async fn open() -> (Self, Bench) {
        Self::with(EVERYTHING, Keeps::AtOnce).await
    }

    fn mailbox(&self, owner: u8) -> Tokens {
        self.tokens(owner)
    }

    async fn second_account(&self, bench: &Bench) -> AccountId {
        if IS_MIXED {
            return bench.second_account().await;
        }
        let second = self.add_account(&bench.store, 2).await;
        self.store_folders(&bench.store, second, 2).await;
        second
    }

    /// They are there from the beginning: Sent is looked into.
    async fn folders(&self, _: &Bench) {}

    async fn known(
        &self,
        bench: &Bench,
        account: AccountId,
        id: &str,
        is_draft: bool,
    ) -> MessageId {
        let role = if is_draft {
            FolderRole::Drafts
        } else {
            FolderRole::Inbox
        };
        let folders = bench.store.folders(account).await.unwrap();
        let folder = folders.iter().find(|one| one.role == role).unwrap().id;
        let known = bench.known_in(folder, id, true, |known| known.draft = is_draft);
        known.await
    }

    fn has(file: &DraftFile) -> bool {
        file.stored.is_some()
    }

    fn was_made_for(&self, mail: &Mail, row: &DraftRow) -> bool {
        if self.0.graph.is_some() && mail.key.is_some() {
            return mail.key.as_deref() == Some(row.key.as_str());
        }
        let is_ours = |id: &String| self.0.book().ours.contains(id);
        mail.internet_id.as_ref().is_some_and(is_ours)
            && row.fields.contains(&format!("\"{}\"", mail.subject))
    }

    fn copy_of(&self, went: &Mail) -> Option<Mail> {
        if let Some(id) = &went.internet_id {
            let sent = self.0.folder(usize::from(went.owner) - 1, SENT);
            return sent
                .into_iter()
                .find(|mail| mail.internet_id.as_ref() == Some(id));
        }
        self.mails().into_iter().find(|mail| mail.id == went.id)
    }

    fn put(&self, html: &str, files: &[(&str, &[u8])]) -> String {
        let files = files.iter().map(|(name, bytes)| Attached {
            id: String::new(),
            name: (*name).to_owned(),
            content_id: None,
            bytes: bytes.to_vec(),
        });
        let mail = Mail {
            subject: "Plans".to_owned(),
            html: html.to_owned(),
            to: vec![USER.to_owned()],
            internet_id: Some("received@example.com".to_owned()),
            files: files.collect(),
            ..Mail::default()
        };
        let raw = written(&mail);
        let inbox = &self.post(1).imap;
        let uid = inbox.folder(INBOX, |inbox| inbox.add(&raw));
        self.0.id(0, INBOX, uid)
    }

    fn mails(&self) -> Vec<Mail> {
        let mut book = self.0.book();
        self.0.look_around(&mut book);
        let mut all = book.gone.clone();
        drop(book);
        for side in 0..self.0.sides.len() {
            for name in [INBOX, DRAFTS, SENT, TRASH] {
                all.extend(self.0.folder(side, name));
            }
        }
        all.extend(self.0.graph.iter().flat_map(Graph::mails));
        all
    }

    fn drafts(&self) -> Vec<Mail> {
        let sides = 0..self.0.sides.len();
        let mut all: Vec<Mail> = sides.flat_map(|side| self.0.folder(side, DRAFTS)).collect();
        all.retain(|mail| !mail.is_deleted);
        all.extend(self.0.graph.iter().flat_map(Graph::drafts));
        all
    }

    fn record(&self) -> Record {
        let mut book = self.0.book();
        self.0.look_around(&mut book);
        let mut record = book.record.clone();
        for (side, at, id) in &book.crossed {
            if !record.excused.contains(id) && Inner::went_on(&book.log, *side, *at) {
                record.excused.push(id.clone());
            }
        }
        for (side, at, id) in &book.strays {
            // It is looked for a few times. Then the mail goes from the account it was moved to.
            let stray = book.record.went.iter().find(|(_, mail)| mail.id == *id);
            let went_from_another = |(_, stray): &(bool, Mail)| {
                book.record.went[*at..].iter().any(|(is_ours, mail)| {
                    *is_ours && usize::from(mail.owner) != side + 1 && mail.subject == stray.subject
                })
            };
            if !record.excused.contains(id) && stray.is_some_and(went_from_another) {
                record.excused.push(id.clone());
            }
        }
        drop(book);
        if let Some(graph) = &self.0.graph {
            let theirs = graph.record();
            record.excused.extend(theirs.excused);
            record.moved.extend(theirs.moved);
            record.acts.extend(theirs.acts);
            record.unanswered += theirs.unanswered;
        }
        record
    }

    fn log(&self) -> Vec<String> {
        let mut book = self.0.book();
        self.0.look_around(&mut book);
        book.log.clone()
    }

    fn act(&self, id: &str, act: Act, word: &str) {
        if let Some(at) = self.0.place_of(id) {
            let mut book = self.0.book();
            self.0.act(&mut book, at, act, word);
        } else if let Some(graph) = &self.0.graph {
            graph.act(id, act, word);
        }
    }

    fn act_around(&self, what: Moment, is_after: bool, act: Act, word: String) {
        let Some(spot) = spots(what) else {
            return;
        };
        let what = Happening::Act {
            is_after,
            act,
            word,
        };
        let rule = Rule {
            spot,
            skip: 0,
            what,
        };
        self.0.book().rules.push(rule);
    }

    fn fail(&self, what: Moment, how: Wrong) {
        if let Some(spot) = spots(what) {
            self.goes_wrong(spot, fate(spot, how));
        }
    }

    fn cut(&self, at: u8) {
        let spots = [Spot::Sender, Spot::Recipient, Spot::Data, Spot::Inside];
        self.goes_wrong(spots[usize::from(at) % spots.len()], Fate::NotDone);
    }

    fn fail_after(&self, first: Moment, what: Moment, how: Wrong) {
        if let (Some(first), Some(spot)) = (spots(first), spots(what)) {
            self.0.book().after = Some((first, spot, fate(spot, how)));
        }
    }

    fn slow(&self, what: Moment, wait: Duration) {
        self.0.book().slow = spots(what).map(|spot| (Slow::At(spot), wait));
    }

    fn slow_draft(&self, id: &ServerId, wait: Duration) {
        let at = self.0.place_of(id.as_str());
        self.0.book().slow = at.map(|(side, uid)| (Slow::Draft(side, uid), wait));
    }

    fn slow_no_more(&self) {
        self.0.book().slow = None;
    }

    fn heal(&self) {
        let mut book = self.0.book();
        let (rules, after) = (std::mem::take(&mut book.rules), book.after.take());
        book.slow = None;
        drop((book, after));
        for rule in rules {
            if let Happening::Hold { gate, .. } = rule.what {
                gate.open();
            }
        }
        for side in &self.0.sides {
            side.post.end_troubles();
            side.post.cut_after(None, None);
            side.post.search_lags(Duration::ZERO);
            let mut state = side.post.imap.state();
            state.tricks.clear();
            state.not_searchable.clear();
        }
        if let Some(graph) = &self.0.graph {
            graph.heal();
        }
        self.0.time.send_modify(|(_, heals)| *heals += 1);
    }

    fn ended(&self, _is_killed: bool) {
        let mut book = self.0.book();
        let book = &mut *book;
        for (side, id) in &book.last_copies {
            let side = format!("{}: ", side + 1);
            let mut last = book.log.iter().rev().filter(|line| line.starts_with(&side));
            let last = last.find(|line| !line.contains("UID FETCH"));
            if last.is_some_and(|line| line.contains("APPEND \"Sent\"")) {
                // Which of two copies is ours was not written down before the end, and nobody can say it afterwards.
                book.late_copies.insert(id.clone());
            }
        }
    }

    fn keeps(&self, how: u8) {
        let late = Duration::from_millis(u64::from(how / 3));
        let keeps = [Keeps::Nothing, Keeps::AtOnce, Keeps::After(late)][usize::from(how % 3)];
        for side in &self.0.sides {
            side.post.keeps(keeps);
        }
    }

    /// Of a draft only the versions that are known lie there.
    fn is_tidy(&self, rows: &[DraftRow]) -> bool {
        let copies = rows.iter().flat_map(|row| &row.copies);
        let known: Vec<&str> = copies.map(|copy| copy.internet_id.as_str()).collect();
        let mut book = self.0.book();
        self.0.look_around(&mut book);
        let sides = 0..self.0.sides.len();
        let mut drafts = sides.flat_map(|side| self.0.folder(side, DRAFTS));
        drafts.all(|mail| {
            let id = mail.internet_id.clone().unwrap_or_default();
            // Another device may leave what it changed the name of ours.
            let is_theirs = !theirs_in(&mail).is_empty();
            mail.is_deleted
                || is_theirs
                || !book.ours.contains(&id)
                || book.late_drafts.contains(&id)
                || known.contains(&id.as_str())
        })
    }

    fn check(&self, is_doubled: bool) {
        Self::check(self, is_doubled);
    }
}
