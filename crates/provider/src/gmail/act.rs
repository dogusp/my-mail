//! The user's changes, on their way to Gmail, and what became of them.
//!
//! - **Everything done to a message is labels**, so what the user did to one goes in one request, and messages with the same change
//!   go together. Only the bin has a request of its own.
//! - **Each request sets a state**, and may be sent again.
//! - **A refusal is of one change of one message.** When Gmail refuses several at once, each is sent by itself.
//! - **A move takes the message out of where it was.** The labels of the user stay.
//! - **Nothing is deleted for good**: that needs a wider permission than my-mail has.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use my_mail_gmail::{
    ErrorKind, GmailError, LabelChange, LabelEdit, LabelId, Marked, MessageId, SystemLabel,
};
use my_mail_model::{
    CategoryColour, CategoryName, FailureReason, FlagStatus, Place, Places, ServerId, Whereabouts,
};
use my_mail_store::{
    Answer, CategoryResult, CategoryTask, CategoryWork, DeletionResult, DeletionWork, MessageWork,
    Send, SenderResult, Sent,
};

use super::labels::{Labels, Target};
use super::{GmailMailbox, colours, is_of_one_item, map, message_id};
use crate::changes::{CategorySent, Deleted, MessagesSent, Told};
use crate::error::ProviderError;

/// What a failed request means for the change it carried.
enum Verdict {
    /// Gmail says no.
    Refused(FailureReason),
    /// Gmail failed at this one.
    Failing,
    /// It is not there.
    Gone,
    /// Nothing about this change: the connection, the account or its limits are the trouble.
    Trouble,
}

/// Whether the service has no time, and not this one message its trouble. One that says when to come back speaks for the whole mailbox.
/// Google (<https://developers.google.com/workspace/gmail/api/guides/handle-errors>) names 500 "Backend error", 502 "Bad gateway", 503
/// "Service unavailable" and 504 "Gateway timeout", and gives the same advice for all, to try again after longer and longer waits. It also
/// says that a request for something unsupported can end in any of them. So only a 500 counts as this message's; the others wait for the
/// service, and [`Stop`] sees to it that they do not hold up the other messages. **A service without time ends no change**, however often
/// it says so of the same message, and whatever it answers for others: the store lets the others go past it.
fn is_of_the_service(error: &GmailError) -> bool {
    error.retry_after().is_some()
        || error
            .service_error()
            .is_none_or(|error| error.status() != 500)
}

/// Whether the service had no time, and did not say until when. The other messages are still sent then.
fn is_away(error: &GmailError) -> bool {
    error.kind() == ErrorKind::ServiceUnavailable
        && error
            .service_error()
            .is_some_and(|error| error.status() != 500)
        && error.retry_after().is_none()
}

fn verdict(error: &GmailError) -> Verdict {
    match error.kind() {
        ErrorKind::ServiceUnavailable if is_of_the_service(error) => Verdict::Trouble,
        ErrorKind::ServiceUnavailable => Verdict::Failing,
        ErrorKind::NotFound => Verdict::Gone,
        ErrorKind::AccessDenied => Verdict::Refused(FailureReason::NotAllowed),
        ErrorKind::AlreadyExists => Verdict::Refused(FailureReason::NameTaken),
        ErrorKind::TooLarge => Verdict::Refused(FailureReason::Refused),
        ErrorKind::Other => match error {
            GmailError::Rejected(_) | GmailError::InvalidInput(_) => {
                Verdict::Refused(FailureReason::Refused)
            }
            // An answer that makes no sense: it may well have been done.
            GmailError::Decode(_) | GmailError::UnexpectedResponse { .. } => Verdict::Failing,
            _ => Verdict::Trouble,
        },
        _ => Verdict::Trouble,
    }
}

/// What one change of a message, or all of them, does to its labels.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Labelling {
    add: BTreeSet<LabelId>,
    remove: BTreeSet<LabelId>,
    /// It goes to the bin.
    bin: bool,
}

impl Labelling {
    fn one(label: SystemLabel, on: bool) -> Self {
        let mut this = Self::default();
        let side = if on { &mut this.add } else { &mut this.remove };
        side.insert(label.id());
        this
    }

