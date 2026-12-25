//! What the user changed, on its way to the server: one piece of the store's queue at a time.
//!
//! The store decides what is sent and keeps it until the server has it ([`my_mail_store::Work`]);
//! this module does it and says honestly what came of it. The rules:
//!
//! - **Only what was answered is done.** A request whose answer is lost is reported as unknown, and
//!   the store has the message asked for before anything about it is sent again.
//! - **No connection, a throttled mailbox and a sign-in that ran out are nobody's refusal.** The
//!   work stays as it is and the engine waits, as for reading.
//! - **A refusal is of one change of one message.** The others go on.
//! - **Nothing is deleted for good on old knowledge.** Right before, the server is asked where the
//!   message is and whether that folder still lies in Deleted Items or Junk Email, and whether a folder
//!   is empty and still lies there. Each message is looked at and deleted by itself, so none waits for
//!   the look at another; the thing itself is looked at last, straight before; and all of that has
//!   [`CHECK_HOLDS`], or nothing is deleted and it is tried again later. The deletion then goes through
//!   the folders it was just seen in, after a request that finds it there
//!   ([`GraphClient::delete_message_forever`], which says what of that Microsoft does not promise). Without
//!   that promise, what is left is the time between two requests that follow each other, and for a
//!   folder above, or for mail that comes into the folder being deleted, there is no such request at all.
//!
//! [`MessageAction`]s that follow a failed one on the same message come back as
//! [`ActionOutcome::Skipped`]. Here every action sets one thing the user asked for by itself, so a
//! skipped one is asked about and then sent without the one before it. That could not be said of a
//! copy followed by a delete, which is never sent from here.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::{StreamExt as _, TryStreamExt as _};
use jiff::tz::TimeZone;
use my_mail_graph as graph;
use my_mail_graph::{
    AccessTokens, ActionOutcome, Destination, Erased, ErrorKind, GraphClient, GraphError,
    MessageAction, WellKnownFolder,
};
use my_mail_model::{
    CategoryColour, CategoryName, Classification, FailureReason, FlagStatus, FolderRole,
    RemoteFolder, ServerId, Whereabouts, address_key,
};
use my_mail_store::{
    Answer, CategoryResult, CategoryTask, CategoryWork, DeletionResult, DeletionWork, FolderResult,
    FolderTask, FolderWork, MessageWork, NewParent, RemoteCategory, SeenIn, Send, SenderResult,
    SenderWork, Sent,
};
use tokio::time::Instant;

use super::sync::is_of_one_item;
use super::{days, folder_id, map, message_id, unusable};
use crate::changes::{CategorySent, Deleted, FolderSent, MessagesSent};
use crate::error::ProviderError;

/// How many messages are asked for at once.
const QUESTIONS_AT_ONCE: usize = 4;
/// How long looking at one thing and deleting it for good may take, from the first question until the
/// deletion is sent. A few requests on a slow connection, and no more: whoever takes the thing out
/// meanwhile, on another device, may be too late.
const CHECK_HOLDS: Duration = Duration::from_secs(5);
/// How many folders are followed upwards: more than a mailbox can have one inside the other.
const MAX_DEPTH: usize = 300;

/// What a failed request means for the change it carried.
#[derive(Debug)]
enum Verdict {
    /// The server says no.
    Refused(FailureReason, Option<String>),
    /// The server failed at this one.
    Failing,
    /// Nothing about this change: the connection, the mailbox or the sign-in is the trouble, or
    /// nobody knows what became of it.
    Trouble(GraphError),
}

/// Whether the service has no time, and not this one item its trouble. By Microsoft's list
/// (<https://learn.microsoft.com/en-us/graph/errors>) a 503 is "temporarily unavailable for maintenance or is overloaded", a 504 a
/// server behind it that did not answer in time, and both pass; a 502 is a 504's like. A 500 is "an internal server error while
/// processing the request": when it comes back it is the request's, unless its code
/// says busy. One that says when to come back speaks for the whole mailbox.
fn is_of_the_service(error: &GraphError) -> bool {
    error.retry_after().is_some()
        || error
            .service_error()
            .is_none_or(|error| error.status() != 500 || error.is_busy())
}

