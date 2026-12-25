//! What came by mail about a meeting goes into the calendar ([`EventWork::Take`]).
//!
//! - **The file at the server decides**, not what the user saw: the message is judged against it, and it is replaced only as long
//!   as it is that very file (`If-Match`). When somebody was faster, the message is judged once more, against theirs.
//! - **Nothing is taken by itself unless the sender is proven** and says what is theirs to say. Neither is a meeting the calendar does
//!   not have, whoever invites: anybody can.
//! - **What nobody could prove is marked as such** (`X-MY-MAIL-UNPROVED`): it is judged as if somebody else had sent it, so that the
//!   organiser's own next word prevails whatever numbers a stranger wrote.
//! - **What came by mail is answered by mail**: the server is told to leave the organiser alone, and the outcome says that the mail is
//!   still to be sent. What the server itself put there is answered through it.

use my_mail_dav::{Choice, Collection, DavError, Deleted, Homes, Item, Outcome, Telling, name_for};
use my_mail_ical::{
    Address, Calendar, Event, FromAttendee, Ignored, Known, Message, Method, Parties, SentBy,
    Series, Status, Verdict,
};
use my_mail_model::{
    Answer, CameByMail, EventCall, EventField, EventNews, EventOutcome, EventSaved, EventWork,
    NewItemKey, RemoteId, Reply, TakenBy, Told,
};

use super::{CalDav, LOOKS, Writer, remote_id, telling, told, told_before};
use crate::calendar::error::{CalendarError, Refusal};

const NO_MESSAGE: Refusal = Refusal::Invalid("no message about a meeting");

/// What a message comes to for a file.
enum Judged {
    /// The file is to say this.
    Write(Box<Calendar>),
    /// A meeting that was declined leaves the calendar, as at Exchange.
    Leave,
    /// It says all of it.
    Nothing,
    /// It is not what the user agreed to any more, or not for the sender to say.
    Other,
}

/// A mail about a meeting, on its way into the calendar.
struct Taking<'a> {
    key: &'a NewItemKey,
    message: Message,
    came: &'a CameByMail,
    from: Address,
    is_checked: bool,
    by: TakenBy,
    answer: Option<&'a Reply>,
}

/// Whether my-mail tells the organiser by mail what the user does with the meeting. It is so for every event of a file or for none.
#[must_use]
pub fn is_answered_by_mail(series: &Series) -> bool {
    let mut events = series.events().filter(|event| event.organizer().is_some());
    events.any(|event| !event.server_tells_the_organizer())
}

/// The file an event is in.
fn file_of(id: &RemoteId) -> Option<RemoteId> {
    remote_id(id.as_str().split('#').next()?)
}

impl<'a> Taking<'a> {
    fn of(call: &'a EventCall) -> Result<Self, Refusal> {
        let EventWork::Take {
            key,
            came,
            from,
            is_checked,
            by,
            answer,
            ..
        } = &call.work
        else {
            return Err(Refusal::Kept);
        };
        let message = Message::read(came.text.as_bytes()).map_err(|_| NO_MESSAGE)?;
        let message = message.ok_or(NO_MESSAGE)?;
        // What is missing at its end could be another day, and of several nobody said which is meant.
        if message.calendar.is_cut()
            || message.calendar.series.len() != 1
            || message.method == Method::Publish
        {
            return Err(NO_MESSAGE);
        }
        Ok(Self {
            key,
            message,
            came,
            from: Address::mailbox(from.as_str()),
            is_checked: *is_checked,
            by: *by,
            answer: answer.as_ref(),
        })
    }

    /// What the server is told about the people of `series`. Only an answer is for anybody's ears, and where the mail is my-mail's to
    /// send nobody has to be asked who sends it.
    fn telling(&self, call: &EventCall, series: Option<&Series>) -> Telling {
        if self.answer.is_none() || !call.telling.is_wanted() {
            Telling::Nobody
        } else if series.is_some_and(is_answered_by_mail) {
            Telling::Chosen(Choice::ByMail)
        } else {
            telling(call.telling)
        }
    }

    fn uid(&self) -> String {
        let series = self.message.calendar.series.first();
        series.map(Series::uid).unwrap_or_default()
    }