    /// The labels a message has in a folder, and has not: as [`Places::of_move`] says, and the store counts on.
    fn into(folder: Target, places: Option<Places>, all: &Labels) -> Self {
        let place = match folder {
            Target::In(place) => Some(place),
            Target::AllMail => None,
        };
        let (on, off) = places.map_or_else(|| Places::of_move(place), Places::of_return);
        // The bin has a request of its own.
        let bin = on.contains(Place::Bin);
        let labels = |places: Places| {
            Place::ALL
                .into_iter()
                .filter(|place| places.contains(*place))
                .filter_map(|place| all.of_place(place))
                .collect()
        };
        Self {
            add: labels(on.without(Place::Bin.into())),
            remove: labels(off),
            bin,
        }
    }

    /// Does this after what is there.
    fn then(&mut self, next: &Self) {
        for label in &next.add {
            self.remove.remove(label);
            self.add.insert(label.clone());
        }
        for label in &next.remove {
            self.add.remove(label);
            self.remove.insert(label.clone());
        }
        self.bin |= next.bin;
    }

    /// The labels of the user's in it.
    fn own(&self) -> impl Iterator<Item = &LabelId> {
        let all = self.add.iter().chain(&self.remove);
        all.filter(|label| label.system().is_none())
    }
}

/// One change of a message: what it does, or what came of it.
type Step = Result<Labelling, Sent>;

/// A message with its changes.
struct Piece {
    id: MessageId,
    steps: Vec<Step>,
}

impl Piece {
    fn all(&self) -> Labelling {
        let mut all = Labelling::default();
        for step in self.steps.iter().flatten() {
            all.then(step);
        }
        all
    }

    /// What came of all that was sent for it.
    fn set(&mut self, sent: &Sent) {
        for step in &mut self.steps {
            if step.is_ok() {
                *step = Err(sent.clone());
            }
        }
    }
}

/// The labels a message has now.
enum On {
    Labels(Vec<LabelId>),
    Gone,
    /// Gmail does not say; this came of the change.
    Unread(Sent),
}

/// What came of a request for one message.
enum Outcome {
    Done,
    Gone,
    Refused(FailureReason, Option<String>),
    Failing,
    Unknown,
}

impl Outcome {
    fn sent(self) -> Sent {
        match self {
            Self::Done => Sent::Done,
            Self::Gone | Self::Unknown => Sent::Unknown,
            Self::Refused(reason, details) => Sent::Refused(reason, details),
            Self::Failing => Sent::Failing,
        }
    }
}

/// What ended the sending: the first trouble.
#[derive(Default)]
struct Stop {
    /// Of a request that carried a change; everyone it struck was told of it.
    sending: Option<Arc<GmailError>>,
    /// Of a question asked in between.
    asking: Option<ProviderError>,
    /// The service had no time for a message, and did not say until when.
    away: Option<Arc<GmailError>>,
    /// How many requests it had no time for as a whole, whatever was in them.
    away_times: usize,
    /// It had no time to say which labels a message has.
    unread: Option<GmailError>,
}

/// After how many requests that failed as a whole it is away for certain.
const AWAY: usize = 2;

impl Stop {
    const fn is_on(&self) -> bool {
        self.sending.is_some() || self.asking.is_some() || self.away_times >= AWAY
    }

    fn outcome(&mut self, marked: Marked) -> Outcome {
        let error = match marked {
            Marked::Done => return Outcome::Done,
            Marked::Gone => return Outcome::Gone,
            Marked::Failed(error) => error,
        };
        match verdict(&error) {
            Verdict::Refused(reason) => Outcome::Refused(
                // The text names no one: Google's codes and our own words.
                reason,
                Some(error.to_string()),
            ),
            Verdict::Failing => Outcome::Failing,
            Verdict::Gone => Outcome::Gone,
            Verdict::Trouble => {
                let trouble = if is_away(&error) {
                    &mut self.away
                } else {
                    &mut self.sending
                };
                trouble.get_or_insert(error);
                Outcome::Unknown
            }
        }
    }