/// Whether the server failed at this one item. A look before something is deleted counts as a try of it only then.
fn fails_at_this(error: &GraphError) -> bool {
    let is_away = error.kind() == ErrorKind::ServiceUnavailable && is_of_the_service(error);
    is_of_one_item(error) && !is_away
}

fn verdict(error: GraphError) -> Verdict {
    match error.kind() {
        ErrorKind::SignInAgain
        | ErrorKind::Offline
        | ErrorKind::Throttled
        | ErrorKind::MailboxUnavailable
        | ErrorKind::OutcomeUnknown
        | ErrorKind::Cancelled => Verdict::Trouble(error),
        ErrorKind::ServiceUnavailable if is_of_the_service(&error) => Verdict::Trouble(error),
        ErrorKind::ServiceUnavailable => Verdict::Failing,
        ErrorKind::NotFound => Verdict::Refused(FailureReason::FolderGone, None),
        ErrorKind::AccessDenied => refused(FailureReason::NotAllowed, &error),
        ErrorKind::QuotaExceeded => refused(FailureReason::MailboxFull, &error),
        ErrorKind::AlreadyExists => refused(FailureReason::NameTaken, &error),
        _ => match error {
            GraphError::Rejected(_) | GraphError::InvalidInput(_) => {
                refused(FailureReason::Refused, &error)
            }
            // An answer that makes no sense: it may well have been done.
            GraphError::Decode(_) | GraphError::UnexpectedResponse { .. } => Verdict::Failing,
            _ if error.kind() == ErrorKind::TooLarge => refused(FailureReason::Refused, &error),
            _ => Verdict::Trouble(error),
        },
    }
}

/// The error's text names no one: Microsoft's codes and our own words.
fn refused(reason: FailureReason, error: &GraphError) -> Verdict {
    Verdict::Refused(reason, Some(error.to_string()))
}

// ----- Messages -----

/// How the server has a message now; `None` when it fails to say.
pub(crate) async fn look<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &ServerId,
) -> Result<Option<Answer>, ProviderError> {
    look_unless(graph, id, is_of_one_item).await
}

/// How the server has a message now; `None` when it fails to say, with an error that `fails` says is this message's.
async fn look_unless<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &ServerId,
    fails: impl Fn(&GraphError) -> bool,
) -> Result<Option<Answer>, ProviderError> {
    let record = match graph.fetch_message(&message_id(id)?).await {
        Ok(Some(record)) => record,
        Ok(None) => return Ok(Some(Answer::Gone)),
        Err(error) => {
            return if fails(&error) {
                Ok(None)
            } else {
                Err(error.into())
            };
        }
    };
    if !map::is_whole(&record) {
        return Ok(None);
    }
    let folder = record.folder_id.as_ref().and_then(map::folder_id);
    Ok(map::message(&record)
        .zip(folder)
        .map(|(message, folder)| Answer::There(Box::new(message), Whereabouts::Folder(folder))))
}

/// Asks for several messages.
pub(crate) async fn ask<T: AccessTokens>(
    graph: &GraphClient<T>,
    ids: Vec<ServerId>,
) -> Result<Vec<(ServerId, Option<Answer>)>, ProviderError> {
    futures_util::stream::iter(ids)
        .map(|id| async move {
            let answer = look(graph, &id).await?;
            Ok((id, answer))
        })
        .buffered(QUESTIONS_AT_ONCE)
        .try_collect()
        .await
}

