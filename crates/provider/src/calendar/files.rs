//! The files of events. Only Microsoft takes files of this computer: Google knows links to files on Google Drive, for which my-mail has no
//! permission, and in a file of a `CalDAV` server they would swell the event, which most servers refuse.
//!
//! What an event has is **somebody else's**: names are made safe, and only `https` is passed on as an address.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_google::EventRecord as GoogleRecord;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{
    EventCall, EventField, EventFile, EventSeen, EventWish, EventWork, FileAt, Kept,
    MAX_EVENT_FILE_BYTES, NewEventFile, RemoteId, SafeFileName,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::error::{CalendarError, Refusal};
use super::{Calendars, dav, times};
use crate::reading::{DownloadError, DownloadProgress};

/// What a file of an event is called that has no name of its own.
const NAMELESS: &str = "Attachment";
/// How much is read at a time.
const PIECE: usize = 64 * 1024;

/// Where the copies of the files a call names are on this computer, by what the call calls them.
pub type EventCopies = BTreeMap<String, PathBuf>;

/// A file on its way to an event: its copy was looked at, and is what the user chose.
pub(super) struct Carried {
    pub(super) file: NewEventFile,
    pub(super) from: PathBuf,
}

/// What a call wishes of an event.
fn wish_of(call: &EventCall) -> Option<&EventWish> {
    match &call.work {
        EventWork::Create { draft, .. } => Some(&draft.says),
        EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => Some(wish),
        EventWork::Answer { .. }
        | EventWork::Delete { .. }
        | EventWork::End { .. }
        | EventWork::Take { .. } => None,
    }
}

/// Finds the files `call` takes along, and sees to it that each is still what the user chose.
pub(super) async fn carried(
    call: &EventCall,
    copies: &EventCopies,
) -> Result<Vec<Carried>, Refusal> {
    let Some(wish) = wish_of(call).and_then(|wish| wish.files.as_ref()) else {
        return Ok(Vec::new());
    };
    let files = wish.add.iter().map(|file| {
        let from = copies.get(&file.copy).ok_or(Refusal::FileGone)?;
        Ok(Carried {
            file: file.clone(),
            from: from.clone(),
        })
    });
    let files = files.collect::<Result<Vec<_>, Refusal>>()?;
    if files.is_empty() {
        return Ok(files);
    }
    let looked = tokio::task::spawn_blocking(move || {
        let is_whole = |one: &Carried| {
            sum_of(&one.from).is_ok_and(|sum| sum == (one.file.size, one.file.sha256))
        };
        files.iter().all(is_whole).then_some(files)
    });
    // A look that did not end says nothing of the files, and nothing is sent without one.
    looked.await.ok().flatten().ok_or(Refusal::FileGone)
}

/// How long a file is, and the sum of its bytes.
fn sum_of(path: &Path) -> std::io::Result<(u64, [u8; 32])> {
    let mut file = std::fs::File::open(path)?;
    let mut sum = Sha256::new();
    let mut piece = vec![0; PIECE];
    let mut size = 0;
    loop {
        let count = file.read(&mut piece)?;
        if count == 0 {
            return Ok((size, sum.finalize().into()));
        }
        sum.update(&piece[..count]);
        size += count as u64;
    }
}

/// `https` alone: whatever else an event says is on somebody else's computer, or opens something unasked.
fn link(address: Option<&str>) -> FileAt {
    let is_web = |address: &&str| {
        let scheme = address.get(..8);
        scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
    };
    address.filter(is_web).map_or(FileAt::Elsewhere, |address| {
        FileAt::Link(address.to_owned())
    })
}

pub(super) fn named(name: &str) -> SafeFileName {
    SafeFileName::new(if name.trim().is_empty() {
        NAMELESS
    } else {
        name
    })
}

/// The id of a file that has none: its place among them.
fn numbered(at: usize) -> Option<RemoteId> {
    at.to_string().parse().ok()
}

fn of_google(kept: &Kept) -> Result<Vec<EventFile>, Refusal> {
    let record = GoogleRecord::from_stored(kept.as_str()).ok_or(Refusal::Kept)?;
    let files = record.files.iter().enumerate().filter_map(|(at, file)| {
        Some(EventFile {
            id: numbered(at)?,
            name: named(&file.name),
            size: None,
            at: link(file.url.as_deref()),
        })
    });
    Ok(files.collect())
}

/// The files that are in the event itself or that it links to, and the bytes of the one that is `wanted`.
fn of_file(
    kept: &Kept,
    seen: &EventSeen,
    own: &jiff::tz::TimeZone,
    wanted: Option<&RemoteId>,
) -> Result<(Vec<EventFile>, Option<Vec<u8>>), Refusal> {
    let item = dav::read_item(kept)?;
    let series = item.file.series.first().ok_or(Refusal::Kept)?;
    let event = match seen.occurrence {
        None => series.any(),
        Some(key) => {
            let id = times::instance(key).ok_or(Refusal::Kept)?;
            let one = series.instance(id, own);
            one.and_then(|one| series.event_of(one.source))
        }
    };
    let (mut files, mut content) = (Vec::new(), None);
    let all = event.into_iter().flat_map(my_mail_ical::Event::attachments);
    for (at, one) in all.enumerate() {
        let Some(id) = numbered(at) else { continue };
        let inside = one.bytes();
        files.push(EventFile {
            name: named(&one.name().unwrap_or_default()),
            size: inside.as_ref().map(|bytes| bytes.len() as u64),
            at: if inside.is_some() {
                FileAt::There
            } else {
                link(one.link())
            },
            id: id.clone(),
        });
        if wanted == Some(&id) {
            content = inside;
        }
    }
    Ok((files, content))
}

