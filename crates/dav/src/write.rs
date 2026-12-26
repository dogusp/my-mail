//! Creating, changing, moving and deleting one event or contact.
//!
//! **Nothing is written over and nothing is done twice.** A new one is written only where nothing is (`If-None-Match`),
//! at an address chosen before; a change only over the version it was made from (`If-Match`). When an answer is lost, or
//! a server says that the version is another one, what is there is read, and three things can be so:
//!
//! | There is | It means |
//! | --- | --- |
//! | what was wished | it was done, by this call or an earlier one |
//! | what the change was made from | it was not done; it is sent again, over the version that is there now |
//! | anything else | somebody else changed it: [`Outcome::ChangedElsewhere`], and nothing is written |
//!
//! So every call can be made again with the same arguments, after a crash too, and that is how
//! [`DavError::OutcomeUnknown`] is settled.

use my_mail_ical::{Calendar, Contact};

use crate::answer::{Reasons, problem};
use crate::client::Dav;
use crate::collections::Collection;
use crate::error::{BadAnswer, DavError, Result};
use crate::file::{CALENDAR, File, Item, card_form, has_all, is_done, is_same, is_version, uid};
use crate::homes::Homes;
use crate::href::Href;
use crate::http::{Answer, Call};
use crate::service::Kind;
use crate::tell::{Choice, Plan, Telling, Told, plan};
use crate::xml::{self, Space, escape};

/// How often one change is sent in all.
const MAX_TRIES: usize = 3;
/// So many of those the server gives for a `UID` are looked at.
const MOST_ALIKE: usize = 5;

/// Something that was saved.
#[derive(Debug, Clone)]
pub struct Saved<F> {
    /// What the server has now: the truth, also where it differs from what was sent.
    pub item: Item<F>,
    /// Who was told about it.
    pub told: Told,
    /// Everything that was wished is there. A server that keeps less than it was given makes it `false`.
    pub is_as_wished: bool,
    /// The server took what was sent in place of exactly the version it was made from, or where nothing was, and said so to this very call.
    /// So nobody else wrote any of [`Self::item`]. Only who writes in the instant until it is read again is not told apart.
    pub is_only_ours: bool,
}

/// What became of a change.
#[derive(Debug, Clone)]
pub enum Outcome<F> {
    /// It is done.
    Saved(Box<Saved<F>>),
    /// Somebody else changed it since; this is what is there. Nothing was written.
    ChangedElsewhere(Box<Item<F>>),
    /// It is not there any more. Nothing was written.
    Gone,
}

/// What became of a deletion.
#[derive(Debug, Clone)]
pub enum Deleted<F> {
    /// It is gone.
    Done(Told),
    /// Somebody else changed it since; this is what is there. Nothing was deleted.
    ChangedElsewhere(Box<Item<F>>),
}

/// The last part of the address of something new, from an id unlike any other (a random UUID). It is stored before it
/// is used.
#[must_use]
pub fn name_for<F: File>(id: &str) -> String {
    match F::KIND {
        Kind::Calendars => format!("{id}.ics"),
        Kind::Contacts => format!("{id}.vcf"),
    }
}

/// What the server says beside "done".
#[derive(Default)]
struct Receipt {
    /// Where it is now, if elsewhere than asked.
    location: Option<String>,
    /// It gave the new version: it has it.
    has_version: bool,
}

/// What came of one request.
enum Sent {
    /// The server says that it was done.
    Done(Receipt),
    /// The version is another one, or something is there.
    Mismatch(DavError),
    /// There is nothing.
    Gone,
    /// Nobody knows.
    Unknown(DavError),
}

impl Sent {
    fn of(answer: &Answer) -> Result<Self> {
        Ok(match answer.status {
            201 | 204 => Self::Done(Receipt {
                location: answer.header("location").map(str::to_owned),
                has_version: answer.header("etag").is_some(),
            }),
            412 => Self::Mismatch(problem(answer)),
            404 | 410 => Self::Gone,
            // A deletion that went only halfway, or the server broke off somewhere on the way.
            200..=299 | 500 | 502 | 504..=506 | 508..=599 => Self::Unknown(problem(answer)),
            _ => return Err(problem(answer)),
        })
    }
}

impl Dav {
    async fn send(&self, call: Call) -> Result<Sent> {
        let answer = match self.once(call).await {
            Ok(answer) => answer,
            Err(failure) if failure.was_sent => return Ok(Sent::Unknown(failure.error)),
            Err(failure) => return Err(failure.error),
        };
        Sent::of(&answer)
    }

    /// What is at an address after something went wrong there. That nobody can say is an error of its own.
    async fn now<F: File>(&self, href: &Href, like: &F) -> Result<Option<Item<F>>> {
        match self.get(href, like.accept()).await {
            Ok(Ok(item)) => Ok(Some(item)),
            Err(DavError::NotFound) => self.nothing(href).await.map(|()| None),
            Ok(Err(_)) | Err(_) => Err(DavError::OutcomeUnknown),
        }
    }