/// The requests of one change: usually one.
fn actions(send: &Send, zone: &TimeZone) -> Result<Vec<MessageAction>, ProviderError> {
    Ok(match send {
        Send::Read(read) => vec![MessageAction::SetRead(*read)],
        Send::Flag {
            status,
            dates,
            clear_first,
        } => {
            let flag = match (status, dates) {
                (FlagStatus::NotFlagged, _) => graph::FlagChange::Clear,
                (FlagStatus::Complete, _) => graph::FlagChange::Complete,
                (FlagStatus::Flagged, None) => graph::FlagChange::Flag,
                (FlagStatus::Flagged, Some(dates)) => {
                    let day = |day| {
                        days::to_server(day, zone).ok_or(GraphError::InvalidInput(
                            "the day of the flag is out of range",
                        ))
                    };
                    graph::FlagChange::FlagUntil {
                        start: day(dates.start)?,
                        due: day(dates.due)?,
                    }
                }
            };
            let clear = clear_first.then_some(graph::FlagChange::Clear);
            clear
                .into_iter()
                .chain([flag])
                .map(MessageAction::SetFlag)
                .collect()
        }
        Send::Focus(to) => vec![MessageAction::SetInference(inference(*to))],
        Send::Categories { all, .. } => vec![MessageAction::SetCategories(
            all.iter().map(|name| name.as_str().to_owned()).collect(),
        )],
        Send::Move { server_id, .. } => {
            vec![MessageAction::Move(folder_id(server_id)?.into())]
        }
    })
}

fn inference(to: Classification) -> graph::Inference {
    match to {
        Classification::Focused => graph::Inference::Focused,
        Classification::Other => graph::Inference::Other,
    }
}

/// Sends the changes of messages.
pub(crate) async fn send_messages<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: Vec<MessageWork>,
) -> Result<MessagesSent, ProviderError> {
    let zone = TimeZone::system();
    let mut requests = Vec::new();
    // For each change, how many requests it takes. `None` for a message with one that cannot even be asked for.
    let mut counts: Vec<Option<Vec<usize>>> = Vec::with_capacity(work.len());
    for one in &work {
        counts.push(match requests_of(one, &zone) {
            Ok((of_message, numbers)) => {
                requests.extend(of_message);
                Some(numbers)
            }
            Err(error) => {
                tracing::debug!(%error, "a change that cannot be sent");
                None
            }
        });
    }
    let report = graph.act(&requests).await;
    let mut outcomes = report.outcomes.into_iter();
    let mut sent = MessagesSent {
        stopped: report.stopped.map(ProviderError::Graph),
        ..MessagesSent::default()
    };
    for (one, counts) in work.into_iter().zip(counts) {
        let Some(counts) = counts else {
            let refused = Sent::Refused(FailureReason::Refused, None);
            let results = vec![refused; one.sends.len()];
            sent.report.push((one, results));
            continue;
        };
        let mut results = Vec::with_capacity(counts.len());
        let mut is_there = None;
        for (send, count) in one.sends.iter().zip(counts) {
            let mut result = Sent::Done;
            for outcome in outcomes.by_ref().take(count) {
                let this = outcome_of(outcome, &mut sent.stopped);
                // The first that was not done says what became of the change.
                if result == Sent::Done {
                    result = this;
                }
            }
            // "Not found" does not say what: the message, or the folder it was to go to.
            if matches!(result, Sent::Refused(FailureReason::FolderGone, _)) {
                if is_there.is_none() && sent.stopped.is_none() {
                    is_there = match look(graph, &one.server_id).await {
                        Ok(answer) => answer,
                        Err(error) => {
                            sent.stopped = Some(error);
                            None
                        }
                    };
                }
                let moves = matches!(send, Send::Move { .. });
                match &is_there {
                    Some(Answer::There(..)) if moves => sent.folder_gone = true,
                    Some(Answer::There(..)) => result = Sent::Failing,
                    _ => result = Sent::Unknown,
                }
            }
            results.push(result);
        }
        if is_there == Some(Answer::Gone) {
            sent.gone.push(one.server_id.clone());
        }
        sent.report.push((one, results));
    }
    Ok(sent)
}

/// The requests of a message's changes, and how many each change takes.
type Requests = (Vec<(graph::MessageId, MessageAction)>, Vec<usize>);

