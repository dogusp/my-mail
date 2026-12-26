//! An event or a whole series goes to another calendar.
//!
//! Google and most `CalDAV` servers move one within an account: it stays what it is. Everywhere else, and always at
//! Microsoft, it is made there and deleted here, in this order, each step looked at before the next:
//!
//! 1. the event is read, and is still what the user agreed to;
//! 2. it is made there **without people**, which tells nobody;
//! 3. what was called off is left out there, what differs is changed there, and it is read back;
//! 4. people are invited there, and it is read back once more;
//! 5. the event here is read again and deleted.
//!
//! Until the last step it can all be taken back, and is when the event is not what the user agreed to any more, or when a server
//! refuses. A failure leaves it twice, never missing. The same call, made again, finds each step that was done.
//!
//! **Neither of the two is deleted unless the other was just seen at its server**, whatever is stored for the call says: an older
//! database can have been put back, and then the move ended long ago. An event that is not there any more was deleted by us or by
//! somebody else, and no server says by whom: what was made is the last there is then, and stays, though nobody is invited to it
//! any more. And neither is deleted when what was made is not what my-mail made: somebody works with it, and both stay.

use std::collections::BTreeSet;

use jiff::tz::TimeZone;
use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{
    Answer, AttendeeKind, Description, EventCall, EventField, EventKind, EventNews, EventOutcome,
    EventRecord, EventSeen, EventWish, EventWork, Invitations, Kept, LostAnswer, MoveCall,
    MoveMails, MoveOutcome, MovePlan, MoveStart, Moved, OccurrenceKey, RemoteId, Repeats, Telling,
    TellingChoice, Told, stored,
};
use serde::{Deserialize, Serialize};

use super::copying::{self, Copy, Target};
use super::error::{CalendarError, Refusal, ends_it, in_doubt};
use super::{Attempt, Calendars, FORM, cut, times};

/// The name what is agreed to is stored under, and how far a move is.
const MOVE: &str = "calendar move";
const STAGE: &str = "calendar move stage";
/// How often what was made is deleted anew when somebody changes it meanwhile.
const LOOKS: usize = 3;

/// The title and the place that were cut when they were read, of an event and of those that differ in it: each with how long it
/// is and how long the longest is.
pub(super) fn cut_texts(
    all: impl IntoIterator<Item = [(EventField, usize, usize); 2]>,
) -> Vec<EventField> {
    let mut cut = Vec::new();
    for (field, length, longest) in all.into_iter().flatten() {
        if length > longest && !cut.contains(&field) {
            cut.push(field);
        }
    }
    cut
}

/// Names from several places, each once.
pub(super) fn named(all: impl IntoIterator<Item = String>) -> Vec<String> {
    let names: BTreeSet<_> = all.into_iter().collect();
    names.into_iter().collect()
}

/// An event as it is now, with everything that belongs to it.
pub(super) struct Look {
    pub(super) event: EventRecord,
    pub(super) kept: Kept,
    /// Its occurrences that differ, with their descriptions.
    pub(super) changed: Vec<EventRecord>,
    /// Those that were called off.
    pub(super) off: Vec<OccurrenceKey>,
    /// The names of its files.
    pub(super) files: Vec<String>,
    /// What my-mail has no word for, by the server's names: of the event and of every occurrence that differs.
    pub(super) other: Vec<String>,
    /// What is longer than my-mail reads it: only the beginning comes along.
    pub(super) cut: Vec<EventField>,
    /// All of it, as a round would say it.
    pub(super) news: Vec<EventNews>,
    /// Nobody changed the event since it was kept.
    pub(super) is_as_seen: bool,
    /// It was read whole and is of a kind that can be made elsewhere.
    pub(super) is_ordinary: bool,
}

/// How far a move is that is made there and deleted here. Each has tries of its own.
#[derive(Serialize, Deserialize)]
enum Stage {
    /// It is being made there. Nothing was deleted here.
    Making(Agreed),
    /// All of it is there. Nothing was deleted here, however often this was tried.
    Made { agreed: Agreed, made: Made },
    /// It is being deleted here: from the second try on it may be gone because of the first.
    Deleting { agreed: Agreed, made: Made },
    /// Somebody changed it here first, or deleted what was made, and that is being taken back.
    TakingBack { agreed: Agreed, made: Made },
}

/// What was made there.
#[derive(Clone, Serialize, Deserialize)]
struct Made {
    /// Its kept text.
    kept: String,
    told: ToldThere,
    is_as_wished: bool,
}

/// Who was invited to it.
#[derive(Clone, Serialize, Deserialize)]
enum ToldThere {
    Nobody,
    ByServer(Vec<my_mail_model::EmailAddress>),
    ByMail,
    Unknown,
}

impl From<Told> for ToldThere {
    fn from(told: Told) -> Self {
        match told {
            Told::Nobody => Self::Nobody,
            Told::ByServer { not_reached } => Self::ByServer(not_reached),
            Told::ByMail => Self::ByMail,
            Told::Unknown => Self::Unknown,
        }
    }
}

impl From<&ToldThere> for Told {
    fn from(told: &ToldThere) -> Self {
        match told {
            ToldThere::Nobody => Self::Nobody,
            ToldThere::ByServer(not_reached) => Self::ByServer {
                not_reached: not_reached.clone(),
            },
            ToldThere::ByMail => Self::ByMail,
            ToldThere::Unknown => Self::Unknown,
        }
    }
}