    /// Makes sure that a `404` was no proxy's, whose server was away for a moment. With a calendar or an address book that somebody deleted,
    /// all in it went: then the list of those has to say so, or whoever asks about an event would hear for ever that nobody knows.
    async fn nothing(&self, href: &Href) -> Result<()> {
        let at = href.parent();
        let is_absent = match self.list(&at).await {
            Ok(list) => !list.contains(href),
            Err(DavError::NotFound) => self.is_absent(&at).await?,
            Err(_) => return Err(DavError::OutcomeUnknown),
        };
        if is_absent {
            Ok(())
        } else {
            Err(DavError::OutcomeUnknown)
        }
    }

    /// What the server made of something that was saved. It is always read again: servers add to what they are given, and
    /// not all of them say so. `None`: it can't be read, and nothing else proves that it is there.
    async fn saved<F: File>(&self, href: Href, receipt: &Receipt, wished: &F) -> Option<Item<F>> {
        match self.get(&href, wished.accept()).await {
            Ok(Ok(item)) => Some(item),
            // Without a version it is read again in the next round.
            _ if receipt.has_version => Some(Item {
                href,
                file: wished.clone(),
                version: None,
                listed: None,
                is_whole: true,
            }),
            _ => None,
        }
    }

    fn found<F: File>(item: Item<F>, plan: &Plan<F>, base: Option<&F>, wished: &F) -> Outcome<F> {
        Outcome::Saved(Box::new(Saved {
            told: plan.told(Some(&item.file), Some(wished)),
            is_as_wished: has_all(base, wished, &item.file),
            is_only_ours: false,
            item,
        }))
    }

    /// Marks what the server said to have taken just now.
    fn only_ours<F>(mut outcome: Outcome<F>) -> Outcome<F> {
        if let Outcome::Saved(saved) = &mut outcome {
            saved.is_only_ours = true;
        }
        outcome
    }

    fn check_size(at: Option<&Collection>, text: &str) -> Result<()> {
        match at.and_then(|at| at.max_size) {
            Some(limit) if text.len() as u64 > limit => {
                Err(DavError::TooLarge { limit: Some(limit) })
            }
            _ => Ok(()),
        }
    }

    /// Saves something new. `name` ([`name_for`]) and the `UID` in the file are chosen and stored before the first call.
    ///
    /// [`Outcome::ChangedElsewhere`] here means that the same event or contact is there already and says something else.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`]: the same call again finds out. Nothing is made twice, nobody invited twice.
    pub async fn create<F: File>(
        &self,
        homes: &Homes,
        at: &Collection,
        name: &str,
        file: &F,
        telling: Telling,
    ) -> Result<Outcome<F>> {
        let href = place(at, name)
            .filter(|_| F::KIND == self.kind())
            .ok_or(DavError::Unsupported)?;
        let plan = plan(homes, None, Some(file), telling)?;
        let wished = plan.file.as_ref().unwrap_or(file);
        let text = wished.write();
        Self::check_size(Some(at), &text)?;
        let call = Call::new("PUT", href.url())
            .lone()
            .header("if-none-match", "*")
            .body(text, F::MEDIA);
        let mut last = DavError::OutcomeUnknown;
        // Whether an earlier try of this call may have made it. Under another name than ours the time stamps alone prove
        // nothing: it can be an older copy of the same event, from another program.
        let mut may_be_done = false;
        let is_ours = |item: &Item<F>, may_be_done: bool| {
            if item.href == href || may_be_done {
                is_done(None, wished, &item.file)
            } else {
                has_all(None, wished, &item.file)
            }
        };
        for _ in 0..MAX_TRIES {
            let sent = match self.send_new(call.clone(), &at.href).await? {
                Ok(sent) => sent,
                Err(other) => {
                    // The server has an event with this `UID` under another name.
                    return Ok(match self.now(&other, wished).await? {
                        Some(item)
                            if item.uid() == wished.identity() && is_ours(&item, may_be_done) =>
                        {
                            Self::found(item, &plan, None, wished)
                        }
                        Some(item) => Outcome::ChangedElsewhere(Box::new(item)),
                        None => return Err(DavError::OutcomeUnknown),
                    });
                }
            };
            let is_mismatch = matches!(sent, Sent::Mismatch(_));
            may_be_done |= matches!(sent, Sent::Unknown(_));
            last = match sent {
                Sent::Done(receipt) => {
                    let href = receipt
                        .location
                        .as_deref()
                        .and_then(|location| self.resolve(href.url(), location).ok())
                        .filter(|moved| moved.is_in(&at.href))
                        .unwrap_or_else(|| href.clone());
                    let item = match self.saved(href, &receipt, wished).await {
                        Some(item) => Some(item),
                        // It could have another name now.
                        None => self.with_uid(at, wished).await?,
                    };
                    let item = item.ok_or(DavError::OutcomeUnknown)?;
                    return Ok(Self::only_ours(Self::found(item, &plan, None, wished)));
                }
                // The calendar is not there.
                Sent::Gone => return Err(DavError::NotFound),
                Sent::Mismatch(error) | Sent::Unknown(error) => error,
            };
            let there = match self.now(&href, wished).await? {
                Some(item) => Some(item),
                None if is_mismatch => return Err(last),
                None => self.with_uid(at, wished).await?,
            };
            match there {
                Some(item) if is_ours(&item, may_be_done) => {
                    return Ok(Self::found(item, &plan, None, wished));
                }
                Some(item) => return Ok(Outcome::ChangedElsewhere(Box::new(item))),
                // Nothing came of it.
                None if matches!(last, DavError::Busy { .. }) => return Err(last),
                None => {}
            }
        }
        Err(last)
    }