    fn series(&self) -> Result<&Series, Refusal> {
        self.message.calendar.series.first().ok_or(Refusal::Kept)
    }

    fn known(&self, held: Option<&Series>) -> Option<Known> {
        let delegates = self.came.delegates.iter();
        let delegates = delegates.map(|one| my_mail_ical::Delegate {
            who: Address::mailbox(one.who.as_str()),
            them: Address::mailbox(one.them.as_str()),
        });
        held.map(|series| Known {
            series: series.clone(),
            delegates: delegates.collect(),
        })
    }

    /// What `message` from `from` does to `held`.
    fn verdict(
        message: &Message,
        from: &Address,
        held: Option<&Known>,
        writer: &Writer<'_>,
    ) -> Verdict {
        let parties = Parties {
            me: writer.me,
            from,
            zone: writer.own,
        };
        let verdict = message.judge(parties, |_| held.cloned()).next();
        verdict.unwrap_or(Verdict::Ignore(Ignored::Incomplete))
    }

    /// The message as somebody nobody knows would have sent it. An answer that names other guests beside the one who gives it has
    /// only theirs: by their own line it was told whose it is.
    fn unproven(&self) -> Message {
        let mut message = self.message.clone();
        if message.method == Method::Reply {
            let events = message.calendar.series.iter_mut();
            for event in events.flat_map(Series::events_mut) {
                let people = event.attendees();
                let own = people
                    .into_iter()
                    .find(|who| who.address.is_same(&self.from));
                if let Some(own) = own {
                    event.set_attendees(&[own]);
                }
            }
        }
        message
    }

    fn judge(&self, held: Option<&Item<Calendar>>, writer: &Writer<'_>) -> Result<Judged, Refusal> {
        if held.is_some_and(|item| !item.is_whole()) {
            return Err(Refusal::NotReadWhole);
        }
        let there = held.map(|item| item.file.series.first().ok_or(Refusal::Kept));
        let there = there.transpose()?;
        let known = self.known(there);
        let verdict = Self::verdict(&self.message, &self.from, known.as_ref(), writer);
        let is_by_itself = self.by == TakenBy::Itself;
        if is_by_itself && !(self.is_checked && verdict.is_trusted()) {
            // What is there already needs nobody's word.
            let is_done = matches!(verdict, Verdict::Ignore(Ignored::Known | Ignored::Older));
            return Ok(if is_done {
                Judged::Nothing
            } else {
                Judged::Other
            });
        }
        let is_theirs = match &verdict {
            // Anybody can invite.
            Verdict::Update(update) => {
                !is_by_itself && update.is_new || update.sent_by != SentBy::SomebodyElse
            }
            Verdict::Answered { answers, .. } => {
                let is_own = |one: &FromAttendee| one.sent_by != SentBy::SomebodyElse;
                answers.iter().all(is_own)
            }
            Verdict::Ignore(_) => true,
            _ => return Err(Refusal::Invalid("nothing a calendar can have")),
        };
        if !is_theirs
            || matches!(&verdict, Verdict::Update(update) if update.is_new && is_by_itself)
        {
            return Ok(Judged::Other);
        }
        let verdict = if self.is_checked {
            verdict
        } else {
            let nobody = Address::mailbox("");
            Self::verdict(&self.unproven(), &nobody, known.as_ref(), writer)
        };
        match verdict {
            Verdict::Update(update) => self.write(update.series, there, writer),
            Verdict::Answered { series, .. } if self.answer.is_none() => {
                Ok(Judged::Write(Box::new(series.to_calendar())))
            }
            Verdict::Ignore(Ignored::Known | Ignored::Older) => self.as_it_is(there, writer),
            // Without an organiser nobody has a word in it: it is only whether an earlier try put it there.
            Verdict::Ignore(Ignored::NotTheOrganizer) if self.is_there_unheld(there, writer) => {
                Ok(Judged::Nothing)
            }
            _ => Ok(Judged::Other),
        }
    }

    /// Whether the calendar has this very meeting, which nobody organises.
    fn is_there_unheld(&self, there: Option<&Series>, writer: &Writer<'_>) -> bool {
        let has_holder = |series: &Series| series.events().any(|event| event.organizer().is_some());
        let came = self.message.calendar.series.first();
        self.answer.is_none()
            && !came.is_none_or(has_holder)
            && there.is_some_and(|there| {
                !has_holder(there) && !self.message.unlike(there, writer.own).is_any()
            })
    }