    fn into_error(self) -> Option<ProviderError> {
        let error = match (self.sending, self.asking) {
            (Some(error), _) => error,
            (None, Some(asking)) => return Some(asking),
            (None, None) => match self.away {
                Some(error) => error,
                None => return self.unread.map(ProviderError::from),
            },
        };
        // Everyone who was told of it has looked at it by now.
        let error = Arc::try_unwrap(error).unwrap_or_else(GmailError::OutcomeUnknown);
        Some(error.into())
    }
}

impl GmailMailbox {
    /// How Gmail has these messages now.
    pub(crate) async fn ask(
        &self,
        ids: Vec<ServerId>,
    ) -> Result<Vec<(ServerId, Told)>, ProviderError> {
        let known: Vec<MessageId> = ids.iter().filter_map(message_id).collect();
        let mut told: HashMap<MessageId, Told> = match self.client.message_summaries(&known).await {
            Ok(found) => {
                let labels = self.labels_of(found.iter().flatten()).await?;
                let told = found
                    .into_iter()
                    .map(|message| message.map_or(Told::Is(Answer::Gone), |it| is(&it, &labels)));
                known.iter().cloned().zip(told).collect()
            }
            // One of them, and nobody knows which.
            Err(error) if is_of_one_item(&error) => {
                let mut told = HashMap::new();
                for id in known {
                    let one = self.ask_one(&id).await?;
                    told.insert(id, one);
                }
                told
            }
            Err(error) => return Err(error.into()),
        };
        Ok(ids
            .into_iter()
            .map(|id| {
                // What is no id of Gmail's is not there.
                let told = message_id(&id).and_then(|id| told.remove(&id));
                (id, told.unwrap_or(Told::Is(Answer::Gone)))
            })
            .collect())
    }

    async fn ask_one(&self, id: &MessageId) -> Result<Told, ProviderError> {
        let found = match self
            .client
            .message_summaries(std::slice::from_ref(id))
            .await
        {
            Ok(mut found) => found.pop().flatten(),
            Err(error) if is_of_one_item(&error) => return Ok(Told::Nothing),
            Err(error) => return Err(error.into()),
        };
        let Some(message) = found else {
            return Ok(Told::Is(Answer::Gone));
        };
        let labels = self.labels_of(std::iter::once(&message)).await?;
        Ok(is(&message, &labels))
    }

    /// Sends changes of messages.
    pub(crate) async fn act(&self, work: Vec<MessageWork>) -> Result<MessagesSent, ProviderError> {
        let mut result = MessagesSent::default();
        let mut stop = Stop::default();
        let mut pieces = self.pieces(&work, &mut result, &mut stop).await?;
        let mut together: BTreeMap<Labelling, Vec<usize>> = BTreeMap::new();
        for (index, piece) in pieces.iter().enumerate() {
            let all = piece.as_ref().map(Piece::all).unwrap_or_default();
            if all != Labelling::default() {
                together.entry(all).or_default().push(index);
            }
        }
        for (change, indices) in together {
            let ids: Vec<MessageId> = indices
                .iter()
                .filter_map(|index| Some(pieces[*index].as_ref()?.id.clone()))
                .collect();
            let outcomes = self.send(&ids, &change, &mut stop).await;
            for (index, outcome) in indices.into_iter().zip(outcomes) {
                let Some(piece) = &mut pieces[index] else {
                    continue;
                };
                match outcome {
                    Outcome::Gone => {
                        result.gone.push(work[index].server_id.clone());
                        piece.set(&Sent::Unknown);
                    }
                    Outcome::Refused(..) if piece.steps.iter().flatten().count() > 1 => {
                        self.one_by_one(piece, &mut stop).await;
                    }
                    outcome => piece.set(&outcome.sent()),
                }
            }
        }
        result.report = work
            .into_iter()
            .zip(pieces)
            .map(|(work, piece)| {
                let sent = match piece {
                    // Whatever has nothing to change is as it should be.
                    Some(piece) => piece
                        .steps
                        .into_iter()
                        .map(|step| match step {
                            Ok(_) => Sent::Done,
                            Err(sent) => sent,
                        })
                        .collect(),
                    None => vec![Sent::Unknown; work.sends.len()],
                };
                (work, sent)
            })
            .collect();
        result.stopped = stop.into_error();
        Ok(result)
    }