/// The same beside the runtime: an event can carry megabytes.
async fn read_file(
    kept: Option<&Kept>,
    seen: &EventSeen,
    own: &jiff::tz::TimeZone,
    wanted: Option<&RemoteId>,
) -> Result<(Vec<EventFile>, Option<Vec<u8>>), Refusal> {
    let kept = kept.ok_or(Refusal::Kept)?.clone();
    let (seen, own, wanted) = (seen.clone(), own.clone(), wanted.cloned());
    let read =
        tokio::task::spawn_blocking(move || of_file(&kept, &seen, &own, wanted.as_ref())).await;
    read.unwrap_or(Err(Refusal::Kept))
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// What a wish about files comes to before anything is sent.
    pub(super) fn check_files(&self, calendar: &RemoteId, wish: &EventWish) -> Result<(), Refusal> {
        let Some(files) = &wish.files else {
            return Ok(());
        };
        // Outlook opens no upload for an event in somebody else's mailbox (a known issue of Microsoft Graph).
        if !matches!(self, Self::Microsoft(_)) || super::whose(calendar).is_some() {
            return Err(Refusal::Unsupported(EventField::Files));
        }
        if files
            .add
            .iter()
            .any(|file| file.size > MAX_EVENT_FILE_BYTES)
        {
            return Err(Refusal::TooLarge);
        }
        Ok(())
    }

    /// The files of an event, or of one occurrence of a series; pictures in its text are none. `kept` is what was kept of it. Only
    /// Microsoft is asked: everywhere else what was kept says it.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]; [`ErrorKind::NotFound`](crate::ErrorKind::NotFound) when the event is gone.
    pub async fn event_files(
        &self,
        calendar: &RemoteId,
        seen: &EventSeen,
        kept: Option<&Kept>,
    ) -> Result<Vec<EventFile>, CalendarError> {
        match self {
            Self::Microsoft(client) => client.files(calendar, seen, kept).await,
            Self::Google(_) => Ok(of_google(kept.ok_or(Refusal::Kept)?)?),
            Self::Dav(client) => Ok(read_file(kept, seen, &client.own, None).await?.0),
        }
    }

    /// Writes a file of an event to `to`, and says how long it was. `None`: it is not there, or [not to be had](FileAt).
    ///
    /// # Errors
    ///
    /// [`DownloadError`]. What was written by then is a part of the file and has to be thrown away.
    #[allow(
        clippy::too_many_arguments,
        reason = "where it is and where it goes, each by its name"
    )]
    pub async fn save_event_file<W: AsyncWrite + Unpin + Send>(
        &self,
        calendar: &RemoteId,
        seen: &EventSeen,
        kept: Option<&Kept>,
        file: &RemoteId,
        to: &mut W,
        limit: u64,
        mut progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<Option<u64>, DownloadError> {
        match self {
            Self::Microsoft(client) => {
                client
                    .save_file(calendar, seen, kept, file, to, limit, progress)
                    .await
            }
            // Its files are on Google Drive.
            Self::Google(_) => Ok(None),
            Self::Dav(client) => {
                let read = read_file(kept, seen, &client.own, Some(file)).await;
                let Ok((_, Some(content))) = read else {
                    return Ok(None);
                };
                let size = content.len() as u64;
                if size > limit {
                    return Err(DownloadError::TooLarge { limit });
                }
                to.write_all(&content).await.map_err(DownloadError::Write)?;
                to.flush().await.map_err(DownloadError::Write)?;
                progress(DownloadProgress {
                    received: size,
                    total: Some(size),
                });
                Ok(Some(size))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_of_the_web_is_a_link() {
        for address in ["https://example.com/plan", "HTTPS://example.com/plan"] {
            assert_eq!(link(Some(address)), FileAt::Link(address.to_owned()));
        }
        for address in [
            "http://example.com/plan",
            "file:///home/me/plan.pdf",
            "cid:1@example.com",
            "javascript:alert(1)",
            "https",
            "",
            "ééééé",
        ] {
            assert_eq!(link(Some(address)), FileAt::Elsewhere, "{address}");
        }
        assert_eq!(link(None), FileAt::Elsewhere);
    }

    #[test]
    fn a_file_without_a_name_gets_one() {
        assert_eq!(named(" ").as_str(), NAMELESS);
        assert_eq!(named("Plan.pdf").as_str(), "Plan.pdf");
    }

    #[test]
    fn the_sum_is_that_of_all_its_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        let content = vec![7_u8; PIECE * 2 + 5];
        std::fs::write(&path, &content).unwrap();
        let whole: [u8; 32] = Sha256::digest(&content).into();
        assert_eq!(sum_of(&path).unwrap(), (content.len() as u64, whole));
        std::fs::write(&path, b"").unwrap();
        assert_eq!(sum_of(&path).unwrap().0, 0);
        assert!(sum_of(&directory.path().join("none")).is_err());
    }
}