    /// The calendar has this version already, or a later one.
    fn as_it_is(&self, there: Option<&Series>, writer: &Writer<'_>) -> Result<Judged, Refusal> {
        let there = there.ok_or(Refusal::Kept)?;
        if self.message.method == Method::Reply {
            return Ok(Judged::Nothing);
        }
        // Numbers are easily written: only what reads the same is the same. What the user answered is a time, so another room does
        // not matter to them there.
        let unlike = self.message.unlike(there, writer.own);
        let is_other_time = unlike.time || unlike.repetition || unlike.status || unlike.is_missing;
        match self.answer {
            Some(_) if is_other_time => Ok(Judged::Other),
            Some(_) => self.write(there.clone(), Some(there), writer),
            None if unlike.is_any() => Ok(Judged::Other),
            None => Ok(Judged::Nothing),
        }
    }

    /// Puts the user's answer into `series` and says who tells the organiser of it.
    fn write(
        &self,
        mut series: Series,
        there: Option<&Series>,
        writer: &Writer<'_>,
    ) -> Result<Judged, Refusal> {
        // The word for it is the calendar's own, and the organiser's text has another line.
        let is_by_mail = there.is_none_or(is_answered_by_mail);
        if let Some(reply) = self.answer {
            if series.any().is_none_or(|event| writer.is_own(event)) {
                return Err(Refusal::NotInvited);
            }
            if reply.proposes.is_some() && !is_by_mail {
                // The server would answer without the other time.
                return Err(Refusal::Unsupported(EventField::Proposal));
            }
            let is_whole = self.series()?.master().is_some() && self.message.method != Method::Add;
            if reply.answer == Answer::Declined && is_by_mail && is_whole {
                return Ok(if there.is_some() {
                    Judged::Leave
                } else {
                    Judged::Nothing
                });
            }
            if let Some(me) = writer.me.first() {
                series.let_in(writer.me, me, "");
            }
            if !self.give(&mut series, reply, writer)? {
                return Ok(Judged::Other);
            }
        }
        if there == Some(&series) {
            return Ok(Judged::Nothing);
        }
        let mut file = series.to_calendar().without_method();
        if is_by_mail {
            file.answer_the_organizer_by_mail();
        }
        Ok(Judged::Write(Box::new(file)))
    }

    /// Writes the answer beside the user in what the message is about: in all of it, or in the days it names. `false` when one of them
    /// doesn't take place.
    fn give(
        &self,
        series: &mut Series,
        reply: &Reply,
        writer: &Writer<'_>,
    ) -> Result<bool, Refusal> {
        let came = self.series()?;
        let is_off = |event: &Event| event.status() == Status::Cancelled;
        if came.master().is_some() && self.message.method != Method::Add {
            if series.master().is_none_or(is_off) {
                return Ok(false);
            }
            let given = series.events_mut().filter(|event| !is_off(event));
            let given = given.filter_map(|event| writer.give(event, reply).then_some(()));
            return if given.count() > 0 {
                Ok(true)
            } else {
                Err(Refusal::NotInvited)
            };
        }
        for event in came.events() {
            let which = match event.occurrence() {
                Some(which) => Some(which.original),
                // One more date is named by when it is.
                None => event.start(),
            };
            // What a zone is called in one file means something in that file alone.
            let moment = which.and_then(|which| match which {
                my_mail_ical::CalendarTime::Zoned(..) => came
                    .zones()
                    .moment(&which, writer.own)
                    .map(my_mail_ical::CalendarTime::from_moment),
                _ => Some(which),
            });
            let id = moment.and_then(|moment| series.id_of(&moment, writer.own));
            let day = id.and_then(|id| series.change(id, writer.own));
            let Some(day) = day.filter(|day| !is_off(day)) else {
                return Ok(false);
            };
            if !writer.give(day, reply) {
                return Err(Refusal::NotInvited);
            }
        }
        Ok(true)
    }