    /// What is to be done to each message; `None` for one that is gone.
    async fn pieces(
        &self,
        work: &[MessageWork],
        result: &mut MessagesSent,
        stop: &mut Stop,
    ) -> Result<Vec<Option<Piece>>, ProviderError> {
        // Which of two labels of nearly one name a message has, only Gmail knows.
        let with_categories: Vec<MessageId> = work
            .iter()
            .filter(|one| {
                let is_it = |send: &Send| matches!(send, Send::Categories { .. });
                one.sends.iter().any(is_it)
            })
            .filter_map(|one| message_id(&one.server_id))
            .collect();
        let now = self.labels_on(&with_categories, stop).await?;
        let moves = |send: &Send| matches!(send, Send::Move { .. });
        let labels = if work.iter().any(|one| one.sends.iter().any(moves)) {
            self.labels_to_move().await?
        } else {
            Arc::default()
        };
        let mut pieces = Vec::with_capacity(work.len());
        for one in work {
            let id = message_id(&one.server_id);
            let Some(id) = id.filter(|id| !matches!(now.get(id), Some(On::Gone))) else {
                result.gone.push(one.server_id.clone());
                pieces.push(None);
                continue;
            };
            let mut steps = Vec::with_capacity(one.sends.len());
            for send in &one.sends {
                steps.push(match send {
                    Send::Read(read) => Ok(Labelling::one(SystemLabel::Unread, !read)),
                    // A star is there or not: what is done has none.
                    Send::Flag { status, .. } => Ok(Labelling::one(
                        SystemLabel::Starred,
                        *status == FlagStatus::Flagged,
                    )),
                    Send::Focus(_) => Err(Sent::Refused(FailureReason::NotAllowed, None)),
                    Send::Move {
                        server_id, places, ..
                    } => {
                        if let Some(folder) = labels.target(server_id) {
                            Ok(Labelling::into(folder, *places, &labels))
                        } else {
                            result.folder_gone = true;
                            Err(Sent::Refused(FailureReason::FolderGone, None))
                        }
                    }
                    Send::Categories { add, remove, .. } => match now.get(&id) {
                        Some(On::Labels(has)) => self.categories_of(add, remove, has, stop).await?,
                        // Its other changes need none of this.
                        Some(On::Unread(sent)) => Err(sent.clone()),
                        Some(On::Gone) | None => Err(Sent::Unknown),
                    },
                });
            }
            pieces.push(Some(Piece { id, steps }));
        }
        Ok(pieces)
    }