impl Made {
    fn kept(&self) -> Kept {
        Kept::new(self.kept.clone())
    }
}

/// The event as it was when the user agreed to move it, when this is what is kept of a move.
pub(super) fn moved(kept: &Kept) -> Option<Kept> {
    Some(Stage::stored(kept)?.agreed().seen())
}

impl Stage {
    fn stored(kept: &Kept) -> Option<Self> {
        let text = kept.as_str();
        stored::read(MOVE, FORM, text)
            .map(Self::Making)
            .or_else(|_| stored::read(STAGE, FORM, text))
            .ok()
    }

    fn read(kept: &Kept, call: &MoveCall) -> Result<Self, CalendarError> {
        // How far it came stood in it: something may have been made.
        let stage = Self::stored(kept).ok_or(CalendarError::NotSeen)?;
        let agreed = stage.agreed();
        if agreed.from == call.from && agreed.to == call.to {
            Ok(stage)
        } else {
            Err(Refusal::Kept.into())
        }
    }

    const fn agreed(&self) -> &Agreed {
        match self {
            Self::Making(agreed)
            | Self::Made { agreed, .. }
            | Self::Deleting { agreed, .. }
            | Self::TakingBack { agreed, .. } => agreed,
        }
    }

    fn goes_on(&self) -> Result<MoveOutcome, CalendarError> {
        let text = stored::write(STAGE, FORM, self).map_err(|_| in_doubt(Refusal::Kept))?;
        Ok(MoveOutcome::GoesOn(Kept::new(text)))
    }
}

/// What is stored of a move before its first call.
#[derive(Clone, Serialize, Deserialize)]
struct Agreed {
    from: RemoteId,
    to: RemoteId,
    /// The event as it was when the user agreed.
    seen: String,
    changed: Vec<EventRecord>,
    off: Vec<OccurrenceKey>,
    answers: Vec<LostAnswer>,
    /// What is made there; nothing where the server moves it.
    copy: Option<Copy>,
    /// What single occurrences are to be where the server moves the series.
    apart: Vec<(OccurrenceKey, EventWish)>,
}

impl Agreed {
    fn seen(&self) -> Kept {
        Kept::new(self.seen.clone())
    }

    /// Whether an event is still what the user agreed to.
    fn is(&self, now: &Look, attempt: Attempt) -> bool {
        now.is_as_seen
            && essentials(&now.changed) == self.changed
            && sorted(&now.off) == self.off
            // Once it is made there, one more answer is no reason to take that back.
            && (attempt == Attempt::Again || cut::answers(&now.event) == self.answers)
    }
}

/// The occurrences of a series that is moved by its server, as they were.
pub(super) struct Parts<'a>(&'a Agreed);

impl Parts<'_> {
    /// Whether all of them came along.
    pub(super) fn are_in(&self, there: &Look) -> bool {
        essentials(&there.changed) == self.0.changed && sorted(&there.off) == self.0.off
    }

    /// What has to be done for those that did not.
    pub(super) fn missing(&self, there: &Look) -> Vec<EventWork> {
        let seen = |key: OccurrenceKey| EventSeen {
            id: there.event.id.clone(),
            occurrence: Some(key),
        };
        let off = self.0.off.iter().filter(|key| !there.off.contains(key));
        let off = off.map(|key| EventWork::Delete {
            seen: seen(*key),
            note: String::new(),
        });
        let is_there = |key: &OccurrenceKey| {
            let mut changed = there.changed.iter();
            changed.any(|one| one.key() == Some(*key))
        };
        let apart = self.0.apart.iter().filter(|(key, _)| !is_there(key));
        let apart = apart.map(|(key, wish)| EventWork::Change {
            seen: seen(*key),
            wish: Box::new(wish.clone()),
            loses: Box::default(),
        });
        off.chain(apart).collect()
    }
}

/// Occurrences without what changes by itself, and what others answered.
fn essentials(changed: &[EventRecord]) -> Vec<EventRecord> {
    let mut all: Vec<_> = changed.to_vec();
    for one in &mut all {
        one.version = None;
        for person in &mut one.people {
            (person.answer, person.proposes) = (Answer::None, None);
            person.note.clear();
        }
        one.people
            .sort_by_cached_key(|person| person.who.address.key());
    }
    all.sort_by_key(EventRecord::key);
    all
}

fn sorted(keys: &[OccurrenceKey]) -> Vec<OccurrenceKey> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// Who hears of it when this is made anew.
fn mails(look: &Look) -> MoveMails {
    let people = |event: &EventRecord| -> BTreeSet<_> {
        let people = cut::guests(event).filter(|one| one.kind != AttendeeKind::Resource);
        people.map(|one| one.who.address.key()).collect()
    };
    let all = people(&look.event);
    let single = look.changed.iter().filter(|one| !one.is_cancelled);
    let single: BTreeSet<_> = single.flat_map(people).collect();
    MoveMails {
        two: all.len(),
        only_cancelled: single.difference(&all).count(),
    }
}

