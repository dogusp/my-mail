//! A source as the import sees it, whatever its files are. The work is done off the threads of the runtime.

use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::archive::{Archive, End, Enough, Is, is_packed, sniff};
use crate::damage::Remains;
use crate::error::{OpenError, ReadError};
use crate::found::{Ended, Found, Given, GivenItem, Key, Labels, Losses, Step};
use crate::items::Shelf;
use crate::items::find::{begins_like_one, is_one};
use crate::outlook::{self, Outlook};
use crate::record::Record;
use crate::shelves::ItemNow;
use crate::system;

/// How much a look may be ahead of who hears it.
const AHEAD: usize = 16;
/// A source with more files is checked file by file when it is read, not at once.
const MANY: usize = 100;

/// What the files are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// An Outlook file.
    Outlook,
    /// Files of messages, or folders of them.
    Files,
}

/// What the caller knows better than the files, and how much may come out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The most bytes of one message, such as what the account takes.
    pub message: u64,
    /// The most bytes of all messages together. A small Outlook file that was made for it can ask for terabytes; other
    /// files give what they hold.
    pub total: u64,
    /// The Windows code page of old texts in an Outlook file that do not say theirs, such as 1254 for Turkish.
    pub code_page: Option<u32>,
    /// The program that reads Outlook files, if it is not the one beside my-mail.
    pub program: Option<PathBuf>,
    /// What Gmail's labels mean, as the person answered a [`Question`](crate::Question). Answers change the folders:
    /// they are for a new [`Source::open`]. [`Source::resume`] takes those of the [`Record`], whatever is in here.
    pub labels: Labels,
}

impl Default for Options {
    /// 4 GiB for a message, and no limit in all.
    fn default() -> Self {
        Self {
            message: 4 * 1024 * 1024 * 1024,
            total: u64::MAX,
            code_page: None,
            program: None,
            labels: Labels::default(),
        }
    }
}

impl Options {
    fn of_helper(self) -> my_mail_pst_helper::Options {
        my_mail_pst_helper::Options {
            reading: my_mail_pst::Options {
                code_page: self.code_page,
                limits: my_mail_pst::Limits {
                    message: self.message,
                    total: self.total,
                },
            },
            program: self.program,
            ..my_mail_pst_helper::Options::default()
        }
    }
}

/// Old mail in files. See the crate.
///
/// Everything here has to run inside a Tokio runtime with its clock and its input and output switched on.
pub struct Source {
    inner: Inner,
}

enum Inner {
    Files(Arc<Mutex<Archive>>),
    Outlook(Box<Outlook>),
}

impl fmt::Debug for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Source")
            .field("kind", &self.kind())
            .finish_non_exhaustive()
    }
}

/// Stops the work that nobody waits for any more.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Does something with the files where it may block.
async fn on_files<T: Send + 'static>(
    archive: &Arc<Mutex<Archive>>,
    work: impl FnOnce(&mut Archive, &AtomicBool) -> T + Send + 'static,
) -> Result<T, OpenError> {
    let stop = StopOnDrop(Arc::default());
    let (archive, stopped) = (Arc::clone(archive), Arc::clone(&stop.0));
    let work = tokio::task::spawn_blocking(move || {
        // Work that was called off ends soon and then lets go of it. What a panic leaves is opened anew.
        let mut archive = archive.lock().unwrap_or_else(PoisonError::into_inner);
        work(&mut archive, &stopped)
    });
    work.await
        .map_err(|error| OpenError::Read(std::io::Error::other(error)))
}

/// Whether a file with such a name is a calendar or contacts whose first line does not say so.
fn is_a_shelf(place: &Path, file: &File) -> std::io::Result<bool> {
    Ok(is_one(place.as_os_str()) && Shelf::open("", file.try_clone()?)?.is_some())
}