    /// Sends something new. `Err` is the address of one with the same `UID`.
    async fn send_new(&self, call: Call, at: &Href) -> Result<std::result::Result<Sent, Href>> {
        let answer = match self.once(call).await {
            Ok(answer) => answer,
            Err(failure) if failure.was_sent => return Ok(Ok(Sent::Unknown(failure.error))),
            Err(failure) => return Err(failure.error),
        };
        if matches!(answer.status, 403 | 409 | 412) {
            let reasons = Reasons::read(&answer);
            if (reasons.has("no-uid-conflict") || reasons.has("unique-scheduling-object-resource"))
                && let Some(href) = reasons.href
                && let Ok(href) = self.resolve(at.url(), &href)
            {
                return Ok(Err(href));
            }
        }
        Sent::of(&answer).map(Ok)
    }

    /// Looks for one by its `UID`: a server may have given it another name. One that knows no such question has nothing
    /// to say; the name chosen beforehand still keeps it from being there twice.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`] when it was not the server that answered, or nobody: it could be there.
    async fn with_uid<F: File>(&self, at: &Collection, wished: &F) -> Result<Option<Item<F>>> {
        match self
            .look_for_uid(at, &wished.identity(), wished.accept())
            .await
        {
            Ok((found, _)) => Ok(found),
            Err(
                DavError::Refused { .. }
                | DavError::Forbidden(_)
                | DavError::Unsupported
                | DavError::Server(_),
            ) => Ok(None),
            Err(_) => Err(DavError::OutcomeUnknown),
        }
    }

    /// The file with this `UID`, whatever its name; `None` when the server finds none.
    ///
    /// # Errors
    /// [`DavError::Unsupported`] when the server knows no such question, and any other: whether there is one is not known.
    /// [`BadAnswer::Incomplete`] when not everything it named was looked at.
    pub async fn event_with_uid(
        &self,
        at: &Collection,
        uid: &str,
    ) -> Result<Option<Item<Calendar>>> {
        self.with_this_uid(at, uid, CALENDAR).await
    }

    async fn with_this_uid<F: File>(
        &self,
        at: &Collection,
        uid: &str,
        accept: &'static str,
    ) -> Result<Option<Item<F>>> {
        match self.look_for_uid(at, uid, accept).await {
            Ok((None, Some(error))) => Err(error),
            Ok((found, _)) => Ok(found),
            Err(DavError::Refused { .. } | DavError::Forbidden(_)) => Err(DavError::Unsupported),
            Err(error) => Err(error),
        }
    }

    /// The card with this `UID`, whatever its name: [`event_with_uid`](Self::event_with_uid) for address books.
    ///
    /// # Errors
    /// As [`event_with_uid`](Self::event_with_uid).
    pub async fn card_with_uid(&self, at: &Collection, uid: &str) -> Result<Option<Item<Contact>>> {
        self.with_this_uid(at, uid, card_form(false)).await
    }

    /// The one with this `UID`, and what kept one that matches from being read.
    async fn look_for_uid<F: File>(
        &self,
        at: &Collection,
        uid: &str,
        accept: &'static str,
    ) -> Result<(Option<Item<F>>, Option<DavError>)> {
        let text = escape(uid);
        let (root, filter) = match F::KIND {
            Kind::Calendars => (
                "C:calendar-query",
                format!(
                    "<C:filter><C:comp-filter name=\"VCALENDAR\"><C:comp-filter name=\"VEVENT\"><C:prop-filter name=\"UID\">\
                     <C:text-match collation=\"i;octet\">{text}</C:text-match></C:prop-filter></C:comp-filter>\
                     </C:comp-filter></C:filter>"
                ),
            ),
            Kind::Contacts => (
                "A:addressbook-query",
                format!(
                    "<A:filter><A:prop-filter name=\"UID\"><A:text-match match-type=\"equals\">{text}</A:text-match>\
                     </A:prop-filter></A:filter>"
                ),
            ),
        };
        let call = Call::new("REPORT", at.href.url())
            .depth("1")
            .xml(xml::document(
                root,
                &format!("<D:prop><D:getetag/></D:prop>{filter}"),
            ));
        let multi = self.listing(call).await?;
        let base = multi.base.as_ref().ok_or(BadAnswer::Incomplete)?;
        let mut unread = None;
        // `507`: the list was cut short.
        if multi.unreadable > 0 || multi.replies.iter().any(|reply| reply.status == Some(507)) {
            unread = Some(BadAnswer::Incomplete.into());
        }
        // A match is a part of the text at some servers, so each is looked at.
        for (looked_at, reply) in multi
            .replies
            .iter()
            .filter(|reply| reply.is_there() && reply.property(Space::Dav, "getetag").is_some())
            .enumerate()
        {
            if looked_at == MOST_ALIKE {
                unread = Some(BadAnswer::Incomplete.into());
                break;
            }
            let Ok(href) = self.resolve(base, &reply.href) else {
                unread = Some(BadAnswer::Incomplete.into());
                continue;
            };
            match self.get::<F>(&href, accept).await {
                Ok(Ok(item)) if item.uid() == uid => return Ok((Some(item), None)),
                Ok(Ok(_)) => {}
                Ok(Err(_)) => unread = Some(BadAnswer::Malformed.into()),
                Err(error) => unread = Some(error),
            }
        }
        Ok((None, unread))
    }