fn requests_of(one: &MessageWork, zone: &TimeZone) -> Result<Requests, ProviderError> {
    let id = message_id(&one.server_id)?;
    let mut requests = Vec::new();
    let mut numbers = Vec::with_capacity(one.sends.len());
    for send in &one.sends {
        let actions = actions(send, zone)?;
        numbers.push(actions.len());
        requests.extend(actions.into_iter().map(|action| (id.clone(), action)));
    }
    Ok((requests, numbers))
}

/// Whether trouble with one thing can be that thing's own, although it looks like the service's: no time and no word until when, or no
/// answer within an answer. Then the others are still sent. **It is never a try of the change**: a service without time ends none, and the
/// store lets the others go past it.
fn may_be_its_own(error: &GraphError) -> bool {
    error.retry_after().is_none()
        && (matches!(
            error.kind(),
            ErrorKind::ServiceUnavailable | ErrorKind::OutcomeUnknown
        ) || matches!(error, GraphError::CheckAgain))
}

fn outcome_of(outcome: ActionOutcome, stopped: &mut Option<ProviderError>) -> Sent {
    match outcome {
        ActionOutcome::Done | ActionOutcome::Copied(_) => Sent::Done,
        ActionOutcome::Failed(error) => match verdict(error) {
            Verdict::Refused(reason, details) => Sent::Refused(reason, details),
            Verdict::Failing => Sent::Failing,
            // No time or no answer ends no change, also when others were answered.
            Verdict::Trouble(error) => {
                stopped.get_or_insert(ProviderError::Graph(error));
                Sent::Unknown
            }
        },
        _ => Sent::Unknown,
    }
}

/// Whether a folder lies in another, at any depth.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Lies {
    /// By this way: the folder, the one it is in, and so on up to the other.
    Inside(Vec<graph::FolderId>),
    Outside,
    /// The server does not say.
    Unclear,
}

/// Whether `folder` is `bin` or lies in it, as the server says now.
async fn lies<T: AccessTokens>(
    graph: &GraphClient<T>,
    folder: &ServerId,
    bin: &ServerId,
) -> Result<Lies, ProviderError> {
    let mut at = folder.clone();
    let mut passed = HashSet::new();
    let mut way = vec![folder_id(&at)?];
    while at != *bin {
        if passed.len() == MAX_DEPTH || !passed.insert(at.clone()) {
            return Ok(Lies::Outside);
        }
        let parent = match graph.fetch_folder(&folder_id(&at)?).await {
            Ok(Some(record)) => record.parent_id.as_ref().and_then(map::folder_id),
            // Above the top of the tree, which is a folder too, there is none to be had. (Or it has
            // just gone, and then nothing in it is left to delete.)
            Ok(None) => None,
            Err(error) => {
                return if fails_at_this(&error) {
                    Ok(Lies::Unclear)
                } else {
                    Err(error.into())
                };
            }
        };
        let Some(parent) = parent else {
            return Ok(Lies::Outside);
        };
        way.push(folder_id(&parent)?);
        at = parent;
    }
    Ok(Lies::Inside(way))
}

/// What a look at something that is to be deleted for good says.
enum Seen<R> {
    /// It is not to be deleted, or cannot be now; this is what came of it.
    Settled(R),
    /// It is where the user saw it, by this way.
    There(Vec<graph::FolderId>),
}