impl Source {
    /// Opens what a person chose: files, folders, or several of them; an Outlook file alone. Links are followed here,
    /// and nowhere inside.
    ///
    /// A folder is opened whatever is in it; the look says whether that is mail.
    ///
    /// # Errors
    /// The first of them that is not a mail file my-mail knows, or cannot be read.
    pub async fn open(places: Vec<PathBuf>, options: Options) -> Result<Self, OpenError> {
        let checked = tokio::task::spawn_blocking(move || {
            let mut is_outlook = false;
            for place in &places {
                if std::fs::metadata(place)?.is_dir() {
                    continue;
                }
                let (mut file, _) = system::open_chosen(place)?;
                if begins_like_one(&mut file)? {
                    continue;
                }
                match sniff(&file, &AtomicBool::new(false))? {
                    Is::Mbox(_) | Is::Message(_) | Is::Damaged(Remains::Mbox(_)) => {}
                    // An empty mailbox is one, any other empty file is not.
                    _ if is_a_shelf(place, &file)? => {}
                    Is::Empty if place.extension().is_some_and(|end| end == "mbox") => {}
                    Is::Outlook => is_outlook = true,
                    Is::Damaged(Remains::Header) => return Err(OpenError::Damaged),
                    Is::Other if is_packed(&file)? => return Err(OpenError::Packed),
                    Is::Empty | Is::Other => return Err(OpenError::Unknown),
                }
            }
            if places.is_empty() {
                return Err(OpenError::Unknown);
            }
            if is_outlook && places.len() > 1 {
                return Err(OpenError::OnlyAlone);
            }
            Ok((places, is_outlook))
        });
        let checked = checked.await;
        let (mut places, is_outlook) =
            checked.map_err(|error| OpenError::Read(std::io::Error::other(error)))??;
        let inner = if is_outlook {
            let path = places.remove(0);
            Inner::Outlook(Box::new(
                Outlook::open(path, options.of_helper(), None).await?,
            ))
        } else {
            let archive = Archive::new(places, Vec::new(), options.message, options.labels);
            Inner::Files(Arc::new(Mutex::new(archive)))
        };
        Ok(Self { inner })
    }

    /// Opens the source of an import again, after a restart for example. The keys of its messages hold as before.
    ///
    /// # Errors
    /// [`OpenError::Missing`] and [`OpenError::Changed`] if it is not what it was. With very many files that is
    /// noticed only when a message of the file is read.
    pub async fn resume(record: Record, options: Options) -> Result<Self, OpenError> {
        let mut places = record.places();
        if places.len() != record.roots.len() || places.is_empty() {
            return Err(OpenError::Missing);
        }
        let inner = match record.kind {
            Kind::Outlook => {
                let known = record.files.first().map(|file| file.print);
                let known = known.ok_or(OpenError::Changed)?;
                let path = places.remove(0);
                Inner::Outlook(Box::new(
                    Outlook::open(path, options.of_helper(), Some(known)).await?,
                ))
            }
            Kind::Files => {
                let is_checked = record.files.len() <= MANY;
                let archive = Archive::new(places, record.files, options.message, record.labels)
                    .with_shelves(record.shelves);
                let archive = Arc::new(Mutex::new(archive));
                if is_checked {
                    on_files(&archive, |archive, _| archive.check()).await??;
                }
                on_files(&archive, |archive, _| archive.open_shelves()).await??;
                Inner::Files(archive)
            }
        };
        Ok(Self { inner })
    }

