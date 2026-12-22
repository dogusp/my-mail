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
//! - **Nothing is deleted for good on old knowledge.** The server is asked where the message is, and
//!   whether the folder is empty, right before. Graph has no request that checks and deletes in one.
//!
//! [`MessageAction`]s that follow a failed one on the same message come back as
//! [`ActionOutcome::Skipped`]. Here every action sets one thing the user asked for by itself, so a
//! skipped one is asked about and then sent without the one before it. That could not be said of a
//! copy followed by a delete, which is never sent from here.

use std::collections::{BTreeMap, HashMap};

use futures_util::{StreamExt as _, TryStreamExt as _};
use jiff::tz::TimeZone;
use my_mail_graph as graph;
use my_mail_graph::{
    AccessTokens, ActionOutcome, Destination, ErrorKind, GraphClient, GraphError, MessageAction,
};
use my_mail_model::{
    CategoryColour, CategoryName, Classification, FailureReason, FlagStatus, FolderRole,
    RemoteFolder, ServerId,
};
use my_mail_store::{
    Answer, CategoryResult, CategoryTask, CategoryWork, DeletionResult, DeletionWork, FolderResult,
    FolderTask, FolderWork, MessageWork, RemoteCategory, Send, SenderResult, SenderWork, Sent,
};

use crate::page::StepError;
use crate::{days, map};

/// How many messages are asked for at once.
const QUESTIONS_AT_ONCE: usize = 4;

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