    /// Changes one. `item` is what the change was made from, `file` a changed copy of its file.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`]: the same call again finds out. [`DavError::NotReadWhole`] and
    /// [`DavError::NoVersion`] when it can't be changed without a loss.
    pub async fn change<F: File>(
        &self,
        homes: &Homes,
        at: &Collection,
        item: &Item<F>,
        file: &F,
        telling: Telling,
    ) -> Result<Outcome<F>> {
        self.try_change(homes, at, item, file, telling, &mut false)
            .await
    }

    /// As [`change`](Self::change). `is_unsure` becomes true once a request went out of which nobody knows what came: then even an error
    /// that is a refusal says nothing of that one.
    async fn try_change<F: File>(
        &self,
        homes: &Homes,
        at: &Collection,
        item: &Item<F>,
        file: &F,
        telling: Telling,
        is_unsure: &mut bool,
    ) -> Result<Outcome<F>> {
        if !item.is_whole {
            return Err(DavError::NotReadWhole);
        }
        if F::KIND != self.kind() || !item.href.is_in(&at.href) {
            return Err(DavError::Unsupported);
        }
        let plan = plan(homes, Some(&item.file), Some(file), telling)?;
        let wished = plan.file.as_ref().unwrap_or(file);
        let text = wished.write();
        Self::check_size(Some(at), &text)?;
        let base = Some(&item.file);
        let mut version = item.version.clone();
        let mut last = DavError::NoVersion;
        for _ in 0..MAX_TRIES {
            let call = Call::new("PUT", item.href.url())
                .lone()
                .body(text.clone(), F::MEDIA);
            if let Some(call) = version
                .as_deref()
                .and_then(|version| call.if_match(version))
            {
                let sent = match self.send(call).await {
                    Ok(sent) => sent,
                    // Where the calendar went too, servers say this to a `PUT` and not `404` (RFC 4918 §9.7.1).
                    Err(error @ DavError::Refused { status: 409, .. }) => {
                        return match self.nothing(&item.href).await {
                            Ok(()) => Ok(Outcome::Gone),
                            Err(_) => Err(error),
                        };
                    }
                    Err(error) => return Err(error),
                };
                last = match sent {
                    Sent::Done(receipt) => {
                        let now = self
                            .saved(item.href.clone(), &receipt, wished)
                            .await
                            .ok_or(DavError::OutcomeUnknown)?;
                        return Ok(Self::only_ours(Self::found(now, &plan, base, wished)));
                    }
                    Sent::Gone => {
                        self.nothing(&item.href).await?;
                        return Ok(Outcome::Gone);
                    }
                    Sent::Mismatch(error) => error,
                    Sent::Unknown(error) => {
                        *is_unsure = true;
                        error
                    }
                };
            }
            let Some(now) = self.now(&item.href, wished).await? else {
                return Ok(Outcome::Gone);
            };
            if is_done(base, wished, &now.file) {
                return Ok(Self::found(now, &plan, base, wished));
            }
            if !is_same(&item.file, &now.file) {
                return Ok(Outcome::ChangedElsewhere(Box::new(now)));
            }
            if matches!(last, DavError::Busy { .. }) {
                return Err(last);
            }
            version = Some(next_version(version.as_deref(), now.version)?);
        }
        Err(last)
    }