/// Whether an id is that of a file, or of an occurrence in it.
fn is_same_item(one: &RemoteId, other: &RemoteId) -> bool {
    one.as_str().split('#').next() == other.as_str().split('#').next()
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// What it comes to when an event or a whole series goes from `from` to `to`, a calendar of `into`, the other account,
    /// or of this one when there is none. Nothing is written. `kept` is what was kept of the event as the user saw it.
    ///
    /// The user is asked where [`MovePlan::has_to_be_asked`]; then the kept text of the plan is stored with the
    /// [`MoveCall`], in place of the event's.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]; [`Refusal::NotYours`] for somebody else's meeting and for a calendar the user may not write to.
    pub async fn plan_move(
        &self,
        from: &RemoteId,
        kept: &Kept,
        to: &RemoteId,
        into: Option<&Self>,
    ) -> Result<MoveStart, CalendarError> {
        // It reads much, and those that wait for it need not carry that.
        Box::pin(self.planned(from, kept, to, into)).await
    }

    async fn planned(
        &self,
        from: &RemoteId,
        kept: &Kept,
        to: &RemoteId,
        into: Option<&Self>,
    ) -> Result<MoveStart, CalendarError> {
        if into.is_none() && from == to {
            return Err(Refusal::Invalid("a move to where it is").into());
        }
        let Some(look) = self.look(from, kept).await? else {
            return Ok(MoveStart::Gone);
        };
        if !look.is_as_seen {
            return Ok(MoveStart::ChangedElsewhere(look.news));
        }
        if self.moves_itself(into) {
            if !self.can_move(&look) {
                return Err(Refusal::NotYours.into());
            }
            let target = Target {
                can: self.abilities().await?,
                habits: self.habits(),
                calendar: None,
            };
            let own = self.zone();
            let apart = copying::apart(&look, &target, own)?;
            return Self::ready(from, to, &look, None, apart);
        }
        let there = into.unwrap_or(self);
        let known = self.calendars(std::slice::from_ref(from)).await?.calendars;
        let source = known.into_iter().find(|one| one.calendar.id == *from);
        if source
            .as_ref()
            .is_some_and(|source| !source.calendar.rights.delete)
        {
            return Err(Refusal::NotYours.into());
        }
        let known = there.calendars(std::slice::from_ref(to)).await?.calendars;
        // A colleague's that was opened by their address is in no list. Whether it can be written to is said when it is.
        let target = known.into_iter().find(|one| one.calendar.id == *to);
        if target
            .as_ref()
            .is_some_and(|target| !target.calendar.rights.add)
        {
            return Err(Refusal::NotYours.into());
        }
        let target = Target {
            can: there.abilities().await?,
            habits: there.habits(),
            calendar: target,
        };
        let usual = source.map(|source| source.usual_reminders);
        let own = self.zone().clone();
        let short_months = self.habits().short_months;
        // The words about an event can be a whole page of HTML.
        let (look, copied) = super::aside(move || {
            let copied = copying::copy(
                &look,
                &usual.unwrap_or_default(),
                short_months,
                &target,
                &own,
            );
            (look, copied)
        })
        .await?;
        let copied = copied?;
        Self::ready(from, to, &look, Some(copied), Vec::new())
    }

    fn ready(
        from: &RemoteId,
        to: &RemoteId,
        look: &Look,
        copied: Option<(Copy, my_mail_model::MoveLosses)>,
        apart: Vec<(OccurrenceKey, EventWish)>,
    ) -> Result<MoveStart, CalendarError> {
        let (copy, losses) = copied.unzip();
        let agreed = Agreed {
            from: from.clone(),
            to: to.clone(),
            changed: essentials(&look.changed),
            off: sorted(&look.off),
            answers: cut::answers(&look.event),
            seen: look.kept.as_str().to_owned(),
            copy,
            apart,
        };
        let kept = stored::write(MOVE, FORM, &agreed).map_err(|_| Refusal::Kept)?;
        Ok(MoveStart::Ready(Box::new(MovePlan {
            is_made_anew: agreed.copy.is_some(),
            mails: agreed
                .copy
                .as_ref()
                .map(|_| mails(look))
                .unwrap_or_default(),
            losses: losses.unwrap_or_default(),
            kept: Kept::new(kept),
        })))
    }

    /// Moves an event as planned. `kept` is that of the plan, or of the last [`MoveOutcome::GoesOn`], and `into` the other
    /// account, as when it was planned.
    ///
    /// **A move that began has to come to an outcome**: until then the event can be there twice.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. After one about the call itself ([`CalendarError::is_about_the_call`]) whose outcome is known it is only where it
    /// was: what was made was taken back. As long as that is not certain, the error is none of those, and the same call may be made again, as
    /// [`Attempt::Again`].
    pub async fn move_event(
        &self,
        call: &MoveCall,
        kept: &Kept,
        into: Option<&Self>,
        attempt: Attempt,
    ) -> Result<MoveOutcome, CalendarError> {
        if call.account.is_some() != into.is_some() {
            return Err(Refusal::Invalid("a move to another account than was said").into());
        }
        let stage = Stage::read(kept, call)?;
        let agreed = stage.agreed();
        let Some(copy) = &agreed.copy else {
            return Box::pin(self.move_within(call, agreed, attempt)).await;
        };
        let step = Step {
            here: self,
            there: into.unwrap_or(self),
            call,
            agreed,
            copy,
            attempt,
        };
        // It takes many calls; the others need not carry them.
        match &stage {
            Stage::Making(_) => Box::pin(step.make()).await,
            Stage::Made { made, .. } => Box::pin(step.confirm(made)).await,
            Stage::Deleting { made, .. } => Box::pin(step.delete(made)).await,
            Stage::TakingBack { made, .. } => Box::pin(step.undo(made)).await,
        }
    }

    /// Whether the server moves an event by itself.
    const fn moves_itself(&self, into: Option<&Self>) -> bool {
        into.is_none() && !matches!(self, Self::Microsoft(_))
    }

    /// Whether its server would move this one.
    fn can_move(&self, look: &Look) -> bool {
        match self {
            Self::Google(_) => look.event.is_own && look.is_ordinary,
            // A file is moved as it is, whoever holds the meeting.
            Self::Dav(_) | Self::Microsoft(_) => true,
        }
    }

    async fn move_within(
        &self,
        call: &MoveCall,
        agreed: &Agreed,
        attempt: Attempt,
    ) -> Result<MoveOutcome, CalendarError> {
        let seen = &agreed.seen();
        let moved = match self {
            Self::Microsoft(_) => Err(Refusal::Kept.into()),
            Self::Google(client) => {
                client
                    .move_within(call, seen, &Parts(agreed), attempt)
                    .await
            }
            Self::Dav(client) => client.move_within(call, seen).await,
        };
        match moved {
            // It is over only where the event is still where it was; it may have been moved, and something after that refused.
            Err(error)
                if ends_it(&error) && !matches!(self.look(&call.from, seen).await, Ok(Some(_))) =>
            {
                Err(CalendarError::NotSeen)
            }
            moved => moved,
        }
    }

    /// An event as it is now, with everything that belongs to it; `None` when it is not there any more.
    async fn look(&self, calendar: &RemoteId, kept: &Kept) -> Result<Option<Look>, CalendarError> {
        match self {
            Self::Microsoft(client) => client.look_whole(calendar, kept).await,
            Self::Google(client) => client.look_whole(calendar, kept).await,
            Self::Dav(client) => client.look_whole(calendar, kept).await,
        }
    }

    /// What an earlier try of a call made, when it is there.
    async fn find_made(&self, call: &EventCall) -> Result<Option<Kept>, CalendarError> {
        let EventWork::Create { key, draft } = &call.work else {
            return Err(Refusal::Kept.into());
        };
        match self {
            Self::Microsoft(client) => client.find_made(&call.calendar, key, draft).await,
            Self::Google(client) => client.find_made(&call.calendar, key, draft).await,
            Self::Dav(client) => client.find_made(&call.calendar, key).await,
        }
    }

    /// What a call says to this account. The user's yes to a server that can't keep quiet is none to any other server, nor to mails
    /// of my-mail's own.
    pub(super) async fn settled(&self, telling: Telling) -> Result<Telling, CalendarError> {
        if telling != Telling::ByServerOnly {
            return Ok(telling);
        }
        let can = self.abilities().await?;
        let always_tells = can.invitations == Invitations::ByServer && !can.telling_is_a_choice;
        Ok(if always_tells {
            Telling::People
        } else {
            Telling::Chosen(TellingChoice::Nobody)
        })
    }

    /// Whether people can be told as the user wants it, asked before anything is done.
    async fn check_telling(&self, telling: Telling) -> Result<(), CalendarError> {
        let telling = self.settled(telling).await?;
        let can = self.abilities().await?;
        match can.invitations {
            Invitations::ByServer if !telling.is_wanted() && !can.telling_is_a_choice => {
                Err(Refusal::WouldTell.into())
            }
            Invitations::Undecided if !matches!(telling, Telling::Chosen(_)) => {
                Err(Refusal::InvitationsUndecided {
                    server_may_tell: true,
                }
                .into())
            }
            _ => Ok(()),
        }
    }
}

