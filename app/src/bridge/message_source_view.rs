//! A message as it is on the wire: its source in a window, and saved as a file (DESIGN §3.12). Plain
//! Rust, tested without Qt.

use std::collections::HashMap;

use my_mail_core::{
    Chosen, Command, Event, FileChoice, MessageId, ParentWindow, ReadingCommand, ReadingEvent,
    SafeFileName,
};

use super::reading_text::{file_reason, reason};
use super::reading_view::Notice;

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for
/// files.
const FIRST_REQUEST: u64 = 3 << 32;

/// What is asked of the application.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
}

/// The object's properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    /// "loading", "shown", "failed", or nothing while no source is open.
    pub(crate) state: &'static str,
    pub(crate) text: String,
    pub(crate) note: &'static str,
    pub(crate) problem: String,
}

#[derive(Debug, Default)]
pub(crate) struct SourceView {
    open: Option<MessageId>,
    /// The request whose answer is waited for.
    asked: u64,
    face: Face,
    requests: u64,
    choosing: HashMap<u64, MessageId>,
}

impl SourceView {
    pub(crate) fn face(&self) -> &Face {
        &self.face
    }

    /// Shows the source of `message`.
    pub(crate) fn open(&mut self, message: MessageId) -> Effect {
        self.open = Some(message);
        self.requests += 1;
        self.asked = self.requests;
        self.face = Face {
            state: "loading",
            ..Face::default()
        };
        Effect::Send(Command::Reading(ReadingCommand::QuerySource {
            request: self.asked,
            message,
        }))
    }

    pub(crate) fn try_again(&mut self) -> Option<Effect> {
        let message = self.open.filter(|_| self.face.state == "failed")?;
        Some(self.open(message))
    }

    /// The window is closed: the text is not kept.
    pub(crate) fn close(&mut self) -> Option<Effect> {
        self.open.take()?;
        self.face = Face::default();
        Some(Effect::Send(Command::Reading(ReadingCommand::CloseSource)))
    }