    /// Which labels these messages have. One that Gmail does not say it of keeps nobody else waiting.
    async fn labels_on(
        &self,
        ids: &[MessageId],
        stop: &mut Stop,
    ) -> Result<HashMap<MessageId, On>, ProviderError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let found = self.client.message_labels_each(ids).await?;
        self.labels_of(found.iter().flatten().flatten()).await?;
        let mut on = HashMap::with_capacity(ids.len());
        for (id, found) in ids.iter().zip(found) {
            let what = match found {
                Ok(Some(message)) => On::Labels(message.labels),
                Ok(None) => On::Gone,
                Err(error) if is_away(&error) => {
                    stop.unread.get_or_insert(error);
                    On::Unread(Sent::Unknown)
                }
                Err(error) if !matches!(verdict(&error), Verdict::Trouble) => {
                    tracing::debug!(%error, "the labels of a message could not be read");
                    On::Unread(Sent::Failing)
                }
                Err(error) => return Err(error.into()),
            };
            on.insert(id.clone(), what);
        }
        Ok(on)
    }

    /// Which labels give a message that `has` some the categories `add` and take `remove` from it. One that is not there is made. What else it
    /// has is left alone: another device may have put it on a moment ago.
    async fn categories_of(
        &self,
        add: &[CategoryName],
        remove: &[CategoryName],
        has: &[LabelId],
        stop: &mut Stop,
    ) -> Result<Step, ProviderError> {
        let mut labels = self.labels().await?;
        let mut change = Labelling::default();
        for name in add {
            let mut same = labels.named(name);
            if same.is_empty() {
                // Made elsewhere meanwhile, or not at all.
                labels = self.labels_now().await?;
                same = labels.named(name);
            }
            if same.is_empty() {
                if stop.is_on() {
                    return Ok(Err(Sent::Unknown));
                }
                let made = self
                    .client
                    .create_label(&LabelEdit::new().name(name.as_str()))
                    .await;
                match made {
                    Ok(made) => {
                        same.push(made.id);
                        labels = self.labels_now().await?;
                    }
                    Err(error) => {
                        let failed = Marked::Failed(Arc::new(error));
                        return Ok(Err(stop.outcome(failed).sent()));
                    }
                }
            }
            if !same.iter().any(|label| has.contains(label)) {
                change.add.extend(same.into_iter().take(1));
            }
        }
        let is_unwanted = |own: &CategoryName| remove.iter().any(|name| name.key() == own.key());
        change.remove = has
            .iter()
            .filter(|label| labels.category(label).is_some_and(is_unwanted))
            .cloned()
            .collect();
        Ok(Ok(change))
    }

    /// Changes the labels of these messages, which all get the same, and finds out what a "not found" was of.
    async fn send(&self, ids: &[MessageId], change: &Labelling, stop: &mut Stop) -> Vec<Outcome> {
        let outcomes = self.request(ids, change, stop).await;
        self.explained(ids, change, outcomes, stop).await
    }

    async fn request(
        &self,
        ids: &[MessageId],
        change: &Labelling,
        stop: &mut Stop,
    ) -> Vec<Outcome> {
        if stop.is_on() {
            return ids.iter().map(|_| Outcome::Unknown).collect();
        }
        let mut outcomes: Vec<Outcome> = ids.iter().map(|_| Outcome::Done).collect();
        if !(change.add.is_empty() && change.remove.is_empty()) {
            let marked = match LabelChange::new(change.add.clone(), change.remove.clone()) {
                Ok(change) => self.client.change_labels(ids, &change).await,
                Err(error) => Err(error),
            };
            outcomes = outcomes_of(ids, marked, stop);
        }
        if change.bin && !stop.is_on() {
            let (indices, there): (Vec<usize>, Vec<MessageId>) = outcomes
                .iter()
                .zip(ids)
                .enumerate()
                .filter(|(_, (outcome, _))| matches!(outcome, Outcome::Done))
                .map(|(index, (_, id))| (index, id.clone()))
                .unzip();
            if !there.is_empty() {
                let marked = self.client.trash(&there).await;
                for (index, outcome) in indices.into_iter().zip(outcomes_of(&there, marked, stop)) {
                    outcomes[index] = outcome;
                }
            }
        } else if change.bin {
            // Its labels are changed, and it is not in the bin.
            for outcome in &mut outcomes {
                if matches!(outcome, Outcome::Done) {
                    *outcome = Outcome::Unknown;
                }
            }
        }
        outcomes
    }

    /// What is "not found" may be the message, or a label that went meanwhile: **only a message that Gmail does not give either is gone**,
    /// as one that is said to be is taken away here. With a label that went it is nobody's refusal: the labels are read again, and the
    /// message is asked about before its change is sent anew.
    async fn explained(
        &self,
        ids: &[MessageId],
        change: &Labelling,
        mut outcomes: Vec<Outcome>,
        stop: &mut Stop,
    ) -> Vec<Outcome> {
        let of = |outcomes: &[Outcome], is: fn(&Outcome) -> bool| -> Vec<usize> {
            let all = outcomes.iter().enumerate();
            all.filter_map(|(index, outcome)| is(outcome).then_some(index))
                .collect()
        };
        let missing = of(&outcomes, |outcome| matches!(outcome, Outcome::Gone));
        let refused = of(&outcomes, |outcome| matches!(outcome, Outcome::Refused(..)));
        if missing.is_empty() && refused.is_empty() {
            return outcomes;
        }
        let mut is_there = HashMap::new();
        if !missing.is_empty() {
            let asked: Vec<MessageId> = missing.iter().map(|index| ids[*index].clone()).collect();
            is_there = self.are_there(&asked, stop).await;
        }
        let has_lost_a_label = self.is_a_label_gone(change, stop).await;
        for index in missing {
            outcomes[index] = match is_there.get(&ids[index]) {
                Some(false) => Outcome::Gone,
                // It is there, and Gmail does not find it: that is Gmail's trouble, and passes.
                Some(true) if has_lost_a_label == Some(false) => Outcome::Failing,
                _ => Outcome::Unknown,
            };
        }
        for index in refused {
            if has_lost_a_label != Some(false) {
                outcomes[index] = Outcome::Unknown;
            }
        }
        outcomes
    }

    /// Whether Gmail has these messages. What it did not say of is not in it.
    async fn are_there(&self, ids: &[MessageId], stop: &mut Stop) -> HashMap<MessageId, bool> {
        if stop.is_on() {
            return HashMap::new();
        }
        match self.client.message_labels(ids).await {
            Ok(found) => {
                let is_there = found.iter().map(Option::is_some);
                ids.iter().cloned().zip(is_there).collect()
            }
            Err(error) => {
                // The trouble of one of them ends nothing: each is asked about by itself later.
                if !is_of_one_item(&error) {
                    stop.asking.get_or_insert(error.into());
                }
                HashMap::new()
            }
        }
    }

    /// Whether a label of this change went meanwhile; `None` when nobody could say.
    async fn is_a_label_gone(&self, change: &Labelling, stop: &mut Stop) -> Option<bool> {
        if change.own().next().is_none() {
            return Some(false);
        }
        if stop.is_on() {
            return None;
        }
        match self.labels_now().await {
            Ok(labels) => Some(change.own().any(|label| !labels.knows(label))),
            // What was sent before it stays reported.
            Err(error) => {
                stop.asking.get_or_insert(error);
                None
            }
        }
    }

    /// Sends each change of a message by itself: Gmail refused them together.
    async fn one_by_one(&self, piece: &mut Piece, stop: &mut Stop) {
        for index in 0..piece.steps.len() {
            let Ok(change) = piece.steps[index].clone() else {
                continue;
            };
            let id = std::slice::from_ref(&piece.id);
            let outcome = self.send(id, &change, stop).await.pop();
            let outcome = outcome.unwrap_or(Outcome::Unknown);
            piece.steps[index] = Err(outcome.sent());
        }
    }

    /// Nothing is deleted for good here; how the messages are now is said.
    pub(crate) async fn delete_forever(&self, work: Vec<DeletionWork>) -> Deleted {
        let mut deleted = Deleted::default();
        if let Err(error) = self.for_good(work, &mut deleted).await {
            deleted.stopped = Some(error);
        }
        deleted
    }

    async fn for_good(
        &self,
        work: Vec<DeletionWork>,
        deleted: &mut Deleted,
    ) -> Result<(), ProviderError> {
        let ids: Vec<(ServerId, Option<MessageId>)> = work
            .into_iter()
            .map(|one| {
                let id = message_id(&one.server_id);
                (one.server_id, id)
            })
            .collect();
        let known: Vec<MessageId> = ids.iter().filter_map(|(_, id)| id.clone()).collect();
        let found = self.client.message_summaries_each(&known).await?;
        let labels = self.labels_of(found.iter().flatten().flatten()).await?;
        let mut found = found.into_iter();
        for (server_id, id) in ids {
            // What is no id of Gmail's is not there.
            let found = id.and_then(|_| found.next()).unwrap_or(Ok(None));
            let result = match found {
                Ok(None) => DeletionResult::Gone,
                Ok(Some(message)) => match is(&message, &labels) {
                    Told::Is(there @ Answer::There(..)) => {
                        DeletionResult::Refused(FailureReason::NotAllowed, None, there)
                    }
                    Told::Is(Answer::Gone) => DeletionResult::Gone,
                    Told::NotFound | Told::Nothing => DeletionResult::Failing(None),
                },
                Err(error) if !matches!(verdict(&error), Verdict::Trouble) => {
                    DeletionResult::Failing(None)
                }
                // It is no try of this one, and the others are told.
                Err(error) => {
                    deleted.stopped.get_or_insert(error.into());
                    continue;
                }
            };
            deleted.results.push((server_id, result));
        }
        Ok(())
    }

    /// Sends one change of the list of labels.
    pub(crate) async fn change_category(
        &self,
        work: &CategoryWork,
    ) -> Result<CategorySent, ProviderError> {
        let colour = |to: CategoryColour, mut edit: LabelEdit| {
            if let Some(colour) = colours::to_gmail(to) {
                edit = edit.color(colour);
            }
            edit
        };
        let gone = || Ok(CategorySent::Result(CategoryResult::Gone));
        let answer = match &work.task {
            CategoryTask::ReadList => {
                return match self.client.labels().await {
                    Ok(labels) => {
                        let snoozed = self.known().snoozed.clone();
                        let list = Labels::new(labels, snoozed.as_ref()).categories().to_vec();
                        Ok(CategorySent::List(list, None))
                    }
                    Err(error) => category_trouble(error),
                };
            }
            CategoryTask::Create(to) => {
                let label = colour(*to, LabelEdit::new().name(work.name.as_str()));
                match self.client.create_label(&label).await {
                    Ok(made) => Ok(Some(made)),
                    Err(error) => {
                        let refused = category_trouble(error)?;
                        // The mailbox may have one of that name already, from somewhere else.
                        if let CategorySent::Result(refused @ CategoryResult::Refused(..)) = refused
                        {
                            return Ok(CategorySent::List(self.categories().await?, Some(refused)));
                        }
                        return Ok(refused);
                    }
                }
            }
            CategoryTask::Recolour(id, to) => match LabelId::new(id.as_str()) {
                Some(id) => {
                    let edit = colour(*to, LabelEdit::new());
                    self.client.edit_label(&id, &edit).await.map(Some)
                }
                None => return gone(),
            },
            CategoryTask::Delete(id) => match LabelId::new(id.as_str()) {
                Some(id) => self.client.delete_label(&id).await.map(|()| None),
                None => return gone(),
            },
        };
        // They are not as they were any more.
        self.known().labels = None;
        match answer {
            Ok(Some(label)) => Ok(CategorySent::Result(
                Labels::new(vec![label], None)
                    .categories()
                    .first()
                    .map_or(CategoryResult::Failing, |one| {
                        CategoryResult::Now(one.clone())
                    }),
            )),
            Ok(None) => gone(),
            Err(error) => category_trouble(error),
        }
    }
}