/// How the event is where it was.
enum Source {
    /// What the user agreed to.
    Same(Box<Look>),
    /// Something else.
    Other(Vec<EventNews>),
    Gone,
}

/// What was made, once all of it is there.
struct Whole {
    look: Look,
    is_as_wished: bool,
}

/// How far what was made is.
enum Copied {
    /// It is all there, and people are invited.
    Whole { look: Box<Whole>, told: Told },
    /// It is over, with this, and what was made has to go.
    Stops(MoveOutcome),
}

/// What is left of what was made, after it was to be taken back.
enum Left {
    Nothing,
    /// The event is not where it was any more: this is the only one.
    Only(Box<Look>),
    /// Both are there, as somebody changed what was made. This is how the event is where it was.
    Both(Vec<EventNews>),
}

/// A move on its way, by making it there and deleting it here.
struct Step<'a, M, G> {
    here: &'a Calendars<M, G>,
    there: &'a Calendars<M, G>,
    call: &'a MoveCall,
    agreed: &'a Agreed,
    copy: &'a Copy,
    attempt: Attempt,
}

impl<M: GraphTokens, G: GoogleTokens> Step<'_, M, G> {
    fn call(&self, calendar: &RemoteId, work: EventWork, telling: Telling) -> EventCall {
        EventCall {
            calendar: calendar.clone(),
            work,
            telling,
            at: self.call.at,
        }
    }

    /// A call to what was made there.
    async fn change_there(
        &self,
        work: EventWork,
        telling: Telling,
        kept: &Kept,
    ) -> Result<EventOutcome, CalendarError> {
        let call = self.call(&self.call.to, work, telling);
        self.there.write(&call, Some(kept), self.attempt).await
    }

    /// How the event is where it was, once it may be made there.
    async fn source(&self) -> Result<Source, CalendarError> {
        self.source_after(Attempt::Again).await
    }

    async fn source_after(&self, attempt: Attempt) -> Result<Source, CalendarError> {
        let look = self.here.look(&self.call.from, &self.agreed.seen()).await?;
        Ok(match look {
            None => Source::Gone,
            Some(look) if !is_same_item(&look.event.id, &self.call.event) => {
                return Err(Refusal::Kept.into());
            }
            Some(look) if self.agreed.is(&look, attempt) => Source::Same(Box::new(look)),
            Some(look) => Source::Other(look.news),
        })
    }

    fn creation(&self) -> EventCall {
        self.call(
            &self.call.to,
            EventWork::Create {
                key: self.call.key,
                draft: self.copy.draft.clone(),
            },
            Telling::Nobody,
        )
    }

    /// Makes all of it there. Nothing is deleted here before [`Self::delete`], so whatever ends this ends with what was made
    /// taken back.
    async fn make(&self) -> Result<MoveOutcome, CalendarError> {
        let mut made = None;
        let end = match self.made_whole(&mut made).await {
            Ok(Copied::Whole { look, told }) => {
                let made = Made {
                    kept: look.look.kept.as_str().to_owned(),
                    told: told.into(),
                    is_as_wished: look.is_as_wished,
                };
                let agreed = self.agreed.clone();
                return Stage::Made { agreed, made }.goes_on();
            }
            Ok(Copied::Stops(outcome)) => Ok(outcome),
            // Refused before anything was made.
            Err(error) if made.is_none() && self.attempt == Attempt::First => return Err(error),
            Err(error) if ends_it(&error) => Err(error),
            Err(error) => return Err(error),
        };
        let left = self.leave_nothing(made).await?;
        self.ended(left, None, end)
    }

    /// What it comes to when it was to end with `end`, by what is left of what was made.
    fn ended(
        &self,
        left: Left,
        made: Option<&Made>,
        end: Result<MoveOutcome, CalendarError>,
    ) -> Result<MoveOutcome, CalendarError> {
        let look = match left {
            Left::Nothing => return end,
            Left::Both(news) => return Ok(MoveOutcome::BothStay(news)),
            Left::Only(look) => look,
        };
        // It is moved, whoever deleted it here.
        let made = made.cloned().unwrap_or_else(|| Made {
            kept: look.kept.as_str().to_owned(),
            told: if look.event.has_people() {
                ToldThere::Unknown
            } else {
                ToldThere::Nobody
            },
            is_as_wished: self.is_complete(&look),
        });
        let agreed = self.agreed.clone();
        Stage::Deleting { agreed, made }.goes_on()
    }

    /// Takes back what this call made, now or in an earlier try. While that cannot be done the call is not over.
    async fn leave_nothing(&self, made: Option<Kept>) -> Result<Left, CalendarError> {
        let taken = async {
            if let Some(made) = made {
                return self.take_back(&made, true).await;
            }
            // Also on the first try: the text that was stored can be older than what was made.
            match self.there.find_made(&self.creation()).await? {
                Some(made) => self.take_back(&made, false).await,
                None => Ok(Left::Nothing),
            }
        };
        taken.await.map_err(in_doubt)
    }

    /// Whether what was made is still that, and nobody else wrote anything in it. What the guests answered counts for nothing. `is_known`: it
    /// was compared with what was kept of it when it was made; otherwise all there is to compare is what it was made of.
    fn is_ours(&self, look: &Look, is_known: bool) -> bool {
        let says = &self.copy.draft.says;
        let is_rule = match (&look.event.kind, says.repeats.flatten()) {
            (EventKind::Series(Repeats::By(now)), Some(rule)) => *now == rule,
            (EventKind::Single, None) => true,
            _ => false,
        };
        let is_as_made = self.is_as_made(look);
        if !is_as_made || is_known {
            return is_as_made && look.is_as_seen;
        }
        let words = look.event.description.as_ref();
        is_rule && plain(words) == plain(says.description.as_ref())
    }

    /// Whether it says what it was made with, as far as every server gives that back: title, place and time, and nothing differs in it that was
    /// not to.
    fn is_as_made(&self, look: &Look) -> bool {
        let says = &self.copy.draft.says;
        let own = self.there.zone();
        let is_text = |now: &str, wished: Option<&String>| {
            letters(now) == letters(wished.map_or("", String::as_str))
        };
        is_text(look.event.title.as_str(), says.title.as_ref())
            && is_text(look.event.place.as_str(), says.place.as_ref())
            && times::span(&look.event.time, own) == times::span(&self.copy.draft.time, own)
            && look.off.iter().all(|key| self.copy.off.contains(key))
            && look.changed.iter().all(|one| self.is_apart(one))
    }

    /// Whether an occurrence differs as it was made to.
    fn is_apart(&self, one: &EventRecord) -> bool {
        let own = self.there.zone();
        let mut apart = self.copy.apart.iter();
        apart
            .find(|(key, _)| one.key() == Some(*key))
            .is_some_and(|(_, wish)| {
                let title = wish.title.as_deref();
                title.is_none_or(|title| letters(title) == letters(one.title.as_str()))
                    && wish
                        .time
                        .as_ref()
                        .is_none_or(|time| times::span(time, own) == times::span(&one.time, own))
            })
    }

    /// Whether all of it is there: what was called off, what differs, and the people.
    fn is_complete(&self, look: &Look) -> bool {
        let is_there = |key: &OccurrenceKey| look.changed.iter().any(|one| one.key() == Some(*key));
        self.copy.off.iter().all(|key| look.off.contains(key))
            && self.copy.apart.iter().all(|(key, _)| is_there(key))
            && (self.copy.people.is_empty() || look.event.has_people())
    }

    /// `made` is what is there of it, as soon as that is known.
    async fn made_whole(&self, made: &mut Option<Kept>) -> Result<Copied, CalendarError> {
        // An earlier try may have made it: whatever is wrong now, it is looked for.
        let look = match self.source_after(self.attempt).await? {
            Source::Same(look) => look,
            Source::Other(news) => {
                return Ok(Copied::Stops(MoveOutcome::ChangedElsewhere(news)));
            }
            Source::Gone => return Ok(Copied::Stops(MoveOutcome::Gone)),
        };
        if !self.copy.people.is_empty() {
            self.here.check_telling(self.call.telling_here()).await?;
            self.there.check_telling(self.call.telling).await?;
        }
        let create = self.creation();
        let first = match self.there.write(&create, None, self.attempt).await? {
            EventOutcome::Done(saved) => {
                let first = saved.news.iter().find_map(kept_of);
                first.ok_or(CalendarError::Unsettled)?
            }
            // Somebody deleted it there since.
            _ => return Ok(Copied::Stops(MoveOutcome::ChangedElsewhere(look.news))),
        };
        *made = Some(first.clone());
        self.fill(&first, made).await
    }

    /// Looks once more at both before anything is deleted.
    async fn confirm(&self, made: &Made) -> Result<MoveOutcome, CalendarError> {
        let end = match self.confirmed(made).await {
            Ok(None) => {
                let agreed = self.agreed.clone();
                let made = made.clone();
                return Stage::Deleting { agreed, made }.goes_on();
            }
            Ok(Some(outcome)) => Ok(outcome),
            Err(error) if ends_it(&error) => Err(error),
            Err(error) => return Err(error),
        };
        let left = self.leave_nothing(Some(made.kept())).await?;
        self.ended(left, Some(made), end)
    }

    /// `None` when it can be deleted here.
    async fn confirmed(&self, made: &Made) -> Result<Option<MoveOutcome>, CalendarError> {
        let there = self.there.look(&self.call.to, &made.kept()).await?;
        Ok(match (self.source().await?, there) {
            // Gone here, it is moved.
            (Source::Same(_) | Source::Gone, Some(_)) => None,
            (Source::Same(now), None) => Some(MoveOutcome::ChangedElsewhere(now.news)),
            (Source::Other(news), _) => Some(MoveOutcome::ChangedElsewhere(news)),
            (Source::Gone, None) => Some(MoveOutcome::Gone),
        })
    }

    /// Deletes it here, now that all of it is there.
    async fn delete(&self, made: &Made) -> Result<MoveOutcome, CalendarError> {
        match self.deleted(made).await {
            Err(error) if ends_it(&error) => {
                // It may be deleted by now, for all that anybody knows: then what was made is the only one.
                if !self.is_still_here().await {
                    return Err(CalendarError::NotSeen);
                }
                let left = self.leave_nothing(Some(made.kept())).await?;
                self.ended(left, Some(made), Err(error))
            }
            outcome => outcome,
        }
    }

    async fn is_still_here(&self) -> bool {
        matches!(self.source().await, Ok(Source::Same(_) | Source::Other(_)))
    }

    async fn deleted(&self, made: &Made) -> Result<MoveOutcome, CalendarError> {
        let there = self.there.look(&self.call.to, &made.kept()).await?;
        // Microsoft and Google delete a series without looking at its single occurrences.
        let source = self.source().await?;
        let there = match (there, &source) {
            (Some(there), _) => there,
            // Somebody deleted the new one.
            (None, Source::Gone) => return Ok(MoveOutcome::Gone),
            (None, Source::Same(_) | Source::Other(_)) => return self.taking_back(made),
        };
        let (kept, is_here) = match source {
            Source::Same(now) if self.is_ours(&there, true) => (now.kept, true),
            // Somebody works with the new one, which is not what the user agreed to: both stay, and the user is asked.
            Source::Same(now) => return Ok(MoveOutcome::BothStay(now.news)),
            // By an earlier try, or by somebody else: what was made is the only one.
            Source::Gone => (self.agreed.seen(), false),
            Source::Other(_) => return self.taking_back(made),
        };
        let mut here = vec![EventNews::Removed(self.call.event.clone())];
        let mut told_here = Told::Nobody;
        if is_here {
            let deletion = self.deletion().await?;
            let deleted = self
                .here
                .write(&deletion, Some(&kept), self.attempt)
                .await?;
            match deleted {
                EventOutcome::Done(saved) => (here, told_here) = (saved.news, saved.told),
                // By this very call, or in the instant since it was read: nobody can tell, and it is there.
                EventOutcome::Gone => {}
                EventOutcome::ChangedElsewhere(_) => return self.taking_back(made),
                EventOutcome::Cut { .. }
                | EventOutcome::TakenBack(_)
                | EventOutcome::WouldComeBack(_)
                | EventOutcome::WouldLose(_) => {
                    return Err(CalendarError::Unsettled);
                }
            }
        } else if !self.copy.people.is_empty() {
            // The answer was lost, and with it who was told.
            told_here = Told::Unknown;
        }
        if let Calendars::Google(client) = self.here {
            // What is left here of single meetings would stand there twice. The next try finds the series gone and comes here again.
            client.tidy_after(&self.call.from, &kept).await?;
        }
        Ok(MoveOutcome::Done(Box::new(Moved {
            here,
            there: there.news,
            told_here,
            told_there: (&made.told).into(),
            is_as_wished: made.is_as_wished,
        })))
    }

    async fn deletion(&self) -> Result<EventCall, CalendarError> {
        let telling = if self.copy.people.is_empty() {
            Telling::Nobody
        } else {
            self.here.settled(self.call.telling_here()).await?
        };
        let seen = EventSeen {
            id: self.call.event.clone(),
            occurrence: None,
        };
        let note = String::new();
        Ok(self.call(&self.call.from, EventWork::Delete { seen, note }, telling))
    }

    fn taking_back(&self, made: &Made) -> Result<MoveOutcome, CalendarError> {
        let agreed = self.agreed.clone();
        let made = made.clone();
        Stage::TakingBack { agreed, made }.goes_on()
    }

    /// Takes back what was made, and says how the event is where it was.
    async fn undo(&self, made: &Made) -> Result<MoveOutcome, CalendarError> {
        let left = self.leave_nothing(Some(made.kept())).await?;
        if !matches!(left, Left::Nothing) {
            return self.ended(left, Some(made), Err(CalendarError::Unsettled));
        }
        Ok(match self.source().await? {
            Source::Gone => MoveOutcome::Gone,
            Source::Same(now) => MoveOutcome::ChangedElsewhere(now.news),
            Source::Other(news) => MoveOutcome::ChangedElsewhere(news),
        })
    }

    async fn made(&self, kept: &Kept) -> Result<Look, CalendarError> {
        let look = self.there.look(&self.call.to, kept).await?;
        look.ok_or(CalendarError::Unsettled)
    }

    /// Makes of the bare event all it is to be. `made` is what is there after each step.
    async fn fill(&self, first: &Kept, made: &mut Option<Kept>) -> Result<Copied, CalendarError> {
        let mut look = self.made(first).await?;
        if !self.is_as_made(&look) {
            // An earlier try made it, and somebody works with it since: nothing is written into it, and nobody is invited to it. What is to go
            // is compared with what it was made of, not with what it is now.
            *made = None;
            return Ok(Copied::Stops(MoveOutcome::BothStay(Vec::new())));
        }
        let mut is_as_wished = true;
        let mut absent = Vec::new();
        for key in &self.copy.off {
            if look.off.contains(key) {
                continue;
            }
            if look.event.has_people() {
                return Ok(self.would_come_back(&look, &absent));
            }
            let seen = Self::occurrence(&look, *key);
            let note = String::new();
            let work = EventWork::Delete { seen, note };
            match self.change_there(work, Telling::Nobody, &look.kept).await? {
                EventOutcome::Done(saved) => {
                    let was_there = saved
                        .news
                        .iter()
                        .any(|news| matches!(news, EventNews::Removed(_) | EventNews::Event(_)));
                    if !was_there {
                        absent.push(*key);
                    }
                    follow(&mut look, &saved.news);
                    *made = Some(look.kept.clone());
                }
                // It has no such occurrence at all.
                EventOutcome::Gone => absent.push(*key),
                _ => {}
            }
        }
        for (key, wish) in &self.copy.apart {
            let seen = Self::occurrence(&look, *key);
            let wish = Box::new(wish.clone());
            let work = EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            };
            match self.change_there(work, Telling::Nobody, &look.kept).await? {
                EventOutcome::Done(saved) => {
                    is_as_wished &= saved.is_as_wished;
                    follow(&mut look, &saved.news);
                    *made = Some(look.kept.clone());
                }
                // The two count the series in different ways: one of its occurrences would be missing.
                EventOutcome::Gone => {
                    return Err(Refusal::Unsupported(EventField::Repeats).into());
                }
                _ => is_as_wished = false,
            }
        }
        let look = self.made(&look.kept).await?;
        *made = Some(look.kept.clone());
        if self.comes_back(&look, &absent) {
            return Ok(self.would_come_back(&look, &absent));
        }
        if self.copy.people.is_empty() {
            let look = Box::new(Whole { look, is_as_wished });
            let told = Told::Nobody;
            return Ok(Copied::Whole { look, told });
        }
        self.invite(look, is_as_wished, &absent, made).await
    }

    async fn invite(
        &self,
        mut look: Look,
        is_as_wished: bool,
        absent: &[OccurrenceKey],
        made: &mut Option<Kept>,
    ) -> Result<Copied, CalendarError> {
        // Whoever is invited hears of it, so it is asked now whether it is still to be.
        match self.source().await? {
            Source::Same(_) => {}
            Source::Other(news) => {
                return Ok(Copied::Stops(MoveOutcome::ChangedElsewhere(news)));
            }
            Source::Gone => return Ok(Copied::Stops(MoveOutcome::Gone)),
        }
        let work = EventWork::Change {
            seen: EventSeen {
                id: look.event.id.clone(),
                occurrence: None,
            },
            wish: Box::new(EventWish {
                people: Some(self.copy.people.clone()),
                ..EventWish::default()
            }),
            loses: Box::default(),
        };
        let telling = self.there.settled(self.call.telling).await?;
        let EventOutcome::Done(saved) = self.change_there(work, telling, &look.kept).await? else {
            return Err(CalendarError::Unsettled);
        };
        follow(&mut look, &saved.news);
        *made = Some(look.kept.clone());
        let look = self.made(&look.kept).await?;
        *made = Some(look.kept.clone());
        if self.comes_back(&look, absent) {
            return Ok(self.would_come_back(&look, absent));
        }
        Ok(Copied::Whole {
            look: Box::new(Whole {
                look,
                is_as_wished: is_as_wished && saved.is_as_wished,
            }),
            told: saved.told,
        })
    }

    fn occurrence(look: &Look, key: OccurrenceKey) -> EventSeen {
        EventSeen {
            id: look.event.id.clone(),
            occurrence: Some(key),
        }
    }

    fn still_there(&self, look: &Look, absent: &[OccurrenceKey]) -> Vec<OccurrenceKey> {
        let off = self.copy.off.iter().copied();
        off.filter(|key| !look.off.contains(key) && !absent.contains(key))
            .collect()
    }

    fn comes_back(&self, look: &Look, absent: &[OccurrenceKey]) -> bool {
        !self.still_there(look, absent).is_empty()
    }

    fn would_come_back(&self, look: &Look, absent: &[OccurrenceKey]) -> Copied {
        Copied::Stops(MoveOutcome::WouldComeBack(self.still_there(look, absent)))
    }

    /// Deletes what was made, right after the event was seen where it was: without that, what was made is the only one there is. Whoever
    /// was invited to it hears of it.
    async fn take_back(&self, made: &Kept, is_known: bool) -> Result<Left, CalendarError> {
        for _ in 0..LOOKS {
            let Some(look) = self.there.look(&self.call.to, made).await? else {
                // An earlier try may have come as far as that.
                self.tidy_there(made).await?;
                return Ok(Left::Nothing);
            };
            let news = match self.source().await? {
                Source::Gone => return Ok(Left::Only(Box::new(look))),
                Source::Same(now) => now.news,
                Source::Other(news) => news,
            };
            if !self.is_ours(&look, is_known) {
                return Ok(Left::Both(news));
            }
            let telling = if look.event.has_people() {
                self.there.settled(self.call.telling).await?
            } else {
                Telling::Nobody
            };
            let work = EventWork::Delete {
                seen: EventSeen {
                    id: look.event.id.clone(),
                    occurrence: None,
                },
                note: String::new(),
            };
            let deleted = self.change_there(work, telling, &look.kept).await?;
            // Changed in the instant since it was read, it is looked at anew.
            if !matches!(deleted, EventOutcome::ChangedElsewhere(_)) {
                self.tidy_there(&look.kept).await?;
                return Ok(Left::Nothing);
            }
        }
        Err(CalendarError::Unsettled)
    }

    /// Single meetings of a series can be left at Google when it is gone.
    async fn tidy_there(&self, made: &Kept) -> Result<(), CalendarError> {
        match self.there {
            Calendars::Google(client) => client.tidy_after(&self.call.to, made).await,
            Calendars::Microsoft(_) | Calendars::Dav(_) => Ok(()),
        }
    }
}

