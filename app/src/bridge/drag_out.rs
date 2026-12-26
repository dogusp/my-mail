//! Messages dragged out of my-mail (DESIGN §3.43): from the moment they are dragged their files are fetched, and only when all of them are
//! there can another program be given them, so nobody gets a part without being told. Until then the drag stays inside the window.

use std::path::PathBuf;

use my_mail_core::{
    ActionCommand, ActionEvent, Command, Event, FileProblem, MOST_DRAGGED, MailCommand, MailEvent,
    ReadingCommand, ReadingEvent, Selection,
};
use url::Url;

use super::reading_text::file_reason;
use super::reading_view::Notice;

/// How a drag ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Went {
    /// Another program took the files.
    Out,
    /// They were let go outside of the window, and nobody had the files.
    Nowhere,
    /// In the window, or given up.
    Back,
}

#[derive(Debug, Default)]
enum Step {
    #[default]
    None,
    TooMany,
    /// One of them is only on this computer, or they are not there any more.
    Refused,
    /// The core is asked which messages they are.
    Naming,
    Fetching,
    There(Vec<String>),
    Failed(FileProblem),
}

/// The messages that are dragged.
#[derive(Debug, Default)]
pub(crate) struct DragOut {
    request: u64,
    step: Step,
}

impl DragOut {
    /// `count` messages are dragged.
    pub(crate) fn begin(&mut self, selection: Option<Selection>, count: u32) -> Option<Command> {
        self.step = Step::None;
        let selection = selection.filter(|_| count > 0)?;
        if usize::try_from(count).is_ok_and(|count| count > MOST_DRAGGED) {
            self.step = Step::TooMany;
            return None;
        }
        self.request += 1;
        self.step = Step::Naming;
        Some(Command::Mail(MailCommand::Do(
            ActionCommand::NameMessages {
                request: self.request,
                selection,
            },
        )))
    }

    pub(crate) fn apply(&mut self, event: &Event) -> Option<Command> {
        match event {
            Event::Mail(MailEvent::Did(ActionEvent::MessagesNamed { request, messages }))
                if *request == self.request && matches!(self.step, Step::Naming) =>
            {
                if messages.is_empty() {
                    self.step = Step::Refused;
                    return None;
                }
                self.step = Step::Fetching;
                Some(Command::Reading(ReadingCommand::DragOut {
                    request: self.request,
                    messages: messages.clone(),
                }))
            }
            Event::Reading(ReadingEvent::DragOut { request, result })
                if *request == self.request && matches!(self.step, Step::Fetching) =>
            {
                self.step = match result {
                    Ok(files) => urls(files).map_or(Step::None, Step::There),
                    Err(problem) => Step::Failed(problem.clone()),
                };
                None
            }
            _ => None,
        }
    }

    /// The addresses of the files, once all of them are there.
    pub(crate) fn urls(&self) -> &[String] {
        match &self.step {
            Step::There(urls) => urls,
            _ => &[],
        }
    }

    /// The messages were let go. What went wrong is said only when they were to go somewhere else.
    /// `whose` is as in [`file_reason`].
    pub(crate) fn end(&mut self, went: Went, whose: &str) -> (Option<Command>, Option<Notice>) {
        let step = std::mem::take(&mut self.step);
        let notice = if went == Went::Nowhere {
            said(&step, whose).map(Notice::error)
        } else {
            None
        };
        let asked = matches!(step, Step::Fetching | Step::There(_));
        let command = asked.then_some(Command::Reading(ReadingCommand::EndDragOut {
            taken: went == Went::Out,
        }));
        (command, notice)
    }
}

/// Why nothing went out.
fn said(step: &Step, whose: &str) -> Option<String> {
    Some(match step {
        Step::None | Step::There(_) => return None,
        Step::TooMany => "Up to 100 messages can be dragged out at once. “Save…” in Settings saves more.".to_owned(),
        Step::Refused => "These messages can't be saved as files.".to_owned(),
        Step::Naming | Step::Fetching => {
            "Nothing was saved: the files weren't ready yet. Hold them outside the window a little longer.".to_owned()
        }
        Step::Failed(problem) => format!("Couldn't save the message. {}", file_reason(problem, whose)),
    })
}

/// `None` when one of them has no address, which no path of ours is without.
fn urls(files: &[PathBuf]) -> Option<Vec<String>> {
    let url = |file: &PathBuf| Url::from_file_path(file).ok().map(String::from);
    files.iter().map(url).collect()
}

