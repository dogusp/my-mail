//! Reading: lists of UIDs, descriptions of messages, flags, previews and content.
//!
//! Content is always asked for with `PEEK`, so reading here marks nothing as read. It comes in portions
//! (`<offset.length>`), so no answer is larger than was asked for, a download can go on where it
//! stopped, and nothing large is ever held in memory.

use my_mail_model::Timestamp;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::capability::Feature;
use crate::command::Command;
use crate::connection::{Connection, FolderRef, Incoming, cut_at, keep_nothing};
use crate::error::{ImapError, ServerReply};
use crate::lexer::Malformed;
use crate::response::{FetchedMessage, Flags, GmailData, ModSeq, ObjectId, Status, Untagged};
use crate::structure::{PartPath, Structure, UnreadableStructure};
use crate::uids::{Ranges, Uid, UidSet};

/// The headers fetched for a message list. `ENVELOPE` would lack `References`, and would be the
/// server's reading of a broken header instead of ours.
const HEADERS: &str = "HEADER.FIELDS (DATE FROM SENDER REPLY-TO TO CC SUBJECT MESSAGE-ID \
                       IN-REPLY-TO REFERENCES LIST-ID IMPORTANCE CONTENT-TYPE)";
/// The largest set of headers taken with a list; a message with more is asked for once more, cut.
const MAX_HEADERS: usize = 1024 * 1024;
/// How much is taken of such a message.
const CUT_HEADERS: usize = 128 * 1024;
/// How much of what is fetched is held in memory at once. What does not fit is left for the next call.
pub(crate) const MEMORY: usize = 32 * 1024 * 1024;
/// How many bytes one portion of a download has.
const PORTION: u64 = 256 * 1024;
/// How much text a preview is made of.
const PREVIEW: usize = 2048;
/// How many messages' flags one command asks for.
const FLAGS_AT_ONCE: u64 = 5_000;
/// How many places of a folder one plain search covers: the answer stays well under a line's limit.
pub(crate) const PLACES_AT_ONCE: u32 = 50_000;
/// The longest list of UIDs in one command; RFC 7162 advises 8,000 bytes a line.
pub(crate) const MAX_SET: usize = 7_000;

/// How many commands one listing may take on a server that answers a little at a time.
pub(crate) const MOST_PAGES: u32 = 10_000;
/// How often a server may refuse a `FETCH` before the rest is left for the next call. One message it
/// cannot read is found among 500 with ten refusals.
const MOST_REFUSALS: usize = 30;

/// When a search in pages may stop before the server has looked at every message.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Until {
    /// Nothing below it is wanted.
    pub(crate) floor: Option<Uid>,
    /// There cannot be more than so many.
    pub(crate) enough: Option<u64>,
}

/// What a search found.
#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub(crate) uids: UidSet,
    /// Whether the server gave a result every time. Without one, "nothing" means nothing.
    pub(crate) said: bool,
    /// Whether it got to the end. If not, what was found is there, and there may be more.
    pub(crate) whole: bool,
}

/// What happened to messages that were asked for and not read.
#[derive(Default)]
struct Rest {
    gone: UidSet,
    unreadable: UidSet,
    left: UidSet,
    /// See [`MessageBatch::busy`].
    busy: Option<ServerReply>,
    /// See [`MessageBatch::failed`].
    failed: Option<ServerReply>,
}

/// Asks for messages and takes what comes.
trait Reader: Send {
    /// `lean` asks for less, for messages that could not be read the first time.
    fn command(&self, connection: &Connection, uids: &UidSet, lean: bool) -> Command;
    /// Takes what is about `uids` and gives back what is not its own.
    fn take(&mut self, uids: &UidSet, lean: bool, incoming: Incoming) -> Option<Untagged>;
    /// Every message read so far.
    fn seen(&mut self) -> &UidSet;
    /// Whether the memory is used up.
    fn is_full(&self) -> bool {
        false
    }
}

/// A message as a list needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRecord {
    /// Its UID.
    pub uid: Uid,
    /// Its flags.
    pub flags: Flags,
    /// The number of its last change, when the folder counts them.
    pub modseq: Option<ModSeq>,
    /// When it arrived.
    pub received: Option<Timestamp>,
    /// Its size in bytes; the server's word, sometimes wrong.
    pub size: Option<u64>,
    /// Its headers for a list, raw.
    pub header: HeaderBytes,
    /// Whether the headers were too large and end in the middle.
    pub header_cut: bool,
    /// Its parts. When they are unreadable, the message has to be fetched whole.
    pub structure: Result<Structure, UnreadableStructure>,
    /// Its lasting id. Identical copies may share one.
    pub email_id: Option<ObjectId>,
    /// The id of its conversation.
    pub thread_id: Option<ObjectId>,
    /// Gmail's own data.
    pub gmail: Option<GmailData>,
}

/// Raw headers, for the MIME reader. `Debug` shows only how many bytes they are.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HeaderBytes(pub Vec<u8>);

impl std::fmt::Debug for HeaderBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HeaderBytes({} bytes)", self.0.len())
    }
}