/// The kept text of an event or a series in some news.
fn kept_of(news: &EventNews) -> Option<Kept> {
    match news {
        EventNews::Event(stored) if !matches!(stored.event.kind, EventKind::Occurrence { .. }) => {
            stored.kept.clone()
        }
        _ => None,
    }
}

/// A text without its spaces, which servers write anew.
fn letters(text: &str) -> String {
    text.chars().filter(|one| !one.is_whitespace()).collect()
}

/// The words about an event without the tags a server puts around them.
fn plain(words: Option<&Description>) -> String {
    let text = match words {
        None => return String::new(),
        Some(Description::Plain(text)) => return letters(text),
        Some(Description::Html(text)) => text,
    };
    let mut is_tag = false;
    let shown = text.chars().filter(|letter| {
        let was_tag = is_tag;
        is_tag = *letter == '<' || (is_tag && *letter != '>');
        !was_tag && !is_tag
    });
    letters(&shown.collect::<String>())
}

/// A file is another one after each change, and the next has to be made from that.
fn follow(look: &mut Look, news: &[EventNews]) {
    if let Some(kept) = news.iter().find_map(kept_of) {
        look.kept = kept;
    }
}

/// The time zone's name, for a clock.
pub(super) fn name_of(own: &TimeZone) -> Option<&str> {
    own.iana_name().filter(|name| *name != "UTC")
}