/// Nobody's mail goes to Focused or Other here.
pub(crate) const fn change_sender() -> SenderResult {
    SenderResult::Refused(FailureReason::NotAllowed, None)
}

fn is(message: &my_mail_gmail::Message, labels: &Labels) -> Told {
    let Some(placed) = map::placed(message, labels) else {
        return Told::Nothing;
    };
    let place = placed
        .place
        .unwrap_or(Whereabouts::Places(labels.marks(&message.labels).places));
    Told::Is(Answer::There(Box::new(placed.message), place))
}

fn outcomes_of(
    ids: &[MessageId],
    marked: Result<Vec<Marked>, GmailError>,
    stop: &mut Stop,
) -> Vec<Outcome> {
    match marked {
        Ok(marked) => marked.into_iter().map(|one| stop.outcome(one)).collect(),
        // Nothing in the request was looked at.
        Err(error) => {
            stop.away_times += usize::from(is_away(&error));
            let error = Arc::new(error);
            ids.iter()
                .map(|_| stop.outcome(Marked::Failed(Arc::clone(&error))))
                .collect()
        }
    }
}

fn category_trouble(error: GmailError) -> Result<CategorySent, ProviderError> {
    Ok(CategorySent::Result(match verdict(&error) {
        Verdict::Refused(reason) => CategoryResult::Refused(reason, Some(error.to_string())),
        Verdict::Failing => CategoryResult::Failing,
        Verdict::Gone => CategoryResult::Gone,
        Verdict::Trouble => return Err(error.into()),
    }))
}