/// What became of the messages asked for. Every UID is in exactly one of the four. That a message is
/// gone is said only when the server neither described it nor finds it when asked for it.
#[derive(Debug, Clone, Default)]
pub struct MessageBatch {
    /// The messages that were read, by UID.
    pub found: Vec<MessageRecord>,
    /// The messages that are not there any more.
    pub gone: UidSet,
    /// Messages that are there, and that the server does not or cannot describe.
    pub unreadable: UidSet,
    /// Those not looked at yet: ask again with these.
    pub left: UidSet,
    /// What the server said when it was away or busy for some of those. A message named above as unreadable may then be a good one: whoever
    /// decides something about it asks again later. A list goes on without it.
    pub busy: Option<ServerReply>,
    /// What the server said when it failed at some of those by a fault of its own (`SERVERBUG`), which can be about the message or not.
    pub failed: Option<ServerReply>,
}

/// The flags of the messages asked for. Every UID is in exactly one of the four, as in
/// [`MessageBatch`].
#[derive(Debug, Clone, Default)]
pub struct FlagBatch {
    /// The flags, by UID.
    pub found: Vec<MessageFlags>,
    /// The messages that are not there any more.
    pub gone: UidSet,
    /// Messages that are there, and whose flags the server does not give or are too many to read.
    pub unreadable: UidSet,
    /// Those not looked at yet: ask again with these.
    pub left: UidSet,
    /// What the server said when it was away or busy for some of those. A message named above as unreadable may then be a good one: whoever
    /// decides something about it asks again later. A list goes on without it.
    pub busy: Option<ServerReply>,
}

/// The flags of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageFlags {
    /// The message.
    pub uid: Uid,
    /// Its flags.
    pub flags: Flags,
    /// The number of its last change.
    pub modseq: Option<ModSeq>,
    /// At Gmail its labels. `None` elsewhere, and where the server told the flags by themselves.
    pub gmail: Option<GmailData>,
}

/// What Gmail calls the messages asked for. Every UID is in exactly one of the four, as in [`MessageBatch`].
#[derive(Debug, Clone, Default)]
pub struct GmailIdBatch {
    /// The ids, by UID.
    pub found: Vec<GmailIds>,
    /// The messages that are not there any more.
    pub gone: UidSet,
    /// Messages that are there, and whose ids the server does not give.
    pub unreadable: UidSet,
    /// Those not looked at yet: ask again with these.
    pub left: UidSet,
    /// What the server said when it was away or busy for some of those.
    pub busy: Option<ServerReply>,
}

/// What Gmail calls one message, in every folder the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GmailIds {
    /// Where it was asked for.
    pub uid: Uid,
    /// Its number, the same as in the Gmail API, which writes it in hexadecimal digits.
    pub message: u64,
    /// That of its conversation.
    pub thread: Option<u64>,
}

/// The beginning of a message's text.
#[derive(Clone, PartialEq, Eq)]
pub enum Preview {
    /// Made by the server.
    Text(String),
    /// The first 2 KB of the part, still encoded.
    Raw(Vec<u8>),
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Preview(text)",
            Self::Raw(_) => "Preview(raw)",
        })
    }
}