fn verdict(error: GraphError) -> Verdict {
    match error.kind() {
        ErrorKind::SignInAgain
        | ErrorKind::Offline
        | ErrorKind::Throttled
        | ErrorKind::MailboxUnavailable
        | ErrorKind::OutcomeUnknown
        | ErrorKind::Cancelled => Verdict::Trouble(error),
        // One that says when to come back speaks for the whole mailbox.
        ErrorKind::ServiceUnavailable if error.retry_after().is_some() => Verdict::Trouble(error),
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

fn message_id(id: &ServerId) -> Result<graph::MessageId, StepError> {
    graph::MessageId::from_stored(id.as_str()).ok_or_else(unusable)
}

fn folder_id(id: &ServerId) -> Result<graph::FolderId, StepError> {
    graph::FolderId::from_stored(id.as_str()).ok_or_else(unusable)
}

/// Both types accept the same ids, so this does not happen; it is an error all the same.
fn unusable() -> StepError {
    GraphError::InvalidInput("the stored id cannot be one of the server's").into()
}

// ----- Messages -----

/// How the server has a message now; `None` when it fails to say.
pub(crate) async fn look<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &ServerId,
) -> Result<Option<Answer>, StepError> {
    let record = match graph.fetch_message(&message_id(id)?).await {
        Ok(Some(record)) => record,
        Ok(None) => return Ok(Some(Answer::Gone)),
        Err(error) => {
            return match StepError::of_item(error) {
                StepError::Item(_) => Ok(None),
                error => Err(error),
            };
        }
    };
    if !map::is_whole(&record) {
        return Ok(None);
    }
    let folder = record.folder_id.as_ref().and_then(map::folder_id);
    Ok(map::message(&record)
        .zip(folder)
        .map(|(message, folder)| Answer::There(Box::new(message), folder)))
}

/// Asks for several messages.
pub(crate) async fn ask<T: AccessTokens>(
    graph: &GraphClient<T>,
    ids: Vec<ServerId>,
) -> Result<Vec<(ServerId, Option<Answer>)>, StepError> {
    futures_util::stream::iter(ids)
        .map(|id| async move {
            let answer = look(graph, &id).await?;
            Ok((id, answer))
        })
        .buffered(QUESTIONS_AT_ONCE)
        .try_collect()
        .await
}

/// What sending changes of messages did.
#[derive(Debug, Default)]
pub(crate) struct MessagesSent {
    /// What became of each change.
    pub(crate) report: Vec<(MessageWork, Vec<Sent>)>,
    /// Messages that turned out to be gone.
    pub(crate) gone: Vec<ServerId>,
    /// A folder something was to be moved to is gone.
    pub(crate) folder_gone: bool,
    /// What ended it early.
    pub(crate) stopped: Option<StepError>,
}

/// The requests of one change: usually one.
fn actions(send: &Send, zone: &TimeZone) -> Result<Vec<MessageAction>, StepError> {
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
        Send::Categories(names) => vec![MessageAction::SetCategories(
            names.iter().map(|name| name.as_str().to_owned()).collect(),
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
) -> Result<MessagesSent, StepError> {
    let zone = TimeZone::system();
    let mut requests = Vec::new();
    // For each change, how many requests it takes.
    let mut counts: Vec<Vec<usize>> = Vec::with_capacity(work.len());
    for one in &work {
        let id = message_id(&one.server_id)?;
        let mut of_message = Vec::with_capacity(one.sends.len());
        for send in &one.sends {
            let actions = actions(send, &zone)?;
            of_message.push(actions.len());
            requests.extend(actions.into_iter().map(|action| (id.clone(), action)));
        }
        counts.push(of_message);
    }
    let report = graph.act(&requests).await;
    let mut outcomes = report.outcomes.into_iter();
    let mut sent = MessagesSent {
        stopped: report.stopped.map(StepError::Graph),
        ..MessagesSent::default()
    };
    for (one, counts) in work.into_iter().zip(counts) {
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

fn outcome_of(outcome: ActionOutcome, stopped: &mut Option<StepError>) -> Sent {
    match outcome {
        ActionOutcome::Done | ActionOutcome::Copied(_) => Sent::Done,
        ActionOutcome::Failed(error) => match verdict(error) {
            Verdict::Refused(reason, details) => Sent::Refused(reason, details),
            Verdict::Failing => Sent::Failing,
            Verdict::Trouble(error) => {
                stopped.get_or_insert(StepError::Graph(error));
                Sent::Unknown
            }
        },
        _ => Sent::Unknown,
    }
}

/// What deleting messages for good did.
#[derive(Debug, Default)]
pub(crate) struct Deleted {
    pub(crate) results: Vec<(ServerId, DeletionResult)>,
    pub(crate) stopped: Option<StepError>,
}

/// Deletes messages for good, those that are still where the user saw them.
pub(crate) async fn delete<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: Vec<DeletionWork>,
) -> Result<Deleted, StepError> {
    let mut done = Deleted::default();
    let folders: HashMap<ServerId, Vec<ServerId>> = work
        .into_iter()
        .map(|one| (one.server_id, one.folders))
        .collect();
    let answers = ask(graph, folders.keys().cloned().collect()).await?;
    let mut confirmed: BTreeMap<ServerId, Answer> = BTreeMap::new();
    for (id, answer) in answers {
        match answer {
            Some(Answer::Gone) => done.results.push((id, DeletionResult::Gone)),
            Some(there @ Answer::There(..)) => {
                let Answer::There(_, folder) = &there else {
                    continue;
                };
                if folders.get(&id).is_some_and(|may| may.contains(folder)) {
                    confirmed.insert(id, there);
                } else {
                    done.results
                        .push((id, DeletionResult::MovedElsewhere(there)));
                }
            }
            // The server fails to say where it is: not now.
            None => done.results.push((id, DeletionResult::Failing(None))),
        }
    }
    let requests = confirmed
        .keys()
        .map(|id| Ok((message_id(id)?, MessageAction::DeleteForever)))
        .collect::<Result<Vec<_>, StepError>>()?;
    let report = graph.act(&requests).await;
    done.stopped = report.stopped.map(StepError::Graph);
    for ((id, there), outcome) in confirmed.into_iter().zip(report.outcomes) {
        let result = match outcome_of(outcome, &mut done.stopped) {
            Sent::Done => DeletionResult::Gone,
            Sent::Refused(reason, details) => DeletionResult::Refused(reason, details, there),
            Sent::Failing => DeletionResult::Failing(Some(there)),
            // It stays in the queue, and is looked for before it is tried again.
            Sent::Unknown => continue,
        };
        done.results.push((id, result));
    }
    Ok(done)
}

// ----- Folders -----

/// What came of a folder's change.
#[derive(Debug)]
pub(crate) enum FolderSent {
    /// This is to be reported.
    Result(FolderResult),
    /// There is one of that name: the folder list says which.
    Taken(Option<String>),
}

/// Sends one change of a folder. `role` gives the role of a folder by its id.
pub(crate) async fn send_folder<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &FolderWork,
    role: impl Fn(&ServerId) -> FolderRole,
) -> Result<FolderSent, StepError> {
    let remote = |record: &graph::FolderRecord| -> Result<RemoteFolder, StepError> {
        let id = map::folder_id(&record.id).ok_or_else(unusable)?;
        map::folder(record, None, role(&id)).ok_or_else(unusable)
    };
    let answer = match &work.task {
        FolderTask::Create { parent, name } => {
            let parent = parent.as_ref().map(folder_id).transpose()?;
            match graph.create_folder(parent.as_ref(), name.as_str()).await {
                Err(GraphError::AlreadyExists(error)) => {
                    return Ok(FolderSent::Taken(Some(error.to_string())));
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
                    let to = Destination::Folder(folder_id(parent)?);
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
        FolderTask::DeleteForever { server_id } => {
            let id = folder_id(server_id)?;
            let there = match graph.fetch_folder(&id).await {
                Ok(there) => there,
                Err(error) => return folder_trouble(error),
            };
            let Some(there) = there else {
                return Ok(FolderSent::Result(FolderResult::Gone));
            };
            if there.total_count > 0 || there.child_folder_count > 0 {
                return Ok(FolderSent::Result(FolderResult::Refused(
                    FailureReason::NotEmpty,
                    None,
                )));
            }
            return match graph.delete_folder_forever(&id).await {
                Ok(()) => Ok(FolderSent::Result(FolderResult::Gone)),
                Err(error) => folder_trouble(error),
            };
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

/// How the server has a folder.
async fn now<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &graph::FolderId,
    remote: impl Fn(&graph::FolderRecord) -> Result<RemoteFolder, StepError>,
) -> Result<FolderSent, StepError> {
    match graph.fetch_folder(id).await {
        Ok(Some(record)) => Ok(FolderSent::Result(FolderResult::Now(remote(&record)?))),
        Ok(None) => Ok(FolderSent::Result(FolderResult::Gone)),
        Err(error) => folder_trouble(error),
    }
}

fn folder_trouble(error: GraphError) -> Result<FolderSent, StepError> {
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
) -> Result<Vec<RemoteCategory>, StepError> {
    Ok(graph
        .categories()
        .await?
        .iter()
        .filter_map(category)
        .collect())
}

/// What came of a change of the list.
#[derive(Debug)]
pub(crate) enum CategorySent {
    /// This is to be reported.
    Result(CategoryResult),
    /// The whole list is to be stored; `refused` is what to say if that does not settle it.
    List(Vec<RemoteCategory>, Option<CategoryResult>),
}

/// Sends one change of the list of categories.
pub(crate) async fn send_category<T: AccessTokens>(
    graph: &GraphClient<T>,
    work: &CategoryWork,
) -> Result<CategorySent, StepError> {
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
                Err(StepError::Graph(error)) => category_trouble(error),
                Err(error) => Err(error),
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

fn category_trouble(error: GraphError) -> Result<CategorySent, StepError> {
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
) -> Result<SenderResult, StepError> {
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
    let wanted = work.sender.address.as_str();
    Ok(graph
        .sender_inferences()
        .await?
        .into_iter()
        .find(|rule| rule.sender.address.eq_ignore_ascii_case(wanted)))
}
