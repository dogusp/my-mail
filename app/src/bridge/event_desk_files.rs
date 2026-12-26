//! The files in the forms of events (DESIGN §3.29): choosing and taking them out, and Send and Close that wait until they are attached, as in the
//! writing window (§3.2). The form can be written in meanwhile.

use my_mail_core::calendar::{FormAct, FormProblem, Keeping, Paths, ShownForm};
use my_mail_core::writing::FileProgress;
use my_mail_core::{Chosen, ParentWindow, SafeFileName};

use super::{Effect, EventDesk, FormId, Sheet};
use crate::bridge::event_files_view::{NO_CHOOSER, chosen_files, form_card, next_request};
use crate::bridge::event_form_text::Wrong;
use crate::bridge::reading_view::Notice;
use crate::bridge::writing_text::{Card, waits};

/// What a form does once its files are attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Leaving {
    Sent,
    Closed,
}

/// The files that are still being copied.
fn copying(shown: &ShownForm) -> Vec<SafeFileName> {
    let is_coming = |progress: &FileProgress| {
        matches!(
            progress,
            FileProgress::Waiting | FileProgress::Uploading { .. }
        )
    };
    let files = shown.files.iter().filter(|file| is_coming(&file.progress));
    files.map(|file| file.name.clone()).collect()
}

impl Sheet {
    pub(super) fn is_copying(&self) -> bool {
        let shown = self.shown.as_deref();
        shown.is_some_and(|shown| !copying(shown).is_empty())
    }

    /// What stands beside Discard: what it waits for, or where it is kept. While it leaves, this is also why nothing else can be done with it.
    pub(super) fn kept_text(&self, shown: &ShownForm) -> String {
        if self.is_moving {
            // The status bar says what is looked into, and the toast what came of it.
            return String::new();
        }
        if self.is_leaving() {
            let text = if shown.sends {
                "Sending…"
            } else {
                "Saving…"
            };
            return text.to_owned();
        }
        if let Some(leaving) = self.after_files {
            return waits(&copying(shown), leaving == Leaving::Sent).text;
        }
        let text = match shown.keeping {
            Keeping::Failed => "Couldn't save",
            Keeping::NotYet | Keeping::Kept(_) if shown.sends => {
                "Kept on this computer until you send it"
            }
            Keeping::NotYet | Keeping::Kept(_) => "",
        };
        text.to_owned()
    }

    /// The first file that is not there.
    fn missing(&self) -> Option<Card> {
        let files = self.shown.as_ref()?.files.iter();
        files
            .map(form_card)
            .find(|card| matches!(card.status, "failed" | "refused"))
    }
}

impl EventDesk {
    /// The files of a form, with their numbers; `None` for a form that is gone.
    pub(crate) fn files(&self, form: FormId) -> Option<Vec<(i64, Card)>> {
        let shown = self.sheets.get(&form)?.shown.as_ref()?;
        let files = shown.files.iter();
        Some(files.map(|file| (file.id, form_card(file))).collect())
    }

    /// Files are to be chosen, over this window.
    pub(crate) fn attach_files(&mut self, form: FormId, window: ParentWindow) {
        let is_open = self.sheets.get(&form).is_some_and(|sheet| {
            let shown = sheet.shown.as_ref();
            sheet.is_open() && shown.is_some_and(|shown| shown.offers.files)
        });
        if is_open {
            let request = next_request();
            self.choosing.insert(request, form);
            self.effects.push(Effect::Choose(request, window));
        }
    }

    /// What the user did in the file chooser; false when it was not asked for here.
    pub(super) fn files_chosen(&mut self, request: u64, chosen: &Chosen) -> bool {
        let Some(form) = self.choosing.remove(&request) else {
            return false;
        };
        if *chosen == Chosen::Failed {
            let notice = Notice::error(NO_CHOOSER.to_owned());
            self.effects.push(Effect::Tell(notice));
            return true;
        }
        let files = chosen_files(chosen);
        let Some(sheet) = self.sheets.get_mut(&form).filter(|_| !files.is_empty()) else {
            return true;
        };
        sheet.is_touched = true;
        self.act(form, FormAct::Attach(Paths(files)));
        true
    }

    fn file_at(&self, form: FormId, row: usize) -> Option<i64> {
        let sheet = self.sheets.get(&form).filter(|sheet| sheet.is_open())?;
        Some(sheet.shown.as_ref()?.files.get(row)?.id)
    }

    pub(crate) fn remove_file(&mut self, form: FormId, row: usize) {
        if let Some(file) = self.file_at(form, row) {
            if let Some(sheet) = self.sheets.get_mut(&form) {
                sheet.is_touched = true;
            }
            self.act(form, FormAct::Detach { file });
        }
    }

    pub(crate) fn try_file_again(&mut self, form: FormId, row: usize) {
        if let Some(file) = self.file_at(form, row) {
            self.act(form, FormAct::TryFileAgain { file });
        }
    }

    /// It is sent or closed as soon as its files are attached.
    pub(super) fn waits(&mut self, form: FormId, leaving: Leaving) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        sheet.after_files = Some(leaving);
        let Some(shown) = &sheet.shown else {
            return;
        };
        let words = sheet.kept_text(shown);
        self.effects.push(Effect::Announce(form, words));
        // The last one can have been attached since the core said that one is missing.
        self.goes_on(form);
    }

    /// What a form waited with goes on once nothing is being copied any more. A file that can't be attached stops the sending at once.
    pub(super) fn goes_on(&mut self, form: FormId) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        let (Some(leaving), Some(shown)) = (sheet.after_files, &sheet.shown) else {
            return;
        };
        let sends = leaving == Leaving::Sent;
        let is_stopped = sends && shown.problems.contains(&FormProblem::File);
        if is_stopped || copying(shown).is_empty() {
            sheet.after_files = None;
            self.effects.push(Effect::GoOn(form, sends));
        }
    }

    /// What has to be put right gets the keyboard, and is said.
    pub(super) fn point_at(&mut self, form: FormId, wrong: &Wrong) {
        let missing = self.sheets.get(&form).and_then(Sheet::missing);
        let words = match missing.filter(|_| wrong.field == "files") {
            Some(card) => format!("{}: {}", card.name, card.note),
            None => wrong.text.to_owned(),
        };
        self.effects.push(Effect::Problem(form));
        self.effects.push(Effect::Announce(form, words));
    }
}

#[cfg(test)]
#[path = "event_desk_files_tests.rs"]
mod tests;