/// Whether a message is still where the user saw it, and how it is now.
async fn see_message<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &DeletionWork,
) -> Result<(Seen<DeletionResult>, Option<Answer>), ProviderError> {
    // The folders first: the message is looked at last, right before it goes.
    let mut places = Vec::with_capacity(work.folders.len());
    for SeenIn { folder, bin } in &work.folders {
        let lies = match bin {
            Some(bin) => lies(graph, folder, bin).await?,
            None => Lies::Inside(vec![folder_id(folder)?]),
        };
        places.push((folder, lies));
    }
    let there = match look_unless(graph, &work.server_id, fails_at_this).await? {
        Some(there @ Answer::There(..)) => there,
        Some(Answer::Gone) => return Ok((Seen::Settled(DeletionResult::Gone), None)),
        // The server fails to say where it is: not now.
        None => return Ok((Seen::Settled(DeletionResult::Failing(None)), None)),
    };
    let place = match &there {
        Answer::There(_, Whereabouts::Folder(now_in)) => {
            places.into_iter().find(|(folder, _)| *folder == now_in)
        }
        Answer::There(_, Whereabouts::Places(_)) | Answer::Gone => None,
    };
    Ok(match place {
        Some((_, Lies::Inside(way))) => (Seen::There(way), Some(there)),
        Some((_, Lies::Unclear)) => {
            let failing = DeletionResult::Failing(Some(there));
            (Seen::Settled(failing), None)
        }
        Some((_, Lies::Outside)) | None => {
            let elsewhere = DeletionResult::MovedElsewhere(there);
            (Seen::Settled(elsewhere), None)
        }
    })
}

/// Deletes one message for good, if it is still where the user saw it.
async fn delete_one<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &DeletionWork,
) -> Result<DeletionResult, ProviderError> {
    let latest = Instant::now() + CHECK_HOLDS;
    let (way, there) = match see_message(graph, work).await? {
        (Seen::There(way), there) => (way, there),
        (Seen::Settled(result), _) => return Ok(result),
    };
    // Looking took too long for the answers to be trusted.
    if Instant::now() > latest {
        return Ok(DeletionResult::Failing(there));
    }
    let id = message_id(&work.server_id)?;
    let error = match graph.delete_message_forever(&id, &way, latest).await {
        Ok(Erased::Done) => return Ok(DeletionResult::Gone),
        // Between the look and now it went somewhere else, or was deleted.
        Ok(Erased::NotThere) => {
            return Ok(match see_message(graph, work).await? {
                (Seen::Settled(result), _) => result,
                // It is there, and the server does not find it there: not now.
                (Seen::There(_), there) => DeletionResult::Failing(there),
            });
        }
        Err(error) => error,
    };
    match (verdict(error), there) {
        (Verdict::Refused(reason, details), Some(there)) => {
            Ok(DeletionResult::Refused(reason, details, there))
        }
        (Verdict::Refused(..) | Verdict::Failing, there) => Ok(DeletionResult::Failing(there)),
        // It stays in the queue, and is looked for before it is tried again.
        (Verdict::Trouble(error), _) => Err(error.into()),
    }
}

fn is_maybe_its_own(error: &ProviderError) -> bool {
    matches!(error, ProviderError::Graph(error) if may_be_its_own(error))
}

/// Deletes messages for good, those that are still where the user saw them; each by itself.
pub(crate) async fn delete<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: Vec<DeletionWork>,
) -> Deleted {
    // Once the connection, the mailbox or the sign-in is in trouble no other is begun. Those on their
    // way are waited for: what became of them has to be kept. Trouble that may be one message's holds up no other.
    let trouble = AtomicBool::new(false);
    let outcomes: Vec<_> = futures_util::stream::iter(work)
        .map(|one| {
            let trouble = &trouble;
            async move {
                if trouble.load(Ordering::Relaxed) {
                    return None;
                }
                let result = delete_one(graph, &one).await;
                if result.as_ref().is_err_and(|error| !is_maybe_its_own(error)) {
                    trouble.store(true, Ordering::Relaxed);
                }
                Some((one.server_id, result))
            }
        })
        .buffered(QUESTIONS_AT_ONCE)
        .collect()
        .await;
    let mut done = Deleted::default();
    for (id, result) in outcomes.into_iter().flatten() {
        match result {
            Ok(result) => done.results.push((id, result)),
            // It is looked for before it is tried again.
            Err(error) => {
                done.stopped.get_or_insert(error);
            }
        }
    }
    done
}

// ----- Folders -----