    /// Who is to hear of it when nothing had to be written.
    fn told(&self, call: &EventCall, homes: &Homes, held: Option<&Item<Calendar>>) -> Told {
        if self.answer.is_none() || !call.telling.is_wanted() {
            return Told::Nobody;
        }
        match held {
            Some(item) if !item.file.series.first().is_some_and(is_answered_by_mail) => {
                told_before(homes, item, true)
            }
            // It says nothing that an earlier try was answered: then its mail is stored, and this is not asked again.
            _ => Told::ByMail,
        }
    }
}

impl CalDav {
    pub(super) async fn take(
        &self,
        call: &EventCall,
        writer: &Writer<'_>,
        at: &Collection,
        homes: &Homes,
    ) -> Result<EventOutcome, CalendarError> {
        let taking = Taking::of(call)?;
        let mut held = self.held(call, &taking.uid(), at).await?;
        for _ in 0..LOOKS {
            held = match (taking.judge(held.as_ref(), writer)?, held) {
                (Judged::Other, None) => return Ok(EventOutcome::Gone),
                (Judged::Other, Some(item)) => {
                    let news = self.news(&item, writer.me);
                    return Ok(EventOutcome::ChangedElsewhere(news.unwrap_or_default()));
                }
                // It was there, and nobody asked for a new one.
                (Judged::Write(_), None)
                    if taking.answer.is_none() && call.work.seen().is_some() =>
                {
                    return Ok(EventOutcome::Gone);
                }
                (Judged::Write(file), Some(item)) => {
                    let asked = taking.telling(call, file.series.first());
                    match self.client.change(homes, at, &item, &*file, asked).await? {
                        Outcome::ChangedElsewhere(there) => Some(*there),
                        // It is judged as one the calendar doesn't have.
                        Outcome::Gone => None,
                        saved @ Outcome::Saved(_) => return Ok(self.outcome(saved, writer.me)),
                    }
                }
                (Judged::Write(file), None) => {
                    let name = name_for::<Calendar>(&taking.key.id());
                    let asked = taking.telling(call, file.series.first());
                    match self.client.create(homes, at, &name, &*file, asked).await? {
                        // The server or another program put it there meanwhile.
                        Outcome::ChangedElsewhere(there) => Some(*there),
                        saved => return Ok(self.outcome(saved, writer.me)),
                    }
                }
                (Judged::Leave, Some(item)) => {
                    let asked = taking.telling(call, item.file.series.first());
                    match self.client.delete(homes, &item, asked).await? {
                        Deleted::Done(said) => {
                            let id = remote_id(item.href.as_str());
                            return Ok(EventOutcome::Done(EventSaved {
                                news: id.map(EventNews::Removed).into_iter().collect(),
                                told: told(said),
                                is_as_wished: true,
                            }));
                        }
                        Deleted::ChangedElsewhere(there) => Some(*there),
                    }
                }
                (Judged::Nothing | Judged::Leave, held) => {
                    let told = taking.told(call, homes, held.as_ref());
                    let news = match (held, call.work.seen()) {
                        (Some(item), _) => self.news(&item, writer.me),
                        // An earlier try took it away, or somebody else did.
                        (None, Some(seen)) => {
                            file_of(&seen.id).map(|id| vec![EventNews::Removed(id)])
                        }
                        (None, None) => None,
                    };
                    return Ok(EventOutcome::Done(EventSaved {
                        news: news.unwrap_or_default(),
                        told,
                        is_as_wished: true,
                    }));
                }
            };
        }
        // Somebody else writes to it all the time.
        let news = held.and_then(|item| self.news(&item, writer.me));
        Ok(EventOutcome::ChangedElsewhere(news.unwrap_or_default()))
    }

    /// The file there is of the meeting now.
    async fn held(
        &self,
        call: &EventCall,
        uid: &str,
        at: &Collection,
    ) -> Result<Option<Item<Calendar>>, CalendarError> {
        match self.client.event_with_uid(at, uid).await {
            // It knows no such question. What the calendar has was read by its address, and what it has not is refused when it is made.
            Err(DavError::Unsupported) => match call.work.seen() {
                Some(seen) => self.file_at(seen.id.as_str(), at).await,
                None => Ok(None),
            },
            found => Ok(found?),
        }
    }
}