    /// Deletes one. `item` is what the user saw when they deleted it.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`]: the same call again finds out. [`DavError::WouldTell`]: it is a meeting the user
    /// holds, and deleting it is a cancellation.
    pub async fn delete<F: File>(
        &self,
        homes: &Homes,
        item: &Item<F>,
        telling: Telling,
    ) -> Result<Deleted<F>> {
        let plan = plan(homes, Some(&item.file), None, telling)?;
        let done = || Ok(Deleted::Done(plan.told(None, None)));
        let mut version = item.version.clone();
        let mut last = DavError::NoVersion;
        for _ in 0..MAX_TRIES {
            let call = Call::new("DELETE", item.href.url()).lone();
            if let Some(mut call) = version
                .as_deref()
                .and_then(|version| call.if_match(version))
            {
                if plan.is_silent {
                    call = call.header("schedule-reply", "F");
                }
                last = match self.send(call).await? {
                    Sent::Done(_) => return done(),
                    Sent::Gone => {
                        self.nothing(&item.href).await?;
                        return done();
                    }
                    Sent::Mismatch(error) | Sent::Unknown(error) => error,
                };
            }
            // One that can't be read is not what the user saw.
            let Some(now) = self.now(&item.href, &item.file).await? else {
                return done();
            };
            if !is_same(&item.file, &now.file) {
                return Ok(Deleted::ChangedElsewhere(Box::new(now)));
            }
            if matches!(last, DavError::Busy { .. }) {
                return Err(last);
            }
            version = Some(next_version(version.as_deref(), now.version)?);
        }
        Err(last)
    }

    /// Moves one to another calendar or address book of the same account. `name` as for [`create`](Self::create), chosen
    /// and stored before.
    ///
    /// Nobody is told: it is the same meeting. Where the server can't move, it is copied first and then deleted, so that a
    /// failure leaves it twice and not missing; the same call again puts that right.
    ///
    /// # Errors
    /// [`DavError::Unsupported`] when the server can't move and would take a copy of a meeting for a new one.
    /// [`DavError::OutcomeUnknown`]: the same call again finds out.
    pub async fn move_to<F: File>(
        &self,
        homes: &Homes,
        item: &Item<F>,
        to: &Collection,
        name: &str,
    ) -> Result<Outcome<F>> {
        if !item.is_whole {
            return Err(DavError::NotReadWhole);
        }
        let target = place(to, name)
            .filter(|_| F::KIND == self.kind())
            .ok_or(DavError::Unsupported)?;
        let quiet = Plan {
            own: Vec::new(),
            file: None,
            by: crate::tell::By::Nobody,
            is_silent: false,
        };
        let mut version = item.version.clone();
        let mut last = DavError::NoVersion;
        for _ in 0..MAX_TRIES {
            let call = Call::new("MOVE", item.href.url())
                .lone()
                .header("destination", target.as_str())
                .header("overwrite", "F");
            if let Some(call) = version
                .as_deref()
                .and_then(|version| call.if_match(version))
            {
                if target.url().host() != item.href.url().host() {
                    return self.copy_and_delete(homes, item, to, name).await;
                }
                last = match self.send(call).await {
                    Ok(Sent::Done(receipt)) => {
                        let there = self
                            .saved(target, &receipt, &item.file)
                            .await
                            .ok_or(DavError::OutcomeUnknown)?;
                        return Ok(Self::found(there, &quiet, Some(&item.file), &item.file));
                    }
                    Ok(Sent::Gone | Sent::Mismatch(_)) => DavError::OutcomeUnknown,
                    Ok(Sent::Unknown(error)) => error,
                    Err(
                        DavError::Unsupported | DavError::Refused { .. } | DavError::Forbidden(_),
                    ) => {
                        return self.copy_and_delete(homes, item, to, name).await;
                    }
                    Err(error) => return Err(error),
                };
            }
            let here = self.now(&item.href, &item.file).await?;
            let there = self.now(&target, &item.file).await?;
            match (here, there) {
                // It is done, now or before.
                (None, Some(there)) if there.uid() == item.uid() => {
                    return Ok(Self::found(there, &quiet, Some(&item.file), &item.file));
                }
                (None, _) => return Ok(Outcome::Gone),
                (Some(here), _) if !is_same(&item.file, &here.file) => {
                    return Ok(Outcome::ChangedElsewhere(Box::new(here)));
                }
                // The copy of an earlier try.
                (Some(_), Some(there)) if is_same(&item.file, &there.file) => {
                    return self.copy_and_delete(homes, item, to, name).await;
                }
                (Some(_), Some(there)) => return Ok(Outcome::ChangedElsewhere(Box::new(there))),
                (Some(here), None) => {
                    if matches!(last, DavError::Busy { .. }) {
                        return Err(last);
                    }
                    version = Some(next_version(version.as_deref(), here.version)?);
                }
            }
        }
        // "The destination is at another server" (RFC 4918 9.9.4), says one that knows only its name behind the proxy, each
        // time. It did not move, as was just seen.
        if last == DavError::Server(502) {
            return self.copy_and_delete(homes, item, to, name).await;
        }
        Err(last)
    }