/// Sends one change of a folder. `role` gives the role of a folder by its id.
pub(crate) async fn send_folder<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &FolderWork,
    role: impl Fn(&ServerId) -> FolderRole,
) -> Result<FolderSent, ProviderError> {
    let remote = |record: &graph::FolderRecord| -> Result<RemoteFolder, ProviderError> {
        let id = map::folder_id(&record.id).ok_or_else(unusable)?;
        Ok(map::folder(record, None, role(&id)).ok_or_else(unusable)?)
    };
    let answer = match &work.task {
        FolderTask::Create { parent, name } => {
            let parent = parent.as_ref().map(folder_id).transpose()?;
            match graph.create_folder(parent.as_ref(), name.as_str()).await {
                Err(GraphError::AlreadyExists(error)) => {
                    return Ok(FolderSent::Taken(Some(error.to_string())));
                }
                Ok(record) => {
                    return Ok(FolderSent::Result(FolderResult::Made(remote(&record)?)));
                }
                answer => answer,
            }
        }
        FolderTask::Change {
            server_id,
            name,
            parent,
            to_deleted_items,
        } => {
            let id = folder_id(server_id)?;
            if work.unsure {
                // The last request may have arrived: what is left to do, the store finds out.
                return now(graph, &id, remote).await;
            }
            // One request at a time: the store has the rest sent after this one is reported.
            match (parent, name) {
                (Some(_), _) if *to_deleted_items => graph.delete_folder(&id).await,
                (Some(parent), name) => {
                    let to = match parent {
                        NewParent::Folder(parent) => Destination::Folder(folder_id(parent)?),
                        NewParent::Top => Destination::WellKnown(WellKnownFolder::Root),
                    };
                    match (graph.move_folder(&id, &to).await, name) {
                        // Its new name may be free there.
                        (Err(GraphError::AlreadyExists(_)), Some(name)) => {
                            graph.rename_folder(&id, name.as_str()).await
                        }
                        (answer, _) => answer,
                    }
                }
                (None, Some(name)) => graph.rename_folder(&id, name.as_str()).await,
                (None, None) => return now(graph, &id, remote).await,
            }
        }
        FolderTask::DeleteForever { server_id, bin } => {
            return delete_folder(graph, server_id, bin.as_ref(), remote).await;
        }
    };
    match answer {
        Ok(record) => Ok(FolderSent::Result(FolderResult::Now(remote(&record)?))),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            // The folder itself, or the one it was to go to.
            if let FolderTask::Change { server_id, .. } = &work.task {
                match graph.fetch_folder(&folder_id(server_id)?).await {
                    Ok(None) => return Ok(FolderSent::Result(FolderResult::Gone)),
                    Ok(Some(_)) => {}
                    Err(error) => return folder_trouble(error),
                }
            }
            folder_trouble(error)
        }
        Err(error) => folder_trouble(error),
    }
}

/// Whether a folder is empty and still in `bin`, by the folder it lies in and those above.
async fn see_folder<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &graph::FolderId,
    bin: Option<&ServerId>,
    remote: impl Fn(&graph::FolderRecord) -> Result<RemoteFolder, ProviderError>,
    latest: Instant,
) -> Result<Seen<FolderSent>, ProviderError> {
    let settled = |result| Ok(Seen::Settled(FolderSent::Result(result)));
    // The folder it was in, and the way up from there.
    let mut known: Option<(ServerId, Vec<graph::FolderId>)> = None;
    loop {
        let there = match graph.fetch_folder(id).await {
            Ok(Some(there)) => there,
            Ok(None) => return settled(FolderResult::Gone),
            Err(error) => return Ok(Seen::Settled(folder_trouble(error)?)),
        };
        let parent = there.parent_id.as_ref().and_then(map::folder_id);
        let (Some(parent), Some(bin)) = (parent, bin) else {
            return settled(FolderResult::MovedElsewhere(remote(&there)?));
        };
        let looked_last = known.as_ref().is_some_and(|(was, _)| *was == parent);
        if !looked_last {
            match lies(graph, &parent, bin).await? {
                Lies::Inside(way) => known = Some((parent, way)),
                Lies::Outside => {
                    return settled(FolderResult::MovedElsewhere(remote(&there)?));
                }
                Lies::Unclear => return settled(FolderResult::Failing),
            }
        }
        if there.total_count > 0 || there.child_folder_count > 0 {
            return settled(FolderResult::Refused(FailureReason::NotEmpty, None));
        }
        if Instant::now() > latest {
            return settled(FolderResult::Failing);
        }
        // The way up was asked for after the folder: mail may have come in since, so once more. In
        // Deleted Items itself there was nothing to ask.
        if let Some((_, way)) = known.take_if(|(_, way)| looked_last || way.len() == 1) {
            return Ok(Seen::There(way));
        }
    }
}