    /// What the files are.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        match &self.inner {
            Inner::Files(_) => Kind::Files,
            Inner::Outlook(_) => Kind::Outlook,
        }
    }

    /// Whether it wants a password before anything else. Only Outlook files do.
    #[must_use]
    pub fn has_password(&self) -> bool {
        match &self.inner {
            Inner::Files(_) => false,
            Inner::Outlook(outlook) => outlook.has_password(),
        }
    }

    /// Tries a password, and says whether it is the right one. It is not in the [`Record`]: after a restart it has to
    /// be given again.
    ///
    /// # Errors
    /// When the file cannot be read any more.
    pub async fn unlock(&mut self, password: &str) -> Result<bool, OpenError> {
        match &mut self.inner {
            Inner::Files(_) => Ok(true),
            Inner::Outlook(outlook) => outlook.unlock(password).await,
        }
    }

    /// The first look: goes through everything once, and gives folders and messages as it finds them. Dropping it
    /// stops it. It can be taken again; the numbers of folders are then new.
    pub fn look(&mut self) -> Look<'_> {
        let going = match &mut self.inner {
            Inner::Files(archive) => {
                let (tell, hear) = mpsc::channel(AHEAD);
                let stop = StopOnDrop(Arc::default());
                let looked = Arc::clone(archive);
                let (archive, stopped) = (Arc::clone(archive), Arc::clone(&stop.0));
                let work = tokio::task::spawn_blocking(move || {
                    let mut archive = archive.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut tell = |found| tell.blocking_send(found).map_err(|_| Enough);
                    archive.look(&stopped, &mut tell)
                });
                Going::Files {
                    archive: looked,
                    hear,
                    work: Some(work),
                    _stop: stop,
                }
            }
            Inner::Outlook(outlook) => Going::Outlook(outlook, Box::new(outlook::Look::new())),
        };
        Look {
            going,
            is_over: false,
        }
    }

    /// Writes a message to `out`, as it is to be sent: with CRLF at the end of each line, and otherwise as it is.
    /// `out` is emptied before, and stands at the beginning of the message afterwards.
    ///
    /// The same message of the same file always gives the same bytes. After a call that failed or was dropped, `out`
    /// is of no use: after a dropped one, something may still be written to it, so the next message needs a new one.
    ///
    /// # Errors
    /// [`ReadError::is_about_message`] tells whether the next message may do. When the file is not the one any more
    /// that was looked at: [`OpenError::Changed`], whatever had been read by then.
    pub async fn read(&mut self, key: Key, out: &File) -> Result<Given, ReadError> {
        match &mut self.inner {
            Inner::Files(archive) => {
                let out = out.try_clone().map_err(ReadError::Output)?;
                on_files(archive, move |archive, stop| archive.read(key, &out, stop)).await?
            }
            Inner::Outlook(outlook) => outlook.read(key, out).await,
        }
    }

    /// Reads an event or a contact: the one at `at` of the calendar or address book with this number ([`Found::Items`]). Every event is as
    /// [`Item::event`](crate::items::Item::event) leaves it.
    ///
    /// # Errors
    /// As [`Source::read`].
    pub async fn read_item(
        &mut self,
        number: u32,
        at: u64,
        now: &ItemNow,
    ) -> Result<GivenItem, ReadError> {
        match &mut self.inner {
            Inner::Files(archive) => {
                let now = now.clone();
                on_files(archive, move |archive, _| {
                    archive.read_item(number, at, &now)
                })
                .await?
            }
            Inner::Outlook(outlook) => outlook.read_item(at, now).await,
        }
    }
}

/// A first look that is going on ([`Source::look`]).
pub struct Look<'a> {
    going: Going<'a>,
    is_over: bool,
}

enum Going<'a> {
    Files {
        archive: Arc<Mutex<Archive>>,
        hear: mpsc::Receiver<Found>,
        /// `None` once it was seen to end.
        work: Option<JoinHandle<Result<Losses, End>>>,
        _stop: StopOnDrop,
    },
    Outlook(&'a mut Outlook, Box<outlook::Look>),
}

impl fmt::Debug for Look<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Look").finish_non_exhaustive()
    }
}

impl Look<'_> {
    /// What was found next, or that this was all.
    ///
    /// # Errors
    /// When the source cannot be read any further, or changed while it was looked at. What was found is then of no
    /// use. After that, and after the end, [`OpenError::Over`].
    pub async fn next(&mut self) -> Result<Step, OpenError> {
        if self.is_over {
            return Err(OpenError::Over);
        }
        let step = self.go_on().await;
        self.is_over = !matches!(step, Ok(Step::Found(_)));
        step
    }

    async fn go_on(&mut self) -> Result<Step, OpenError> {
        let (kind, (roots, files, shelves), (labels, notes), losses) = match &mut self.going {
            Going::Outlook(source, look) => match look.next(source).await? {
                outlook::Next::Found(found) => return Ok(Step::Found(found)),
                outlook::Next::End(losses) => (
                    Kind::Outlook,
                    {
                        let (roots, files) = source.files();
                        (roots, files, Vec::new())
                    },
                    (Labels::default(), Vec::new()),
                    losses,
                ),
            },
            Going::Files {
                archive,
                hear,
                work,
                ..
            } => {
                if let Some(found) = hear.recv().await {
                    return Ok(Step::Found(found));
                }
                let work = work.take().ok_or(OpenError::Over)?;
                let losses = match work
                    .await
                    .map_err(|error| OpenError::Read(std::io::Error::other(error)))?
                {
                    Ok(losses) => losses,
                    Err(End::Failed(error)) => return Err(error),
                    // Only the drop of this says so.
                    Err(End::Enough) => return Err(OpenError::Over),
                };
                let files = on_files(archive, |archive, _| {
                    let files = (archive.roots(), archive.files(), archive.shelves());
                    (files, (archive.answers(), archive.notes()))
                });
                let (files, labels) = files.await?;
                (Kind::Files, files, labels, losses)
            }
        };
        let record = Record {
            roots,
            kind,
            files,
            labels,
            notes,
            shelves,
        };
        Ok(Step::End(Ended::new(record, losses)))
    }
}