#[cfg(test)]
mod tests {
    use my_mail_core::{MessageId, Problem, ProblemReason};

    use super::*;

    fn chosen() -> Option<Selection> {
        Some(Selection::Messages(vec![MessageId::from_raw(7)?]))
    }

    fn named(request: u64, messages: Vec<MessageId>) -> Event {
        Event::Mail(MailEvent::Did(ActionEvent::MessagesNamed {
            request,
            messages,
        }))
    }

    fn fetched(request: u64, result: Result<Vec<PathBuf>, FileProblem>) -> Event {
        Event::Reading(ReadingEvent::DragOut { request, result })
    }

    fn over(taken: bool) -> Command {
        Command::Reading(ReadingCommand::EndDragOut { taken })
    }

    /// A drag whose files are being fetched.
    fn fetching() -> DragOut {
        let mut drag = DragOut::default();
        assert!(drag.begin(chosen(), 1).is_some());
        let messages: Vec<_> = MessageId::from_raw(7).into_iter().collect();
        assert_eq!(
            drag.apply(&named(1, messages.clone())),
            Some(Command::Reading(ReadingCommand::DragOut {
                request: 1,
                messages,
            }))
        );
        drag
    }

    #[test]
    fn the_files_go_out_when_all_are_there() {
        let mut drag = fetching();
        assert_eq!(drag.urls(), [""; 0]);
        let folder = std::env::temp_dir();
        let files = vec![folder.join("Mara – 50 %.eml"), folder.join("b.eml")];
        assert_eq!(drag.apply(&fetched(9, Ok(files.clone()))), None);
        assert!(drag.urls().is_empty(), "of another drag");
        drag.apply(&fetched(1, Ok(files.clone())));
        let paths: Vec<_> = drag
            .urls()
            .iter()
            .map(|url| Url::parse(url).unwrap())
            .collect();
        let paths: Vec<_> = paths
            .iter()
            .map(|url| url.to_file_path().unwrap())
            .collect();
        assert_eq!(paths, files);
        assert!(drag.urls()[0].is_ascii(), "as an address is written");
        assert_eq!(drag.end(Went::Out, "Google"), (Some(over(true)), None));
        assert_eq!(drag.urls(), [""; 0]);
        assert_eq!(drag.end(Went::Back, "Google"), (None, None));
    }

    #[test]
    fn let_go_too_early_nothing_is_kept() {
        let (command, notice) = fetching().end(Went::Nowhere, "Google");
        assert_eq!(command, Some(over(false)));
        assert!(notice.unwrap().text.starts_with("Nothing was saved: "));
        assert_eq!(
            fetching().end(Went::Back, "Google"),
            (Some(over(false)), None)
        );
        let mut drag = DragOut::default();
        drag.begin(chosen(), 1);
        assert_eq!(drag.end(Went::Back, "Google"), (None, None));
        let late = named(1, MessageId::from_raw(7).into_iter().collect());
        assert_eq!(drag.apply(&late), None);
    }

    #[test]
    fn what_cannot_go_out_is_not_fetched() {
        let mut drag = DragOut::default();
        assert_eq!(drag.begin(None, 1), None);
        assert_eq!(drag.begin(chosen(), 0), None);
        assert_eq!(drag.begin(chosen(), 101), None);
        let (command, notice) = drag.end(Went::Nowhere, "Google");
        assert_eq!(command, None);
        assert!(notice.unwrap().text.starts_with("Up to 100 messages"));
        assert!(drag.begin(chosen(), 100).is_some());
        assert_eq!(drag.apply(&named(1, Vec::new())), None);
        let (command, notice) = drag.end(Went::Nowhere, "Google");
        assert_eq!(command, None);
        assert_eq!(
            notice.unwrap().text,
            "These messages can't be saved as files."
        );
    }

    #[test]
    fn a_failure_is_said_when_they_were_to_go_out() {
        let problem = Problem {
            reason: ProblemReason::NoAnswer,
            details: String::new(),
        };
        for (went, said) in [(Went::Nowhere, true), (Went::Back, false)] {
            let mut drag = fetching();
            drag.apply(&fetched(1, Err(FileProblem::Fetch(problem.clone()))));
            assert_eq!(drag.urls(), [""; 0]);
            let (command, notice) = drag.end(went, "Google");
            assert_eq!(command, None, "the core has nothing left");
            assert_eq!(notice.is_some(), said);
            assert!(
                notice.is_none_or(|notice| notice.text
                    == "Couldn't save the message. Google didn't answer as expected. Trying again usually helps.")
            );
        }
    }
}