/// Deletes a folder for good, if it is empty and still in `bin`.
async fn delete_folder<T: AccessTokens>(
    graph: &GraphClient<T>,
    server_id: &ServerId,
    bin: Option<&ServerId>,
    remote: impl Fn(&graph::FolderRecord) -> Result<RemoteFolder, ProviderError>,
) -> Result<FolderSent, ProviderError> {
    let id = folder_id(server_id)?;
    let latest = Instant::now() + CHECK_HOLDS;
    let way = match see_folder(graph, &id, bin, &remote, latest).await? {
        Seen::There(way) => way,
        Seen::Settled(sent) => return Ok(sent),
    };
    match graph.delete_folder_forever(&id, &way, latest).await {
        Ok(Erased::Done) => Ok(FolderSent::Result(FolderResult::Gone)),
        // Between the look and now it went somewhere else, or was deleted.
        Ok(Erased::NotThere) => {
            let latest = Instant::now() + CHECK_HOLDS;
            Ok(match see_folder(graph, &id, bin, &remote, latest).await? {
                Seen::Settled(sent) => sent,
                // It is there, and the server does not find it there: not now.
                Seen::There(_) => FolderSent::Result(FolderResult::Failing),
            })
        }
        Err(error) => folder_trouble(error),
    }
}

/// How the server has a folder.
async fn now<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &graph::FolderId,
    remote: impl Fn(&graph::FolderRecord) -> Result<RemoteFolder, ProviderError>,
) -> Result<FolderSent, ProviderError> {
    match graph.fetch_folder(id).await {
        Ok(Some(record)) => Ok(FolderSent::Result(FolderResult::Now(remote(&record)?))),
        Ok(None) => Ok(FolderSent::Result(FolderResult::Gone)),
        Err(error) => folder_trouble(error),
    }
}

fn folder_trouble(error: GraphError) -> Result<FolderSent, ProviderError> {
    Ok(FolderSent::Result(match verdict(error) {
        Verdict::Refused(reason, details) => FolderResult::Refused(reason, details),
        Verdict::Failing => FolderResult::Failing,
        Verdict::Trouble(error) => return Err(error.into()),
    }))
}

// ----- Categories and senders -----

/// A category as my-mail keeps it. One whose name is nothing once cleaned is left out: no message
/// shows it.
fn category(category: &graph::Category) -> Option<RemoteCategory> {
    Some(RemoteCategory {
        server_id: category.id.as_str().parse().ok()?,
        name: CategoryName::new(&category.name)?,
        colour: category
            .color
            .number()
            .and_then(CategoryColour::preset)
            .unwrap_or(CategoryColour::NONE),
    })
}

/// The mailbox's list.
pub(crate) async fn categories<T: AccessTokens>(
    graph: &GraphClient<T>,
) -> Result<Vec<RemoteCategory>, GraphError> {
    Ok(graph
        .categories()
        .await?
        .iter()
        .filter_map(category)
        .collect())
}