    async fn copy_and_delete<F: File>(
        &self,
        homes: &Homes,
        item: &Item<F>,
        to: &Collection,
        name: &str,
    ) -> Result<Outcome<F>> {
        // For a server that tells people, the copy is a new meeting and the deletion a cancellation.
        let is_heard = match plan(homes, Some(&item.file), None, Telling::Nobody) {
            Ok(_) => false,
            Err(DavError::WouldTell | DavError::InvitationsUndecided { .. }) => true,
            Err(error) => return Err(error),
        };
        if is_heard {
            return Err(DavError::Unsupported);
        }
        match plan(
            homes,
            None,
            Some(&item.file),
            Telling::Chosen(Choice::ByMail),
        ) {
            Ok(plan) if plan.by != crate::tell::By::Server => {}
            Ok(_) => return Err(DavError::Unsupported),
            Err(error) => return Err(error),
        }
        let copy = match self
            .create(homes, to, name, &item.file, Telling::Nobody)
            .await?
        {
            Outcome::Saved(copy) => copy,
            other => return Ok(other),
        };
        let Ok(deleted) = self.delete(homes, item, Telling::Nobody).await else {
            return Err(DavError::OutcomeUnknown);
        };
        match deleted {
            Deleted::Done(_) => Ok(Outcome::Saved(copy)),
            Deleted::ChangedElsewhere(now) => {
                // The copy is of what was there before.
                self.take_back(homes, &copy.item).await?;
                Ok(Outcome::ChangedElsewhere(now))
            }
        }
    }

    /// Deletes what this call or an earlier one made, unless somebody changed it since.
    pub(crate) async fn take_back<F: File>(&self, homes: &Homes, item: &Item<F>) -> Result<()> {
        // Whoever was told that it is there has to hear that it is not.
        match self
            .delete(homes, item, Telling::Chosen(Choice::ByMail))
            .await
        {
            Ok(_) => Ok(()),
            Err(_) => Err(DavError::OutcomeUnknown),
        }
    }
}

/// The address of something new. Only plain names: servers don't agree about what is escaped in one.
fn place(at: &Collection, name: &str) -> Option<Href> {
    let is_plain = name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.@".contains(&byte));
    (is_plain && !name.starts_with('.') && (1..=255).contains(&name.len()))
        .then(|| at.href.inside(name))
        .filter(|href| href.is_in(&at.href))
}

/// The version to write over, once it is known that what is there is what the change was made from.
fn next_version(old: Option<&str>, now: Option<String>) -> Result<String> {
    let now = now.ok_or(DavError::NoVersion)?;
    // A weak version never matches (RFC 9110 13.1.1). A proxy that packs answers makes strong ones weak; without the
    // mark it is the server's own again.
    if old == Some(&*now)
        && let Some(strong) = now.strip_prefix("W/")
    {
        return Ok(strong.to_owned());
    }
    Ok(now)
}

/// What became of "this one and all later ones".
#[derive(Debug, Clone)]
pub enum Split {
    /// There are two series now.
    Done {
        /// The one that ends.
        before: Box<Saved<Calendar>>,
        /// The new one.
        after: Box<Saved<Calendar>>,
    },
    /// Somebody else changed the series since. There is no second one, unless the series was ended before that or somebody changed the
    /// second one too.
    ChangedElsewhere {
        /// What is there.
        now: Box<Item<Calendar>>,
        /// A second one was made, by this call or an earlier one, and is deleted again.
        is_taken_back: bool,
    },
    /// The series is not there any more. A second one an earlier call made stays: it may be the only one that has these meetings.
    Gone,
    /// The server refused a part of it for good, and the old series goes on: as it was, or as somebody else has it since.
    Refused {
        /// Why.
        error: DavError,
        /// What became of the new one.
        second: Second,
    },
}

/// What became of the new series when a cut was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Second {
    /// There is none, and there was none.
    Missing,
    /// It was made, by this call or an earlier one, and is deleted again. This is who heard of it, and then of its end.
    TakenBack(Told),
    /// It stays, as somebody changed it since or it can't be deleted, or nobody can say whether it is there. All later meetings can be there
    /// twice.
    Unsure,
}

/// What a cut works on.
struct Cut<'a> {
    homes: &'a Homes,
    at: &'a Collection,
    /// The old series, as the user saw it.
    item: &'a Item<Calendar>,
    /// Where the new one goes.
    second: &'a Href,
    /// The new one as it is sent, with the marks for whoever tells the people.
    wished: &'a Calendar,
}