    /// Asks where `message` goes, first proposed under its subject. One chooser at a time.
    pub(crate) fn save(
        &mut self,
        message: MessageId,
        subject: &str,
        window: ParentWindow,
    ) -> Option<Effect> {
        if !self.choosing.is_empty() {
            return None;
        }
        let subject = subject.trim();
        let title = if subject.is_empty() {
            "Message"
        } else {
            subject
        };
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing.insert(request, message);
        Some(Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::SaveAs(SafeFileName::with_extension(title, "eml")),
            window,
        }))
    }

    /// `whose` is the server the message is at, as in [`reason`].
    pub(crate) fn apply(&mut self, event: &Event, whose: &str) -> Option<Effect> {
        match event {
            Event::FileChosen { request, chosen } => {
                let message = self.choosing.remove(request)?;
                match chosen {
                    Chosen::Path(to) => Some(Effect::Send(Command::Reading(
                        ReadingCommand::SaveMessage {
                            message,
                            to: to.clone(),
                        },
                    ))),
                    Chosen::Cancelled | Chosen::Files(_) => None,
                    Chosen::Failed => Some(Effect::Tell(Notice::error(
                        "Couldn't open the file chooser. Nothing was saved.".to_owned(),
                    ))),
                }
            }
            Event::Reading(ReadingEvent::MessageSaved { result, .. }) => {
                Some(Effect::Tell(match result {
                    Ok(_) => Notice {
                        text: "The message is saved.".to_owned(),
                        offer: None,
                        error: false,
                        undoable: false,
                    },
                    Err(problem) => Notice::error(format!(
                        "Couldn't save the message. {}",
                        file_reason(problem, whose)
                    )),
                }))
            }
            Event::Reading(ReadingEvent::Source { request, result })
                if *request == self.asked && self.face.state == "loading" =>
            {
                self.face = match result {
                    Ok(source) => Face {
                        state: "shown",
                        text: source.text.clone(),
                        note: if source.whole {
                            ""
                        } else {
                            "This is the beginning of a long message. “Save as file…” has all of it."
                        },
                        problem: String::new(),
                    },
                    Err(problem) => Face {
                        state: "failed",
                        problem: reason(problem.reason, whose),
                        ..Face::default()
                    },
                };
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use my_mail_core::{FileProblem, MessageSource, Problem, ProblemReason};

    use super::*;

    fn message(id: i64) -> MessageId {
        MessageId::from_raw(id).unwrap()
    }

    fn source(request: u64, whole: bool) -> Event {
        Event::Reading(ReadingEvent::Source {
            request,
            result: Ok(MessageSource {
                text: "Subject: Plans".to_owned(),
                whole,
            }),
        })
    }

    fn problem(reason: ProblemReason) -> Problem {
        Problem {
            reason,
            details: String::new(),
        }
    }

    fn asked(effect: Option<Effect>) -> u64 {
        match effect {
            Some(Effect::Send(Command::Reading(ReadingCommand::QuerySource {
                request, ..
            }))) => request,
            other => panic!("{other:?}"),
        }
    }

    fn chooser(effect: Option<Effect>) -> (u64, String) {
        match effect {
            Some(Effect::Send(Command::ChooseFile {
                request,
                choice: FileChoice::SaveAs(name),
                ..
            })) => (request, name.as_str().to_owned()),
            other => panic!("{other:?}"),
        }
    }

    fn said(effect: Option<Effect>) -> (String, bool) {
        match effect {
            Some(Effect::Tell(notice)) => (notice.text, notice.error),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_source_is_shown_and_not_kept() {
        let mut view = SourceView::default();
        assert_eq!(view.close(), None);
        let first = asked(Some(view.open(message(1))));
        assert_eq!(view.face().state, "loading");
        let second = asked(Some(view.open(message(2))));
        assert_eq!(view.apply(&source(first, true), "Google"), None);
        assert_eq!(view.face().state, "loading", "that was the one before");
        // Saving meanwhile does not disturb it.
        assert!(
            view.save(message(2), "Plans", ParentWindow::none())
                .is_some()
        );
        view.apply(&source(second, true), "Google");
        assert_eq!(view.face().state, "shown");
        assert_eq!(
            (view.face().text.as_str(), view.face().note),
            ("Subject: Plans", "")
        );
        assert!(matches!(
            view.close(),
            Some(Effect::Send(Command::Reading(ReadingCommand::CloseSource)))
        ));
        assert_eq!(*view.face(), Face::default());
        view.apply(&source(second, true), "Google");
        assert_eq!(*view.face(), Face::default(), "it is closed");
    }

    #[test]
    fn a_long_source_says_so_and_a_failed_one_is_tried_again() {
        let mut view = SourceView::default();
        let request = asked(Some(view.open(message(1))));
        assert_eq!(view.try_again(), None);
        view.apply(
            &Event::Reading(ReadingEvent::Source {
                request,
                result: Err(problem(ProblemReason::Offline)),
            }),
            "Google",
        );
        assert_eq!(view.face().state, "failed");
        assert!(view.face().problem.starts_with("You're offline."));
        let request = asked(view.try_again());
        view.apply(
            &Event::Reading(ReadingEvent::Source {
                request,
                result: Err(problem(ProblemReason::Busy)),
            }),
            "mail.example.org",
        );
        assert_eq!(
            view.face().problem,
            "mail.example.org is slow to answer. Try again in a moment."
        );
        let request = asked(view.try_again());
        assert_eq!(
            (view.face().state, view.face().problem.as_str()),
            ("loading", "")
        );
        view.apply(&source(request, false), "Google");
        assert!(view.face().note.contains("Save as file…"));
    }

    #[test]
    fn a_message_is_saved_under_its_subject() {
        let mut view = SourceView::default();
        let save = |view: &mut SourceView, subject: &str| {
            view.save(message(1), subject, ParentWindow::none())
        };
        let (request, name) = chooser(save(&mut view, "../Plans"));
        assert!(name.ends_with("Plans.eml") && !name.contains('/'), "{name}");
        assert_eq!(save(&mut view, "Plans"), None, "one chooser at a time");
        let chosen = |request, chosen| Event::FileChosen { request, chosen };
        let to = PathBuf::from("/home/alex/Plans.eml");
        // An answer that is somebody else's.
        assert_eq!(
            view.apply(&chosen(1, Chosen::Path(to.clone())), "Google"),
            None
        );
        assert_eq!(
            view.apply(&chosen(request, Chosen::Path(to.clone())), "Google"),
            Some(Effect::Send(Command::Reading(
                ReadingCommand::SaveMessage {
                    message: message(1),
                    to: to.clone(),
                }
            )))
        );
        let (request, name) = chooser(save(&mut view, "  "));
        assert_eq!(name, "Message.eml");
        assert_eq!(
            view.apply(&chosen(request, Chosen::Cancelled), "Google"),
            None
        );
        let (request, _) = chooser(save(&mut view, "Plans"));
        assert!(said(view.apply(&chosen(request, Chosen::Failed), "Google")).1);
        let mut told = |result| {
            said(view.apply(
                &Event::Reading(ReadingEvent::MessageSaved {
                    message: message(1),
                    result,
                }),
                "Google",
            ))
        };
        assert_eq!(told(Ok(to)), ("The message is saved.".to_owned(), false));
        let full = "Couldn't save the message. The disk is full.".to_owned();
        assert_eq!(told(Err(FileProblem::DiskFull)), (full, true));
        let silent = FileProblem::Fetch(problem(ProblemReason::NoAnswer));
        let (text, _) = told(Err(silent));
        assert_eq!(
            text,
            "Couldn't save the message. Google didn't answer as expected. Trying again usually helps."
        );
    }
}