/// Sends one change of the list of categories.
pub(crate) async fn send_category<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &CategoryWork,
) -> Result<CategorySent, ProviderError> {
    let colour = |colour: CategoryColour| {
        colour
            .number()
            .and_then(graph::CategoryColor::preset)
            .unwrap_or(graph::CategoryColor::NONE)
    };
    let id = |id: &ServerId| graph::CategoryId::from_stored(id.as_str()).ok_or_else(unusable);
    let answer = match &work.task {
        CategoryTask::ReadList => {
            return match categories(graph).await {
                Ok(list) => Ok(CategorySent::List(list, None)),
                Err(error) => category_trouble(error),
            };
        }
        CategoryTask::Create(to) => {
            match graph.create_category(work.name.as_str(), colour(*to)).await {
                Ok(made) => Ok(Some(made)),
                Err(error) => {
                    let refused = category_trouble(error)?;
                    // The mailbox may have one of that name already, from somewhere else.
                    if let CategorySent::Result(refused @ CategoryResult::Refused(..)) = refused {
                        let list = categories(graph).await?;
                        return Ok(CategorySent::List(list, Some(refused)));
                    }
                    return Ok(refused);
                }
            }
        }
        CategoryTask::Recolour(server_id, to) => graph
            .recolor_category(&id(server_id)?, colour(*to))
            .await
            .map(Some),
        CategoryTask::Delete(server_id) => {
            graph.delete_category(&id(server_id)?).await.map(|()| None)
        }
    };
    match answer {
        Ok(Some(made)) => Ok(CategorySent::Result(match category(&made) {
            Some(made) => CategoryResult::Now(made),
            None => CategoryResult::Failing,
        })),
        Ok(None) => Ok(CategorySent::Result(CategoryResult::Gone)),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Ok(CategorySent::Result(CategoryResult::Gone))
        }
        Err(error) => category_trouble(error),
    }
}

fn category_trouble(error: GraphError) -> Result<CategorySent, ProviderError> {
    Ok(CategorySent::Result(match verdict(error) {
        Verdict::Refused(FailureReason::FolderGone, details) => {
            CategoryResult::Refused(FailureReason::Refused, details)
        }
        Verdict::Refused(reason, details) => CategoryResult::Refused(reason, details),
        Verdict::Failing => CategoryResult::Failing,
        Verdict::Trouble(error) => return Err(error.into()),
    }))
}

/// Says where a sender's mail goes from now on, or reads where it goes now.
pub(crate) async fn send_sender<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &SenderWork,
) -> Result<SenderResult, ProviderError> {
    let answer = match (work.look_first, work.wanted) {
        (true, _) => rule_of(graph, work).await.map(|rule| {
            SenderResult::Had(rule.map(|rule| match rule.inference {
                graph::Inference::Other => Classification::Other,
                _ => Classification::Focused,
            }))
        }),
        (false, Some(to)) => {
            let sender = graph::Mailbox {
                name: work.sender.name.as_str().to_owned(),
                address: work.sender.address.as_str().to_owned(),
            };
            graph
                .set_sender_inference(&sender, inference(to))
                .await
                .map(|_| SenderResult::Done)
        }
        (false, None) => match rule_of(graph, work).await {
            Ok(Some(rule)) => graph
                .forget_sender_inference(&rule.id)
                .await
                .map(|()| SenderResult::Done),
            Ok(None) => Ok(SenderResult::Done),
            Err(error) => Err(error),
        },
    };
    match answer {
        Ok(result) => Ok(result),
        Err(error) => Ok(match verdict(error) {
            Verdict::Refused(FailureReason::FolderGone, details) => {
                SenderResult::Refused(FailureReason::Refused, details)
            }
            Verdict::Refused(reason, details) => SenderResult::Refused(reason, details),
            Verdict::Failing => SenderResult::Failing,
            Verdict::Trouble(error) => return Err(error.into()),
        }),
    }
}

async fn rule_of<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &SenderWork,
) -> Result<Option<graph::SenderInference>, GraphError> {
    let wanted = work.sender.address.key();
    Ok(graph
        .sender_inferences()
        .await?
        .into_iter()
        .find(|rule| address_key(&rule.sender.address) == wanted))
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