impl Dav {
    /// Writes a series that was cut in two (`Series::split_at` of `crates/ical`): first the new one, then the end of the
    /// old one. In that order a failure leaves meetings twice, never missing. When a part is refused for good the new one is deleted again
    /// ([`Split::Refused`]), but never after a request nobody knows the outcome of: the old one may have ended by it.
    ///
    /// `before` and `after` are the two parts, `name` is that of the new one ([`name_for`]). All of them and `item` are
    /// stored before the first call.
    ///
    /// # Errors
    /// After any error **the same call** finds out what is there and goes on from it.
    #[allow(
        clippy::too_many_arguments,
        reason = "what is stored for a second call, each by its name"
    )]
    pub async fn split(
        &self,
        homes: &Homes,
        at: &Collection,
        item: &Item<Calendar>,
        before: &Calendar,
        after: &Calendar,
        name: &str,
        telling: Telling,
    ) -> Result<Split> {
        // What will be refused is refused before anything is written.
        if !item.is_whole {
            return Err(DavError::NotReadWhole);
        }
        plan(homes, Some(&item.file), Some(before), telling)?;
        let later = plan(homes, None, Some(after), telling)?;
        let second = place(at, name).ok_or(DavError::Unsupported)?;
        let now = match self.get::<Calendar>(&item.href, CALENDAR).await {
            Ok(Ok(now)) => Some(now),
            Ok(Err(_)) => return Err(DavError::NotReadWhole),
            Err(DavError::NotFound) => {
                self.nothing(&item.href).await?;
                None
            }
            Err(error) => return Err(error),
        };
        let cut = Cut {
            homes,
            at,
            item,
            second: &second,
            wished: later.file.as_ref().unwrap_or(after),
        };
        let is_ended = now
            .as_ref()
            .is_some_and(|now| is_done(Some(&item.file), before, &now.file));
        let is_untouched = now
            .as_ref()
            .is_some_and(|now| is_same(&item.file, &now.file));
        if !is_ended && !is_untouched {
            // Somebody was faster, before this call or between two of them. What was made goes only where the series was just seen and
            // still has the meetings from the cut on: by the rule it had. A database put back can ask for a cut that ended long ago.
            let goes_on = now
                .as_ref()
                .is_some_and(|now| rules(&now.file) == rules(&item.file));
            if goes_on && let Some(now) = now {
                let made = match self.look(&second).await {
                    Ok(made) => made,
                    Err(error) => return stays_unseen(error),
                };
                let changed = |is_taken_back| Split::ChangedElsewhere {
                    now: Box::new(now),
                    is_taken_back,
                };
                // With the marks for whoever tells the people, as it was written.
                return match made.filter(|made| is_same(cut.wished, &made.file)) {
                    Some(made) => self.end_without(homes, &made, changed).await,
                    None => Ok(changed(false)),
                };
            }
            return Ok(now.map_or(Split::Gone, changed_elsewhere));
        }
        if is_ended
            && !is_untouched
            && let Some(now) = now
        {
            match self.look(&second).await {
                Ok(Some(_)) => {}
                // The new one is made before the old one ends, so it was there, and somebody deleted it. Nobody is invited to it again.
                Ok(None) => return Ok(changed_elsewhere(now)),
                Err(error) => return stays_unseen(error),
            }
        }
        let made = match self.create(homes, at, name, after, telling).await {
            Ok(made) => made,
            Err(error) => return self.give_up(&cut, None, error).await,
        };
        let made = match made {
            Outcome::Saved(made) => made,
            Outcome::ChangedElsewhere(other) if other.uid() != uid(after) => {
                return Err(DavError::NameTaken);
            }
            // It was made by an earlier call, and somebody changed it since. It is there.
            Outcome::ChangedElsewhere(item) => Box::new(Saved {
                told: later.told(Some(&item.file), Some(cut.wished)),
                item: *item,
                is_as_wished: false,
                is_only_ours: false,
            }),
            Outcome::Gone => return Err(DavError::NotFound),
        };
        // This call saw the whole series as it was, so the cut never ended, and what is still as it was made is no more than its first half.
        let is_ours = is_untouched && made.is_as_wished;
        let mut is_unsure = false;
        let changed = self.try_change(homes, at, item, before, telling, &mut is_unsure);
        let changed = match changed.await {
            Ok(changed) => changed,
            Err(error) if is_unsure && error.is_final() => return Err(DavError::OutcomeUnknown),
            Err(error) => return self.give_up(&cut, Some(&made), error).await,
        };
        match changed {
            Outcome::Saved(before) => Ok(Split::Done {
                before,
                after: made,
            }),
            Outcome::ChangedElsewhere(now) if is_ours => {
                let changed = |is_taken_back| Split::ChangedElsewhere { now, is_taken_back };
                self.end_without(homes, &made.item, changed).await
            }
            Outcome::ChangedElsewhere(now) => Ok(changed_elsewhere(*now)),
            Outcome::Gone if is_ours => self.end_without(homes, &made.item, |_| Split::Gone).await,
            Outcome::Gone => Ok(Split::Gone),
        }
    }

    /// Which version of the new series a cut that was handed out before is made with. An earlier call may have made it and deleted it again,
    /// and its guests heard of both: to their programs the same version once more is an old message (RFC 5546 2.1.5). So when it is not
    /// there `later` is sent, which says the same with a higher `SEQUENCE`; and what is there is asked for as it was sent.
    ///
    /// # Errors
    /// While the server is only away or busy. What it refuses to show for good is left to [`Dav::split`].
    pub async fn version_to_split<'a>(
        &self,
        at: &Collection,
        name: &str,
        after: &'a Calendar,
        later: &'a Calendar,
    ) -> Result<&'a Calendar> {
        let second = place(at, name).ok_or(DavError::Unsupported)?;
        match self.look(&second).await {
            Ok(None) => Ok(later),
            Ok(Some(there)) => Ok(if is_version(later, &there.file) {
                later
            } else {
                after
            }),
            Err(error) if error.is_final() => Ok(after),
            Err(error) => Err(error),
        }
    }

    /// Deletes the new series again, as the old one is another one by now or gone, and somebody has to be told so: `outcome`, by whether the
    /// new one went. When that is refused for good both are there.
    async fn end_without(
        &self,
        homes: &Homes,
        made: &Item<Calendar>,
        outcome: impl FnOnce(bool) -> Split,
    ) -> Result<Split> {
        // Whoever was told that it is there has to hear that it is not.
        let telling = Telling::Chosen(Choice::ByMail);
        match self.delete(homes, made, telling).await {
            Ok(Deleted::Done(_)) => Ok(outcome(true)),
            // Somebody works with it.
            Ok(Deleted::ChangedElsewhere(_)) => Ok(outcome(false)),
            Err(error) => stays_unseen(error),
        }
    }

    /// What is at the address of a series. A lasting refusal to show it is told as one, and never becomes an outcome that is looked into for ever.
    async fn look(&self, href: &Href) -> Result<Option<Item<Calendar>>> {
        match self.get(href, CALENDAR).await {
            Ok(Ok(item)) => Ok(Some(item)),
            Ok(Err(_)) => Err(BadAnswer::Malformed.into()),
            Err(DavError::NotFound) => self.nothing(href).await.map(|()| None),
            Err(error) => Err(error),
        }
    }

    /// `error` stopped a cut, and no request went out that could have ended the old series unheard. When it was refused for good the new one
    /// is deleted again, or the user would have all later meetings twice. `made` is the new one, where this call got as far as that.
    async fn give_up(
        &self,
        cut: &Cut<'_>,
        made: Option<&Saved<Calendar>>,
        error: DavError,
    ) -> Result<Split> {
        if !error.is_final() {
            return Err(error);
        }
        let second = self.take_second_back(cut, made).await?;
        Ok(Split::Refused { error, second })
    }

    /// Deletes the new series again, when it is as it was made and the old one still has the meetings from the cut on.
    async fn take_second_back(
        &self,
        cut: &Cut<'_>,
        made: Option<&Saved<Calendar>>,
    ) -> Result<Second> {
        let there = match self.second_now(cut, made).await {
            Ok(Some(there)) if there.uid() == uid(cut.wished) => there,
            Ok(_) => return Ok(Second::Missing),
            Err(error) if error.is_final() => return Ok(Second::Unsure),
            Err(_) => return Err(DavError::OutcomeUnknown),
        };
        // A server may write what it is given in its own way. Only of what this very call was told to be saved is it known what that is.
        let as_made = match made {
            Some(made) if made.is_only_ours => &made.item.file,
            _ => cut.wished,
        };
        if !is_same(as_made, &there.file) {
            return Ok(Second::Unsure);
        }
        // Right before the new one goes: whoever ended or deleted the old one since would lose these meetings.
        let old = match self.look(&cut.item.href).await {
            Ok(old) => old,
            Err(error) if error.is_final() => return Ok(Second::Unsure),
            Err(_) => return Err(DavError::OutcomeUnknown),
        };
        if !old.is_some_and(|old| is_same(&cut.item.file, &old.file)) {
            return Ok(Second::Unsure);
        }
        // Whoever was told that it is there has to hear that it is not.
        let telling = Telling::Chosen(Choice::ByMail);
        match self.delete(cut.homes, &there, telling).await {
            Ok(Deleted::Done(told)) => Ok(Second::TakenBack(match made {
                Some(made) if made.told == Told::Unknown => Told::Unknown,
                _ => told,
            })),
            Ok(Deleted::ChangedElsewhere(_)) => Ok(Second::Unsure),
            Err(error) if error.is_final() => Ok(Second::Unsure),
            Err(_) => Err(DavError::OutcomeUnknown),
        }
    }

    /// The new series as it is now, wherever the server put it.
    async fn second_now(
        &self,
        cut: &Cut<'_>,
        made: Option<&Saved<Calendar>>,
    ) -> Result<Option<Item<Calendar>>> {
        let href = made.map_or(cut.second, |made| &made.item.href);
        match self.look(href).await? {
            Some(item) => Ok(Some(item)),
            // An earlier call may have made it, and the server have given it another name.
            None => self.with_uid(cut.at, cut.wished).await,
        }
    }
}

fn changed_elsewhere(now: Item<Calendar>) -> Split {
    Split::ChangedElsewhere {
        now: Box::new(now),
        is_taken_back: false,
    }
}

/// The new series could not be looked at or deleted while the old one goes on: for good, so that all later meetings can be there twice, or
/// only for now.
fn stays_unseen(error: DavError) -> Result<Split> {
    if error.is_final() {
        return Ok(Split::Refused {
            error,
            second: Second::Unsure,
        });
    }
    Err(DavError::OutcomeUnknown)
}

/// What a series repeats by.
fn rules(file: &Calendar) -> Vec<my_mail_ical::Rule> {
    let mut masters = file.series.iter().filter_map(|series| series.master());
    let repeats = masters.next().map(my_mail_ical::Event::repeats);
    repeats.map(|repeats| repeats.rules).unwrap_or_default()
}