/// What to download of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content<'a> {
    /// The whole message, as it was sent.
    Whole,
    /// One part, still encoded.
    Part(&'a PartPath),
    /// All headers of the message.
    Headers,
    /// The headers of one part, for its real type and encoding.
    PartHeaders(&'a PartPath),
    /// All headers of the mail that is attached as this part.
    MailHeaders(&'a PartPath),
}

impl Content<'_> {
    fn section(self) -> String {
        match self {
            Self::Whole => String::new(),
            Self::Part(path) => path.as_str().to_owned(),
            Self::Headers => "HEADER".to_owned(),
            Self::PartHeaders(path) => format!("{}.MIME", path.as_str()),
            Self::MailHeaders(path) => format!("{}.HEADER", path.as_str()),
        }
    }
}

impl Connection {
    fn fetch(&self, uids: &UidSet, items: &str, literal: usize) -> Command {
        // Each message is one answer, and the server may add as many about others.
        let answers = usize::try_from(uids.len()).unwrap_or(usize::MAX / 4) * 2 + 1_000;
        self.command("UID FETCH")
            .uids(uids)
            .word(items)
            .expecting(answers, literal)
    }

    /// What is asked for to know a message's flags. At Gmail a label is as good as a flag.
    pub(crate) fn flag_items(&self) -> &'static str {
        if self.can(Feature::Gmail) {
            "(UID FLAGS X-GM-LABELS)"
        } else {
            "(UID FLAGS)"
        }
    }

    /// The UIDs of every message in the folder. As many as the folder has: a list that is shorter or
    /// longer is asked for again and then refused.
    ///
    /// # Errors
    ///
    /// [`ImapError::Incomplete`] when the server's list and its count do not agree,
    /// [`ImapError::Renumbered`], or the connection's own errors.
    pub async fn list_uids(&mut self, folder: FolderRef<'_>) -> Result<UidSet, ImapError> {
        if self.at(folder).await?.exists == 0 {
            return Ok(UidSet::new());
        }
        match self.list_or_part(folder).await? {
            (uids, true) => Ok(uids),
            _ => Err(ImapError::Incomplete),
        }
    }

    /// The same, and whether it is proven to be every message. If not, these are there for certain and
    /// others may be. A folder that says it is empty is asked all the same.
    pub(crate) async fn list_or_part(
        &mut self,
        folder: FolderRef<'_>,
    ) -> Result<(UidSet, bool), ImapError> {
        let mut seen = UidSet::new();
        for attempt in 0..3 {
            if attempt > 0 {
                // Its count may be what is wrong: from the beginning.
                self.open(folder.name).await?;
            }
            let exists = self.at(folder).await?.exists;
            let listing = if exists == 0 {
                let until = Until::default();
                match self.search_raw("ALL", until).await {
                    // Some servers have no answer for an empty folder, others refuse to search one.
                    Err(ImapError::Refused(_)) => Listing {
                        whole: true,
                        ..Listing::default()
                    },
                    other => other?,
                }
            } else {
                self.by_places(1, exists, attempt > 0).await?
            };
            // Messages that came or went meanwhile are in both.
            let now = self.open.as_ref().map_or(0, |open| open.exists);
            if listing.whole && listing.uids.len() == u64::from(now) {
                return Ok((listing.uids, true));
            }
            seen = seen.union(&listing.uids);
        }
        tracing::warn!("the server's list of a folder's messages does not match their number");
        Ok((seen, false))
    }

    /// The UIDs at the places from `first` to the end; `exists` is the last place known. `carefully`
    /// asks for no more places at once than the server looks at.
    async fn by_places(
        &mut self,
        first: u32,
        exists: u32,
        carefully: bool,
    ) -> Result<Listing, ImapError> {
        // Without ranges the answer would be too long for a large folder, and some servers look at so
        // many messages only: from the last place to the first. A message removed meanwhile only moves
        // others towards the front, where they are still looked at.
        let esearch = self.can(Feature::ESearch);
        let limit = self
            .message_limit
            .or(self.capabilities().message_limit())
            .map_or(u32::MAX, |limit| u32::try_from(limit).unwrap_or(u32::MAX));
        // Within a limit of its own the server says how far it came, and `found_by` goes on from there.
        let step = match limit {
            limit if carefully => limit.min(PLACES_AT_ONCE),
            u32::MAX if !esearch => PLACES_AT_ONCE,
            _ => u32::MAX,
        };
        let step = step.max(exists / MOST_PAGES + 1);
        let mut found = Ranges::default();
        let (mut said, mut whole) = (true, true);
        let mut last = exists;
        while last >= first {
            let from = last.saturating_sub(step - 1).max(first);
            // The end may be past the last message by now, which some servers refuse. `*` is not.
            let words = match (from, last == exists) {
                (1, true) if esearch => "ALL".to_owned(),
                (_, true) => format!("{from}:*"),
                _ => format!("{from}:{last}"),
            };
            let until = Until {
                enough: Some(u64::from(last - from) + 1),
                ..Until::default()
            };
            let page = match self.search_raw(&words, until).await {
                // Others do not know `*` among the places (GreenMail), and take the number.
                Err(ImapError::Refused(_)) if words.ends_with('*') => {
                    self.search_raw(&format!("{from}:{last}"), until).await?
                }
                other => other?,
            };
            found.add(page.uids.ranges());
            said &= page.said;
            whole &= page.whole;
            last = from - 1;
        }
        let uids = found.finish().ok_or(TOO_LONG)?;
        Ok(Listing { uids, said, whole })
    }

    /// The UIDs from `first` on. The second value says whether the answer can be right as far as one
    /// can tell: a folder that is not empty has a last message, and `*` always means that one.
    pub(crate) async fn uids_from(&mut self, first: Uid) -> Result<(Listing, bool), ImapError> {
        let until = Until {
            floor: Some(first),
            ..Until::default()
        };
        let mut found = self.search_raw(&format!("UID {first}:*"), until).await?;
        let is_plausible = found.said && found.whole && !found.uids.is_empty();
        // `7:*` means the last message even when its UID is smaller.
        found.uids = found.uids.intersection(&UidSet::from_on(first));
        Ok((found, is_plausible))
    }

    pub(crate) async fn search_raw(
        &mut self,
        words: &str,
        until: Until,
    ) -> Result<Listing, ImapError> {
        let mut command = self.command("UID SEARCH");
        if self.can(Feature::ESearch) {
            command = command.word("RETURN (ALL)");
        }
        self.found_by(command.word(words), until).await
    }

    /// Which of `uids` are in the folder; `None` when the server gave no answer to that.
    pub(crate) async fn present(&mut self, uids: &UidSet) -> Result<Option<UidSet>, ImapError> {
        let mut found = UidSet::new();
        for portion in uids.portions(self.batch(), MAX_SET) {
            let until = Until {
                floor: portion.first(),
                enough: Some(portion.len()),
            };
            let listing = self.search_raw(&format!("UID {portion}"), until).await?;
            if !(listing.said && listing.whole) {
                return Ok(None);
            }
            found = found.union(&listing.uids);
        }
        Ok(Some(found.intersection(uids)))
    }

    /// Runs a search and collects its results. A server that looks at so many messages only is asked
    /// again for those below, until it has looked at all, or as far as `until` says.
    pub(crate) async fn found_by(
        &mut self,
        command: Command,
        until: Until,
    ) -> Result<Listing, ImapError> {
        let mut found = Ranges::default();
        let (mut said, mut whole) = (true, false);
        let mut count = 0_u64;
        let mut below: Option<Uid> = None;
        let slow = self.timeouts().slow;
        for _ in 0..MOST_PAGES {
            let page = match below {
                Some(below) => command.clone().word(format!("UID 1:{}", below.get() - 1)),
                None => command.clone(),
            };
            let mut answered = false;
            let mut lowest: Option<Uid> = None;
            let line = self
                .ask_slowly(page, slow, &mut |incoming| match incoming {
                    Incoming::Data(Untagged::Search(answer)) => {
                        answered = true;
                        lowest = answer.uids.first().into_iter().chain(lowest).min();
                        count = count.saturating_add(answer.uids.len());
                        found.add(answer.uids.ranges());
                        None
                    }
                    other => keep_nothing(other),
                })
                .await?;
            said &= answered;
            let has_enough = until.enough.is_some_and(|enough| count >= enough);
            let Some(cut) = cut_at(&line).filter(|_| !has_enough) else {
                whole = true;
                break;
            };
            let next = cut
                .lowest
                .or(lowest)
                .filter(|lowest| below.is_none_or(|below| *lowest < below));
            let Some(lowest) = next else {
                // It stopped, and does not get any further.
                break;
            };
            if lowest.get() <= until.floor.map_or(1, Uid::get) {
                whole = true;
                break;
            }
            below = Some(lowest);
        }
        let uids = found.finish().ok_or(TOO_LONG)?;
        Ok(Listing { uids, said, whole })
    }

    /// The UIDs of the newest `count` messages, without listing all of a large folder.
    ///
    /// # Errors
    ///
    /// As [`Connection::list_uids`].
    pub async fn newest_uids(
        &mut self,
        folder: FolderRef<'_>,
        count: u32,
    ) -> Result<UidSet, ImapError> {
        let exists = self.at(folder).await?.exists;
        if exists == 0 || count == 0 {
            return Ok(UidSet::new());
        }
        let first = exists.saturating_sub(count - 1).max(1);
        let listing = self.by_places(first, exists, false).await?;
        if !(listing.said && listing.whole) {
            return Err(ImapError::Incomplete);
        }
        // A server can say more than it was asked for, up to every number there is.
        Ok(listing.uids.split_newest(u64::from(count)).0)
    }

    /// Reads up to 500 messages for a list, the newest of `uids` first; the others are in
    /// [`MessageBatch::left`].
    ///
    /// # Errors
    ///
    /// [`ImapError::Renumbered`], or the connection's own errors. A server that refuses because of
    /// some messages does not keep the others from being read.
    pub async fn messages(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<MessageBatch, ImapError> {
        self.at(folder).await?;
        // A set in few bytes: the newest that fit in one command.
        let (now, left) = uids.split_newest(self.batch());
        let mut portions = now.portions(u64::MAX, MAX_SET);
        let now = portions.pop().unwrap_or_default();
        let left = portions
            .iter()
            .fold(left, |left, portion| left.union(portion));
        if now.is_empty() {
            return Ok(MessageBatch::default());
        }
        let mut reading = Reading::default();
        let rest = self.read(now, &mut reading).await?;
        let mut found = reading.found;
        found.sort_by_key(|message| message.uid);
        found.dedup_by_key(|message| message.uid);
        let postponed: UidSet = reading.postponed.into_iter().collect();
        let postponed = postponed.difference(&found.iter().map(|message| message.uid).collect());
        Ok(MessageBatch {
            found,
            gone: rest.gone,
            unreadable: rest.unreadable,
            left: left.union(&rest.left).union(&postponed),
            busy: rest.busy,
            failed: rest.failed,
        })
    }

    /// Reads messages with one command, and with more when some of them make trouble: a refusal is
    /// narrowed down to the messages it is about, and what is missing in the answer is looked for
    /// before it is said to be gone.
    async fn read(&mut self, uids: UidSet, reader: &mut dyn Reader) -> Result<Rest, ImapError> {
        let mut rest = Rest::default();
        let mut todo = vec![(uids, false)];
        let mut refusals = 0;
        while let Some((uids, lean)) = todo.pop() {
            let command = reader.command(self, &uids, lean);
            let name = command.name();
            let silence = self.timeouts().silence;
            let before = self.open.as_ref().map(|open| open.validity);
            let line = self
                .run(command, None, silence, &mut |incoming| {
                    reader.take(&uids, lean, incoming)
                })
                .await
                .map_err(|failure| failure.error)?;
            if let Some(open) = &self.open
                && Some(open.validity) != before
            {
                return Err(ImapError::Renumbered { now: open.validity });
            }
            let mut missing = uids.difference(reader.seen());
            match line.status {
                Status::Ok => {}
                Status::No if missing.is_empty() => continue,
                Status::No => {
                    refusals += 1;
                    let reply = ServerReply::new(name, &line);
                    let not_now = reply.has(&["UNAVAILABLE", "LIMIT", "INUSE"]);
                    if reply.means_later() {
                        rest.busy = Some(reply);
                    } else if let ImapError::Unavailable(reply) = ImapError::refused(name, &line) {
                        rest.failed = Some(reply);
                    }
                    if not_now || refusals > MOST_REFUSALS {
                        if reader.seen().is_empty() {
                            return Err(ImapError::refused(name, &line));
                        }
                        rest.left = todo
                            .drain(..)
                            .fold(rest.left.union(&missing), |left, (uids, _)| {
                                left.union(&uids)
                            });
                        break;
                    }
                    if missing.len() > 1 {
                        let (newer, older) = missing.split_newest(missing.len().div_ceil(2));
                        todo.push((older, lean));
                        todo.push((newer, lean));
                    } else if lean {
                        rest.unreadable = rest.unreadable.union(&missing);
                    } else {
                        todo.push((missing, true));
                    }
                    continue;
                }
                _ => return Err(ImapError::refused(name, &line)),
            }
            if let Some(cut) = cut_at(&line) {
                // The server looked at the newest of them only.
                let lowest = cut
                    .lowest
                    .or_else(|| uids.intersection(reader.seen()).first())
                    .ok_or(ImapError::Incomplete)?;
                let looked_at = UidSet::from_on(lowest);
                let later = missing.difference(&looked_at);
                if later == uids {
                    return Err(ImapError::Incomplete);
                }
                rest.left = rest.left.union(&later);
                missing = missing.intersection(&looked_at);
            }
            if missing.is_empty() {
                continue;
            }
            let Some(there) = self.present(&missing).await? else {
                rest.unreadable = rest.unreadable.union(&missing);
                continue;
            };
            rest.gone = rest.gone.union(&missing.difference(&there));
            if there.is_empty() {
                continue;
            }
            if lean {
                rest.unreadable = rest.unreadable.union(&there);
            } else {
                // Too large to describe, or described without what was asked for.
                todo.push((there, true));
            }
        }
        Ok(rest)
    }

    /// The flags of messages, the newest first.
    ///
    /// # Errors
    ///
    /// As [`Connection::messages`].
    pub async fn flags(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<FlagBatch, ImapError> {
        self.at(folder).await?;
        let mut reading = FlagReading {
            with_labels: self.can(Feature::Gmail),
            ..FlagReading::default()
        };
        let rest = self.read_portions(uids, &mut reading).await?;
        let mut found = reading.found;
        found.sort_by_key(|flags| flags.uid);
        found.dedup_by_key(|flags| flags.uid);
        let postponed: UidSet = reading.postponed.into_iter().collect();
        let postponed = postponed.difference(&found.iter().map(|flags| flags.uid).collect());
        Ok(FlagBatch {
            found,
            gone: rest.gone,
            unreadable: rest.unreadable,
            left: rest.left.union(&postponed),
            busy: rest.busy,
        })
    }

    /// What Gmail calls messages, the newest first: an id that stays the same in every folder, and in its API.
    ///
    /// # Errors
    ///
    /// [`ImapError::Unsupported`] at a server that is not Gmail, and as [`Connection::messages`].
    pub async fn gmail_ids(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<GmailIdBatch, ImapError> {
        if !self.can(Feature::Gmail) {
            return Err(ImapError::Unsupported(Feature::Gmail));
        }
        self.at(folder).await?;
        let mut reading = GmailIdReading::default();
        let rest = self.read_portions(uids, &mut reading).await?;
        let mut found = reading.found;
        found.sort_by_key(|ids| ids.uid);
        found.dedup_by_key(|ids| ids.uid);
        Ok(GmailIdBatch {
            found,
            gone: rest.gone,
            unreadable: rest.unreadable,
            left: rest.left,
            busy: rest.busy,
        })
    }

    /// Reads a little about each of many messages, thousands with one command. What was read before the server failed is
    /// kept, and the others are left.
    async fn read_portions(
        &mut self,
        uids: &UidSet,
        reader: &mut dyn Reader,
    ) -> Result<Rest, ImapError> {
        let mut all = Rest::default();
        let mut asked = uids.portions(self.flags_at_once(), MAX_SET);
        while let Some(portion) = asked.pop() {
            let rest = match self.read(portion.clone(), &mut *reader).await {
                Ok(rest) => rest,
                Err(ImapError::Unavailable(reply))
                    if reply.means_later() && !reader.seen().is_empty() =>
                {
                    all.left = all.left.union(&portion);
                    all.busy = Some(reply);
                    break;
                }
                // Nothing of this portion; the ones before are worth keeping, and it will be asked for
                // first the next time.
                Err(ImapError::Refused(_) | ImapError::Unavailable(_) | ImapError::Incomplete)
                    if !reader.seen().is_empty() =>
                {
                    all.left = all.left.union(&portion);
                    break;
                }
                Err(error) => return Err(error),
            };
            all.gone = all.gone.union(&rest.gone);
            all.unreadable = all.unreadable.union(&rest.unreadable);
            all.left = all.left.union(&rest.left);
            all.busy = all.busy.or(rest.busy);
            if reader.is_full() {
                break;
            }
        }
        all.left = asked
            .iter()
            .fold(all.left, |left, portion| left.union(portion));
        Ok(all)
    }

    fn flags_at_once(&self) -> u64 {
        self.message_limit
            .or(self.capabilities().message_limit())
            .unwrap_or(FLAGS_AT_ONCE)
            .clamp(1, FLAGS_AT_ONCE)
    }

    /// The beginnings of messages' texts. `parts` says which part of each holds the text; a server
    /// that makes previews itself is asked for those. At most 500 at once; more are refused.
    ///
    /// # Errors
    ///
    /// [`ImapError::Renumbered`], or the connection's own errors.
    pub async fn previews(
        &mut self,
        folder: FolderRef<'_>,
        parts: &[(Uid, PartPath)],
    ) -> Result<Vec<(Uid, Preview)>, ImapError> {
        if parts.len() > 500 {
            return Err(ImapError::InvalidInput("more than 500 previews at once"));
        }
        self.at(folder).await?;
        let mut found: Vec<(Uid, Preview)> = Vec::new();
        if self.can(Feature::Preview) {
            let uids: UidSet = parts.iter().map(|(uid, _)| *uid).collect();
            for portion in uids.portions(self.batch(), MAX_SET) {
                let command = self.fetch(&portion, "(UID PREVIEW)", PREVIEW);
                self.ask(command, &mut |incoming| match incoming {
                    Incoming::Data(Untagged::Fetch(mut message)) => {
                        match (message.uid, message.preview.take()) {
                            (Some(uid), Some(text)) if portion.contains(uid) => {
                                found.push((uid, Preview::Text(text)));
                                None
                            }
                            // It has none yet.
                            (Some(uid), None)
                                if portion.contains(uid) && message.flags.is_none() =>
                            {
                                None
                            }
                            (_, preview) => {
                                message.preview = preview;
                                Some(Untagged::Fetch(message))
                            }
                        }
                    }
                    other => keep_nothing(other),
                })
                .await?;
            }
        }
        // What the server did not make.
        let have: UidSet = found.iter().map(|(uid, _)| *uid).collect();
        let left: Vec<_> = parts
            .iter()
            .filter(|(uid, _)| !have.contains(*uid))
            .cloned()
            .collect();
        let beginnings = self.beginnings(folder, &left, PREVIEW).await?;
        found.extend(
            beginnings
                .into_iter()
                .map(|(uid, bytes)| (uid, Preview::Raw(bytes))),
        );
        found.sort_by_key(|(uid, _)| *uid);
        found.dedup_by_key(|(uid, _)| *uid);
        Ok(found)
    }

    /// The first `most` bytes of one part of each of these messages, as they are on their way. At most 500 messages at once;
    /// more are refused. One that is gone is left out.
    ///
    /// # Errors
    ///
    /// [`ImapError::Renumbered`], or the connection's own errors.
    pub async fn beginnings(
        &mut self,
        folder: FolderRef<'_>,
        parts: &[(Uid, PartPath)],
        most: usize,
    ) -> Result<Vec<(Uid, Vec<u8>)>, ImapError> {
        if parts.len() > 500 {
            return Err(ImapError::InvalidInput("more than 500 beginnings at once"));
        }
        self.at(folder).await?;
        let mut found: Vec<(Uid, Vec<u8>)> = Vec::new();
        // One command asks for one part.
        let mut by_part: std::collections::BTreeMap<&str, Vec<Uid>> =
            std::collections::BTreeMap::new();
        for (uid, path) in parts {
            by_part.entry(path.as_str()).or_default().push(*uid);
        }
        for (path, uids) in by_part {
            let uids: UidSet = uids.into_iter().collect();
            for portion in uids.portions(self.batch(), MAX_SET) {
                let items = format!("(UID BODY.PEEK[{path}]<0.{most}>)");
                let command = self.fetch(&portion, &items, most);
                self.ask(command, &mut |incoming| match incoming {
                    Incoming::Data(Untagged::Fetch(mut message)) => {
                        let content = message
                            .contents
                            .iter_mut()
                            .find(|content| content.section == path);
                        match (message.uid, content) {
                            (Some(uid), Some(content)) if portion.contains(uid) => {
                                found.push((uid, content.bytes.take().unwrap_or_default()));
                                None
                            }
                            _ => Some(Untagged::Fetch(message)),
                        }
                    }
                    other => keep_nothing(other),
                })
                .await?;
            }
        }
        found.sort_by_key(|(uid, _)| *uid);
        found.dedup_by_key(|(uid, _)| *uid);
        Ok(found)
    }

    /// Copies content of a message into `target`, from byte `from` on, up to `limit` bytes in all.
    /// Returns how large the content is. After an error, what was written so far is right, and the
    /// download can go on from there.
    ///
    /// # Errors
    ///
    /// [`ImapError::NoContent`] when the message or the part is gone,
    /// [`ImapError::ContentTooLarge`], [`ImapError::Destination`], [`ImapError::Renumbered`], or the
    /// connection's own errors.
    pub async fn download(
        &mut self,
        folder: FolderRef<'_>,
        uid: Uid,
        content: Content<'_>,
        from: u64,
        limit: u64,
        target: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<u64, ImapError> {
        self.at(folder).await?;
        let section = content.section();
        let mut at = from;
        loop {
            // Offsets are 32 bits wide; no mail is that large.
            if at > limit || at > u64::from(u32::MAX) {
                return Err(ImapError::ContentTooLarge { limit });
            }
            let bytes = self.portion(uid, &section, at, PORTION).await?;
            let count = bytes.len() as u64;
            if at + count > limit {
                return Err(ImapError::ContentTooLarge { limit });
            }
            target
                .write_all(&bytes)
                .await
                .map_err(ImapError::Destination)?;
            at += count;
            // A short portion is the last. The size the server gave for the part is not relied on.
            if count < PORTION {
                target.flush().await.map_err(ImapError::Destination)?;
                return Ok(at);
            }
        }
    }
}

impl Connection {
    /// The first `count` bytes of a content, or all of it when it is shorter. At most 256 KB.
    ///
    /// # Errors
    ///
    /// As [`Connection::download`].
    pub async fn beginning(
        &mut self,
        folder: FolderRef<'_>,
        uid: Uid,
        content: Content<'_>,
        count: u64,
    ) -> Result<Vec<u8>, ImapError> {
        self.at(folder).await?;
        let count = count.clamp(1, PORTION);
        self.portion(uid, &content.section(), 0, count).await
    }

    /// At most `count` bytes of a section of a message in the open folder, from byte `at` on.
    async fn portion(
        &mut self,
        uid: Uid,
        section: &str,
        at: u64,
        count: u64,
    ) -> Result<Vec<u8>, ImapError> {
        let items = format!("(UID BODY.PEEK[{section}]<{at}.{count}>)");
        let most = usize::try_from(count).unwrap_or(usize::MAX);
        let command = self.fetch(&UidSet::from(uid), &items, most);
        let mut portion = None;
        let mut too_much = false;
        self.ask(command, &mut |incoming| match incoming {
            Incoming::Data(Untagged::Fetch(mut message)) if message.uid == Some(uid) => {
                match message
                    .contents
                    .iter_mut()
                    .find(|content| content.section == section)
                {
                    Some(content) => {
                        portion = Some((content.origin, content.bytes.take()));
                        None
                    }
                    None => Some(Untagged::Fetch(message)),
                }
            }
            Incoming::Skipped => {
                too_much = true;
                None
            }
            other @ Incoming::Data(_) => keep_nothing(other),
        })
        .await?;
        if too_much {
            return Err(Malformed("more than was asked for").into());
        }
        let Some((origin, Some(bytes))) = portion else {
            return Err(ImapError::NoContent);
        };
        // Some servers leave the origin away when they send everything. Any portion must be the one
        // asked for, or the file would be put together wrongly.
        let length = bytes.len() as u64;
        if length > count || (length > 0 && origin.unwrap_or(0) != at) {
            return Err(Malformed("another portion than asked for").into());
        }
        Ok(bytes)
    }
}

const TOO_LONG: ImapError = ImapError::Protocol(Malformed("a list of messages does not end"));

/// Messages as they come in.
#[derive(Default)]
struct Reading {
    found: Vec<MessageRecord>,
    /// Read, and not in `seen` yet.
    new: Vec<Uid>,
    seen: UidSet,
    /// Read when the memory was used up; for the next call.
    postponed: Vec<Uid>,
    weight: usize,
}

impl Reader for Reading {
    fn command(&self, connection: &Connection, uids: &UidSet, lean: bool) -> Command {
        let mut items = vec!["UID", "FLAGS", "INTERNALDATE", "RFC822.SIZE"];
        if connection.can(Feature::CondStore) {
            items.push("MODSEQ");
        }
        if connection.can(Feature::ObjectId) {
            items.extend(["EMAILID", "THREADID"]);
        }
        if connection.can(Feature::Gmail) {
            items.extend(["X-GM-MSGID", "X-GM-THRID", "X-GM-LABELS"]);
        }
        let items = items.join(" ");
        if lean {
            // Without its structure, and with the beginning of its headers, every message can be
            // described.
            let items = format!("({items} BODY.PEEK[{HEADERS}]<0.{CUT_HEADERS}>)");
            connection.fetch(uids, &items, CUT_HEADERS)
        } else {
            let items = format!("({items} BODYSTRUCTURE BODY.PEEK[{HEADERS}])");
            connection.fetch(uids, &items, MAX_HEADERS)
        }
    }

    fn take(&mut self, uids: &UidSet, lean: bool, incoming: Incoming) -> Option<Untagged> {
        let Incoming::Data(Untagged::Fetch(message)) = incoming else {
            return keep_nothing(incoming);
        };
        let has_header = message
            .contents
            .iter()
            .any(|content| content.section.starts_with("HEADER.FIELDS"));
        match message.uid.filter(|uid| has_header && uids.contains(*uid)) {
            Some(uid) => {
                self.new.push(uid);
                self.keep(uid, *message, lean);
                None
            }
            None => Some(Untagged::Fetch(message)),
        }
    }

    fn seen(&mut self) -> &UidSet {
        if !self.new.is_empty() {
            self.seen = self.seen.union(&self.new.drain(..).collect());
        }
        &self.seen
    }
}

/// Flags as they come in.
#[derive(Default)]
struct FlagReading {
    /// Whether the labels at Gmail belong to it.
    with_labels: bool,
    found: Vec<MessageFlags>,
    new: Vec<Uid>,
    seen: UidSet,
    postponed: Vec<Uid>,
    weight: usize,
}

impl Reader for FlagReading {
    fn command(&self, connection: &Connection, uids: &UidSet, _: bool) -> Command {
        connection.fetch(uids, connection.flag_items(), 0)
    }

    fn take(&mut self, uids: &UidSet, _: bool, incoming: Incoming) -> Option<Untagged> {
        let Incoming::Data(Untagged::Fetch(mut message)) = incoming else {
            return keep_nothing(incoming);
        };
        let has_labels = message
            .gmail
            .as_ref()
            .is_some_and(|gmail| gmail.labels.is_some());
        let uid = message
            .uid
            .filter(|uid| uids.contains(*uid) && (has_labels || !self.with_labels));
        let (Some(uid), true) = (uid, message.flags.is_some()) else {
            return Some(Untagged::Fetch(message));
        };
        let flags = message.flags.take().unwrap_or_default();
        self.new.push(uid);
        let labels = message.gmail.as_ref().map_or(0, GmailData::weight);
        self.weight = self.weight.saturating_add(flags.weight() + labels);
        if self.weight > MEMORY {
            self.postponed.push(uid);
        } else {
            self.found.push(MessageFlags {
                uid,
                flags,
                modseq: message.modseq,
                gmail: message.gmail,
            });
        }
        None
    }

    fn seen(&mut self) -> &UidSet {
        if !self.new.is_empty() {
            self.seen = self.seen.union(&self.new.drain(..).collect());
        }
        &self.seen
    }

    fn is_full(&self) -> bool {
        !self.postponed.is_empty()
    }
}

/// Gmail's ids as they come in.
#[derive(Default)]
struct GmailIdReading {
    found: Vec<GmailIds>,
    new: Vec<Uid>,
    seen: UidSet,
}

impl Reader for GmailIdReading {
    fn command(&self, connection: &Connection, uids: &UidSet, _: bool) -> Command {
        connection.fetch(uids, "(UID X-GM-MSGID X-GM-THRID)", 0)
    }

    fn take(&mut self, uids: &UidSet, _: bool, incoming: Incoming) -> Option<Untagged> {
        let Incoming::Data(Untagged::Fetch(message)) = incoming else {
            return keep_nothing(incoming);
        };
        let uid = message.uid.filter(|uid| uids.contains(*uid));
        let gmail = message.gmail.as_ref();
        let (Some(uid), Some(id)) = (uid, gmail.and_then(|gmail| gmail.message_id)) else {
            return Some(Untagged::Fetch(message));
        };
        self.new.push(uid);
        self.found.push(GmailIds {
            uid,
            message: id,
            thread: gmail.and_then(|gmail| gmail.thread_id),
        });
        None
    }

    fn seen(&mut self) -> &UidSet {
        if !self.new.is_empty() {
            self.seen = self.seen.union(&self.new.drain(..).collect());
        }
        &self.seen
    }
}

impl Reading {
    fn keep(&mut self, uid: Uid, message: FetchedMessage, lean: bool) {
        let header = message
            .contents
            .into_iter()
            .find(|content| content.section.starts_with("HEADER.FIELDS"))
            .and_then(|content| content.bytes)
            .unwrap_or_default();
        let flags = message.flags.unwrap_or_default();
        let parts = message
            .structure
            .as_ref()
            .and_then(|structure| structure.as_ref().ok())
            .map_or(0, |structure| structure.parts().iter().map(weight).sum());
        let labels = message.gmail.as_ref().map_or(0, GmailData::weight);
        let weight = header.len() + flags.weight() + parts + labels;
        if self.weight > 0 && self.weight + weight > MEMORY {
            self.postponed.push(uid);
            return;
        }
        self.weight += weight;
        self.found.push(MessageRecord {
            uid,
            flags,
            modseq: message.modseq,
            received: message.received,
            size: message.size,
            header_cut: lean && header.len() >= CUT_HEADERS,
            header: HeaderBytes(header),
            structure: message.structure.unwrap_or(Err(UnreadableStructure)),
            email_id: message.email_id,
            thread_id: message.thread_id,
            gmail: message.gmail,
        });
    }
}

/// About how much memory a part takes.
fn weight(part: &crate::structure::Part) -> usize {
    let parameters = part.parameters.iter().chain(&part.disposition_parameters);
    256 + part.id.as_ref().map_or(0, Vec::len)
        + parameters
            .map(|parameter| 48 + parameter.name.len() + parameter.value.len())
            .sum::<usize>()
}

/// Collects changed flags, up to a limit of memory.
pub(crate) struct FlagSink<'a> {
    wanted: &'a UidSet,
    pub(crate) found: Vec<MessageFlags>,
    weight: usize,
    most: usize,
    /// Whether something had to be left out.
    pub(crate) overflowed: bool,
}

impl<'a> FlagSink<'a> {
    pub(crate) fn new(wanted: &'a UidSet, most: usize) -> Self {
        Self {
            wanted,
            found: Vec::new(),
            weight: 0,
            most,
            overflowed: false,
        }
    }

    pub(crate) fn take(&mut self, incoming: Incoming) -> Option<Untagged> {
        let Incoming::Data(Untagged::Fetch(mut message)) = incoming else {
            // Too large to read, and so a change nobody hears of.
            self.overflowed |= matches!(incoming, Incoming::Skipped);
            return keep_nothing(incoming);
        };
        let Some(uid) = message.uid.filter(|uid| self.wanted.contains(*uid)) else {
            return Some(Untagged::Fetch(message));
        };
        let Some(flags) = message.flags.take() else {
            return Some(Untagged::Fetch(message));
        };
        let labels = message.gmail.as_ref().map_or(0, GmailData::weight);
        self.weight = self.weight.saturating_add(flags.weight() + labels);
        if self.overflowed || self.weight > MEMORY || self.found.len() >= self.most {
            self.overflowed = true;
        } else {
            self.found.push(MessageFlags {
                uid,
                flags,
                modseq: message.modseq,
                gmail: message.gmail,
            });
        }
        None
    }
}
