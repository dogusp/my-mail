//! Saving mail as files (DESIGN §3.43): what the dialog and the rows of "Now and before" show, worked out from what the core says. Plain
//! Rust, tested without Qt. It is a part of [`FilesView`](super::import_view::FilesView), which shares the page with it.

use std::collections::HashMap;
use std::path::Path;

use my_mail_core::{
    AccountId, Chosen, Command, Day, ExportAs, ExportCommand, ExportDialog, ExportEvent, ExportId,
    ExportKind, ExportLoss, ExportLossRow, ExportReason, ExportRow, ExportShelfRow,
    ExportShelfTick, ExportState, ExportThingLossRow, ExportTrouble, ExportWhat, FileChoice,
    ImportKind, ImportTick, ParentWindow,
};

use super::import_text as words;
use super::import_view::{
    Button, Effect, Face as FilesFace, Note, Row, Standing, act, button, index, link, part,
    primary, server,
};
use super::mail_data::{MailData, SERVER};
use super::reading_text::{file_reason, size};
use super::reading_view::Notice;
use super::replies_view::End;
use super::saving_text as things;
use super::when::Calendar;

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for files.
const FIRST_REQUEST: u64 = 8 << 32;

/// "Save…" on the page, and "Save 9,874" in the dialog.
pub(crate) const SAVE: &str = "save";
/// "Choose…", beside the place.
const CHOOSE: &str = "choose";

/// The keys of the rows, next to the numbers of the imports.
const KEY: &str = "saved-";

const fn send(command: ExportCommand) -> Effect {
    Effect::Send(Command::Export(command))
}

/// The dialog, as QML draws it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Face {
    /// "what", "as"; empty while there is no dialog.
    pub(crate) step: &'static str,
    pub(crate) accounts: Vec<String>,
    pub(crate) account: i32,
    pub(crate) first_text: String,
    pub(crate) first_is_day: bool,
    pub(crate) last_text: String,
    pub(crate) last_is_day: bool,
    /// 0 for a file of each folder, 1 for one of each message, -1 when there is no mail to choose it for.
    pub(crate) kind: i32,
    pub(crate) place: String,
    pub(crate) message: String,
    pub(crate) notes: Vec<Note>,
    pub(crate) buttons: Vec<Button>,
}

/// What could not be saved in the export whose end is shown.
#[derive(Debug, Default)]
struct Losses {
    export: Option<ExportId>,
    rows: Vec<ExportLossRow>,
    is_all: bool,
    /// Those of calendars and contacts. They are shown below the last of the messages.
    things: Vec<ExportThingLossRow>,
    are_all_things: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SavingView {
    rows: Vec<ExportRow>,
    /// The calendars and contacts of the exports.
    shelves: Vec<ExportShelfRow>,
    dialog: Option<ExportDialog>,
    /// The calendars and contacts of the account in the dialog.
    ticks: Vec<ExportShelfTick>,
    losses: Losses,
    requests: u64,
    choosing: Option<u64>,
    /// What each export is of, as long as it is known: its account may go, and its calendars and contacts first.
    kinds: HashMap<ExportId, Vec<ImportKind>>,
    /// Accounts that went while something of them was saved, and what.
    gone: HashMap<AccountId, Vec<ImportKind>>,
}

/// The export a row's key names.
pub(crate) fn export_of(key: &str) -> Option<ExportId> {
    Some(ExportId::new(key.strip_prefix(KEY)?.parse().ok()?))
}

impl SavingView {
    pub(crate) const fn begin() -> Effect {
        send(ExportCommand::Query)
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: &ExportEvent, data: &MailData) -> Vec<Effect> {
        let error = |text: String| vec![Effect::Tell(Notice::error(text))];
        match event {
            ExportEvent::Dialog(dialog) => self.dialog_told(dialog.as_deref()),
            ExportEvent::Rows(rows) => self.rows_told(rows, data),
            ExportEvent::Shelves(ticks) => {
                self.ticks.clone_from(ticks);
                Vec::new()
            }
            ExportEvent::ShelfRows(shelves) => {
                self.shelves.clone_from(shelves);
                Vec::new()
            }
            ExportEvent::Quarter { export, quarter } => {
                let Some(row) = self.row(*export) else {
                    return Vec::new();
                };
                // The quarters are of the mail. With calendars or contacts to come, the end is told when it is there.
                let is_last = *quarter >= 4;
                if is_last && !self.shelves_of(*export).is_empty() {
                    return Vec::new();
                }
                vec![Effect::Announce(if is_last {
                    saved(row, data)
                } else {
                    format!("{}, {}%", going(row, data), u32::from(*quarter) * 25)
                })]
            }
            ExportEvent::Losses {
                export,
                after,
                rows,
                is_all,
            } => {
                let last = self.losses.rows.last().map_or(0, |row| row.id);
                if self.losses.export == Some(*export) && last == *after {
                    self.losses.rows.extend_from_slice(rows);
                    self.losses.is_all = *is_all;
                }
                Vec::new()
            }
            ExportEvent::ThingLosses {
                export,
                after,
                rows,
                is_all,
            } => {
                let last = self.losses.things.last().map_or(0, |row| row.id);
                if self.losses.export == Some(*export) && last == *after {
                    self.losses.things.extend_from_slice(rows);
                    self.losses.are_all_things = *is_all;
                }
                Vec::new()
            }
            ExportEvent::NotOpened { is_gone: true } => error("The folder is gone.".to_owned()),
            ExportEvent::NotOpened { is_gone: false } => {
                error("Couldn't open the folder.".to_owned())
            }
            ExportEvent::Failed(_) => error(
                "my-mail couldn't write to its data on this computer; the disk may be full."
                    .to_owned(),
            ),
            _ => Vec::new(),
        }
    }

    fn rows_told(&mut self, rows: &[ExportRow], data: &MailData) -> Vec<Effect> {
        let is_here = |account| rows.iter().any(|row| row.account == account);
        self.gone.retain(|account, _| !is_here(*account));
        for row in self.rows.iter().filter(|row| !is_over(row)) {
            if !is_here(row.account) {
                let kinds = self.kinds.get(&row.export).into_iter().flatten();
                self.gone.entry(row.account).or_default().extend(kinds);
            }
        }
        let ended = |row: &&ExportRow| {
            row.state == ExportState::Done
                && !self.shelves_of(row.export).is_empty()
                && self.row(row.export).is_some_and(|was| !is_over(was))
        };
        let ended = rows.iter().filter(ended);
        let effects = ended
            .map(|row| Effect::Announce(saved(row, data)))
            .collect();
        self.kinds = (rows.iter())
            .map(|row| {
                let shelves = self.shelves_of(row.export);
                (row.export, things::kinds_of(row, &shelves))
            })
            .collect();
        self.rows = rows.to_vec();
        effects
    }

    fn dialog_told(&mut self, dialog: Option<&ExportDialog>) -> Vec<Effect> {
        self.dialog = dialog.cloned();
        let Some(ExportDialog::Result(row)) = dialog else {
            self.losses = Losses::default();
            return Vec::new();
        };
        if self.losses.export == Some(row.export) {
            return Vec::new();
        }
        self.losses = Losses {
            export: Some(row.export),
            ..Losses::default()
        };
        let (export, after) = (row.export, 0);
        vec![
            send(ExportCommand::Losses { export, after }),
            send(ExportCommand::ThingLosses { export, after }),
        ]
    }

    /// The list is seen to its end: the next of it.
    pub(crate) fn more_losses(&self) -> Vec<Effect> {
        let Some(export) = self.losses.export else {
            return Vec::new();
        };
        let command = if !self.losses.is_all {
            let last = self.losses.rows.last();
            last.map(|last| ExportCommand::Losses {
                export,
                after: last.id,
            })
        } else if !self.losses.are_all_things {
            let last = self.losses.things.last();
            last.map(|last| ExportCommand::ThingLosses {
                export,
                after: last.id,
            })
        } else {
            None
        };
        command.map(send).into_iter().collect()
    }

    /// An answer of the file chooser; `None` when it isn't for this.
    pub(crate) fn chosen(&mut self, request: u64, chosen: &Chosen) -> Option<Vec<Effect>> {
        self.choosing.take_if(|own| *own == request)?;
        Some(match chosen {
            Chosen::Path(path) => vec![send(ExportCommand::Place(path.clone()))],
            Chosen::Files(paths) => {
                let first = paths.first().cloned();
                (first
                    .map(|path| send(ExportCommand::Place(path)))
                    .into_iter())
                .collect()
            }
            Chosen::Cancelled => Vec::new(),
            Chosen::Failed => vec![Effect::Tell(Notice::error(
                "Couldn't open the file chooser.".to_owned(),
            ))],
        })
    }

    // ----- What the user does -----

    /// A button of the page's box or of the dialog.
    pub(crate) fn act(&mut self, id: &str, window: ParentWindow) -> Vec<Effect> {
        let command = match (id, &self.dialog) {
            (SAVE, Some(ExportDialog::As(_))) => ExportCommand::Start,
            (SAVE, _) => ExportCommand::OpenAll,
            (act::CONTINUE, _) => ExportCommand::Continue,
            (act::BACK, _) => ExportCommand::Back,
            (act::CLOSE, Some(_)) => ExportCommand::Dismiss,
            (CHOOSE, Some(ExportDialog::As(step))) if !step.is_starting => {
                // One chooser at a time.
                if self.choosing.is_some() {
                    return Vec::new();
                }
                self.requests += 1;
                let request = FIRST_REQUEST + self.requests;
                self.choosing = Some(request);
                return vec![Effect::Send(Command::ChooseFile {
                    request,
                    choice: FileChoice::MailFolder,
                    window,
                })];
            }
            _ => return Vec::new(),
        };
        vec![send(command)]
    }

    /// A button of a row of "Now and before", or of its end in the dialog.
    pub(crate) fn act_on(&self, export: ExportId, id: &str, window: ParentWindow) -> Vec<Effect> {
        let Some(row) = self.row(export) else {
            return Vec::new();
        };
        vec![send(match id {
            act::PAUSE => ExportCommand::Pause(export),
            act::GO_ON => ExportCommand::GoOn(export),
            act::STOP => ExportCommand::Stop(export),
            act::SHOW => ExportCommand::ShowResult(export),
            act::OPEN_FOLDER => ExportCommand::OpenPlace { export, window },
            act::SIGN_IN => return vec![Effect::SignIn(row.account)],
            _ => return Vec::new(),
        })]
    }

    /// The check of a folder was pressed: all that is in it, or nothing when all of it was wanted. The first row is all of them. Below
    /// them are the calendars and contacts, each by itself.
    pub(crate) fn want(&self, row: usize) -> Vec<Effect> {
        let Some(ExportDialog::What(step)) = &self.dialog else {
            return Vec::new();
        };
        // Without folders there is no row for all of them either.
        let above = match step.folders.len() {
            0 => 0,
            folders => folders + 1,
        };
        let command = if let Some(row) = row.checked_sub(above) {
            self.ticks.get(row).map(|tick| match tick.calendar {
                Some(calendar) => ExportCommand::WantCalendar {
                    calendar,
                    is_wanted: !tick.is_wanted,
                },
                None => ExportCommand::WantContacts(!tick.is_wanted),
            })
        } else if let Some(row) = row.checked_sub(1) {
            step.folders.get(row).map(|folder| ExportCommand::Want {
                folder: folder.folder,
                is_wanted: folder.tick != ImportTick::On,
            })
        } else {
            Some(ExportCommand::WantAll(step.all != ImportTick::On))
        };
        command.map(send).into_iter().collect()
    }

    pub(crate) fn select_account(&self, index: usize) -> Vec<Effect> {
        let Some(ExportDialog::What(step)) = &self.dialog else {
            return Vec::new();
        };
        let account = step.accounts.get(index);
        (account
            .map(|account| send(ExportCommand::Account(*account)))
            .into_iter())
        .collect()
    }

    pub(crate) fn select_kind(&self, index: usize) -> Vec<Effect> {
        let kind = match (index, &self.dialog) {
            (0, Some(ExportDialog::As(_))) => ExportKind::Mbox,
            (1, Some(ExportDialog::As(_))) => ExportKind::Eml,
            _ => return Vec::new(),
        };
        vec![send(ExportCommand::Kind(kind))]
    }

    fn days(&self) -> Option<(Option<Day>, Option<Day>)> {
        match &self.dialog {
            Some(ExportDialog::What(step)) => Some((step.first, step.last)),
            _ => None,
        }
    }

    /// The day an end stands at, for its calendar.
    pub(crate) fn day(&self, end: End) -> Option<Day> {
        let (first, last) = self.days()?;
        match end {
            End::From => first,
            End::Until => last,
        }
    }

    /// A day was chosen for an end, or `None` for "The beginning" and "Today". The other one never stands on its wrong side.
    pub(crate) fn set_day(&self, end: End, day: Option<Day>) -> Vec<Effect> {
        let Some((first, last)) = self.days() else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        match end {
            End::From => {
                effects.push(send(ExportCommand::First(day)));
                if last.is_some_and(|last| day.is_some_and(|day| day > last)) {
                    effects.push(send(ExportCommand::Last(day)));
                }
            }
            End::Until => {
                effects.push(send(ExportCommand::Last(day)));
                if first.is_some_and(|first| day.is_some_and(|day| day < first)) {
                    effects.push(send(ExportCommand::First(day)));
                }
            }
        }
        effects
    }

    // ----- What others ask -----

    /// "Saving mail · 38%", while something is saved. One export runs at a time.
    pub(crate) fn status(&self) -> String {
        let mut rows = self.rows.iter();
        rows.find(|row| row.state == ExportState::Running)
            .map(|row| things::status(row, &self.shelves_of(row.export)))
            .unwrap_or_default()
    }

    /// What of this account is being saved, or was when the account went.
    pub(crate) fn unfinished(&self, account: AccountId) -> Vec<ImportKind> {
        let own = (self.rows.iter()).filter(|row| row.account == account && !is_over(row));
        let mut kinds: Vec<ImportKind> = own
            .flat_map(|row| things::kinds_of(row, &self.shelves_of(row.export)))
            .chain(self.gone.get(&account).into_iter().flatten().copied())
            .collect();
        // Several can wait, and each kind is named once, in the same order.
        kinds.sort_unstable_by_key(|kind| match kind {
            ImportKind::Mail => 0,
            ImportKind::Calendar => 1,
            ImportKind::Contacts => 2,
        });
        kinds.dedup();
        kinds
    }

    // ----- The page -----

    fn row(&self, export: ExportId) -> Option<&ExportRow> {
        self.rows.iter().find(|row| row.export == export)
    }

    /// The calendars and contacts of an export, in the order they are saved in.
    fn shelves_of(&self, export: ExportId) -> Vec<&ExportShelfRow> {
        (self.shelves.iter())
            .filter(|own| own.export == export)
            .collect()
    }

    /// The rows with when each ended, the newest first.
    pub(crate) fn page_rows<'a>(
        &'a self,
        data: &'a MailData,
        calendar: &'a Calendar,
    ) -> impl Iterator<Item = (Option<my_mail_core::Timestamp>, Row)> + 'a {
        (self.rows.iter()).map(move |row| (row.ended, self.page_row(row, data, calendar)))
    }

    fn page_row(&self, row: &ExportRow, data: &MailData, calendar: &Calendar) -> Row {
        let standing = self.standing(row, data, calendar);
        let is_over = is_over(row);
        Row {
            key: format!("{KEY}{}", row.export.raw()),
            text: if is_over {
                saved(row, data)
            } else {
                going(row, data)
            },
            note: standing.text,
            sign: standing.sign,
            progress: if is_over {
                -1.0
            } else {
                progress(row, &self.shelves_of(row.export))
            },
            buttons: standing.buttons,
            ..Row::default()
        }
    }

    fn standing(&self, row: &ExportRow, data: &MailData, calendar: &Calendar) -> Standing {
        let shelves = self.shelves_of(row.export);
        let count = things::so_far(row, &shelves);
        let stop = || link(act::STOP, "Stop here");
        let pause = || vec![button(act::PAUSE, "Pause")];
        let open = || link(act::OPEN_FOLDER, "Open the folder");
        match row.state {
            ExportState::Waiting => waiting(row, count, data, calendar),
            ExportState::New | ExportState::Queued => {
                let after = row.after.and_then(|after| self.row(after));
                let text = match after {
                    Some(after) => format!("Comes after {}", going(after, data)),
                    None if row.reason == Some(ExportReason::Offline) => {
                        "Waiting for a connection".to_owned()
                    }
                    None => count,
                };
                Standing::of("clock", text, vec![stop()])
            }
            ExportState::Running => {
                let left = row.left.map(|left| format!(" · {}", words::left(left)));
                let count = things::now(row, &shelves);
                let text = format!("{count}{}", left.unwrap_or_default());
                Standing::of("retry", text, pause())
            }
            ExportState::Paused => Standing::of(
                "clock",
                format!("Paused · {count}"),
                vec![button(act::GO_ON, "Go on"), stop()],
            ),
            ExportState::Stopped => {
                let mut buttons = Vec::new();
                if row.failed > 0 || things::is_any_lacking(&shelves) {
                    buttons.push(link(act::SHOW, "Show"));
                }
                if row.written > 0 || things::is_any_saved(&shelves) {
                    buttons.push(open());
                }
                Standing::of("info", format!("Stopped. {count}"), buttons)
            }
            ExportState::Done => {
                let day = (row.ended.map(|ended| calendar.since(ended))).unwrap_or_default();
                let text = format!("{day} · {}", things::written(row, &shelves));
                if row.failed > 0 || things::is_any_lacking(&shelves) {
                    Standing::of("warning", text, vec![link(act::SHOW, "Show")])
                } else {
                    Standing::of("check", text, vec![open()])
                }
            }
        }
    }

    // ----- The dialog -----

    /// The folders of the first step, below a row for all of them, and then the calendars and contacts.
    pub(crate) fn folder_rows(&self) -> Vec<Row> {
        let Some(ExportDialog::What(step)) = &self.dialog else {
            return Vec::new();
        };
        let shelves = self.ticks.iter().map(tick_row);
        if step.folders.is_empty() {
            return shelves.collect();
        }
        let row = |key: String, name: String, messages: u64, depth: usize, tick| Row {
            key,
            spoken: format!("{name}, {}", words::messages(messages)),
            text: name,
            note: words::number(messages),
            sign: words::sign(ImportKind::Mail),
            depth: i32::try_from(depth).unwrap_or(0),
            value: match tick {
                ImportTick::Off => 0,
                ImportTick::Part => 1,
                ImportTick::On => 2,
            },
            progress: -1.0,
            ..Row::default()
        };
        let all = step.folders.iter().map(|folder| folder.messages).sum();
        let folders = step.folders.iter().map(|folder| {
            let name = words::shown(folder.name.as_str());
            let key = folder.folder.raw().to_string();
            row(key, name, folder.messages, folder.depth + 1, folder.tick)
        });
        std::iter::once(row(
            "all".to_owned(),
            "All folders".to_owned(),
            all,
            0,
            step.all,
        ))
        .chain(folders)
        .chain(shelves)
        .collect()
    }

    pub(crate) fn face(&self, data: &MailData, calendar: &Calendar) -> Face {
        match &self.dialog {
            Some(ExportDialog::What(step)) => what_face(step, &self.ticks, data, calendar),
            Some(ExportDialog::As(step)) => as_face(step, &self.ticks),
            _ => Face {
                account: -1,
                ..Face::default()
            },
        }
    }

    /// The export whose end is shown.
    pub(crate) fn shown(&self) -> Option<ExportId> {
        match &self.dialog {
            Some(ExportDialog::Result(row)) => Some(row.export),
            _ => None,
        }
    }

    /// The end of an export, in the dialog that shows the one of an import.
    pub(crate) fn result_face(&self, data: &MailData, blank: FilesFace) -> Option<FilesFace> {
        let Some(ExportDialog::Result(row)) = &self.dialog else {
            return None;
        };
        let shelves = self.shelves_of(row.export);
        let mut buttons = Vec::new();
        if row.written > 0 || things::is_any_saved(&shelves) {
            buttons.push(primary(act::OPEN_FOLDER, "Open the folder"));
        }
        buttons.push(link(act::CLOSE, "Close"));
        Some(FilesFace {
            step: "result",
            title: saved(row, data),
            lines: things::lines(row, &shelves),
            buttons,
            ..blank
        })
    }

    /// What could not be saved: "Inbox · 3 March 2014 · Offer · the connection was too slow for it".
    pub(crate) fn loss_rows(&self, calendar: &Calendar) -> Vec<Row> {
        let row = |loss: &ExportLossRow| {
            let day = calendar.day_of(loss.date).map(|day| calendar.plain(day));
            let name = |name: &str| words::shown(name);
            let parts = [
                loss.folder.as_ref().map(|folder| name(folder.as_str())),
                day,
                loss.subject.as_deref().map(name),
                why(loss.why).map(ToOwned::to_owned),
            ];
            let parts: Vec<_> = (parts.into_iter().flatten())
                .filter(|part| !part.is_empty())
                .collect();
            loss_row(loss.id.to_string(), parts.join(" · "))
        };
        let mut rows: Vec<Row> = self.losses.rows.iter().map(row).collect();
        // Before the last message is there, they would move about under it.
        if self.losses.is_all {
            rows.extend(self.thing_rows());
        }
        rows
    }

    /// What the files of calendars and contacts lack, below the name of each.
    fn thing_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut groups = (self.losses.things)
            .chunk_by(|one, next| one.shelf == next.shelf)
            .peekable();
        while let Some(group) = groups.next() {
            let own = group.first().and_then(|first| {
                let mut shelves = self.shelves.iter();
                shelves
                    .find(|own| Some(own.export) == self.losses.export && own.shelf == first.shelf)
            });
            if let Some(own) = own {
                rows.push(Row {
                    heading: true,
                    ..loss_row(format!("of-{}", own.shelf), things::name_of(own))
                });
            }
            let named = group.iter();
            rows.extend(named.map(|own| loss_row(format!("thing-{}", own.id), things::loss(own))));
            // All of them are counted, and not all are named.
            let is_read = self.losses.are_all_things || groups.peek().is_some();
            let more = own.map_or(0, |own| own.losses.saturating_sub(group.len() as u64));
            if let Some(own) = own.filter(|_| is_read && more > 0) {
                rows.push(loss_row(
                    format!("more-{}", own.shelf),
                    things::more_missing(more),
                ));
            }
        }
        rows
    }
}

fn loss_row(key: String, text: String) -> Row {
    Row {
        key,
        text,
        progress: -1.0,
        ..Row::default()
    }
}

/// A calendar or the contacts, to be chosen.
fn tick_row(tick: &ExportShelfTick) -> Row {
    let name = things::name_of_tick(tick);
    let kind = things::kind_of_tick(tick);
    Row {
        key: tick
            .calendar
            .map_or_else(|| "contacts".to_owned(), |own| format!("calendar-{own}")),
        // Its sign says it to those who see it.
        spoken: if kind == ImportKind::Calendar && name != words::unnamed(kind) {
            format!("{name}, {}", words::unnamed(kind))
        } else {
            name.clone()
        },
        text: name,
        sign: words::sign(kind),
        value: if tick.is_wanted { 2 } else { 0 },
        progress: -1.0,
        ..Row::default()
    }
}

/// How far an export is. The messages take longest: the calendars and contacts have the bar only when there are none.
fn progress(row: &ExportRow, shelves: &[&ExportShelfRow]) -> f64 {
    if row.chosen > 0 {
        return part(row.written + row.failed, row.chosen);
    }
    if shelves.is_empty() {
        return -1.0;
    }
    let done = shelves.iter().filter(|own| !things::is_open(own)).count();
    part(done as u64, shelves.len() as u64)
}

/// Why a message isn't in the files. One whose reason nobody knows is still named, by folder, day and subject.
const fn why(loss: ExportLoss) -> Option<&'static str> {
    match loss {
        ExportLoss::Gone => Some("it isn't in the mailbox any more"),
        ExportLoss::TooSlow => Some("the connection was too slow for it"),
        ExportLoss::TooLarge => Some("too large to be saved"),
        ExportLoss::Refused => Some("the server didn't give it out"),
        _ => None,
    }
}

const fn is_over(row: &ExportRow) -> bool {
    matches!(row.state, ExportState::Done | ExportState::Stopped)
}

/// The last folder of a path, as it is called in a sentence.
fn last_name(path: &Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy());
    words::shown(&name.unwrap_or_else(|| path.to_string_lossy()))
}

/// "Personal to Documents": the folder the user chose, in which the export has one of its own.
fn going(row: &ExportRow, data: &MailData) -> String {
    let place = row.place.parent().unwrap_or(&row.place);
    format!("{} to {}", data.name(row.account), last_name(place))
}

fn saved(row: &ExportRow, data: &MailData) -> String {
    format!("{}, saved to a folder", data.name(row.account))
}

fn waiting(row: &ExportRow, so_far: String, data: &MailData, calendar: &Calendar) -> Standing {
    let go_on = || vec![button(act::GO_ON, "Go on"), link(act::STOP, "Stop here")];
    let pause = || vec![button(act::PAUSE, "Pause")];
    // The files stay as they are until the place can be written to again; it is looked at by itself.
    let place = |why: &str| Standing::of("warning", format!("{why} {so_far}"), go_on());
    match row.reason {
        Some(ExportReason::Offline) => {
            Standing::of("offline", "Waiting for a connection".to_owned(), pause())
        }
        Some(ExportReason::SignIn) => Standing::of(
            "person",
            "Waits until you sign in again".to_owned(),
            vec![button(act::SIGN_IN, "Sign in")],
        ),
        Some(ExportReason::Busy) => {
            let server = server(data, row.account);
            let goes_on = match row.until.map(|until| calendar.ahead(until)) {
                Some((day, time)) if day == "today" => format!(" · goes on at {time}"),
                Some((day, time)) => format!(" · goes on {day} at {time}"),
                None => String::new(),
            };
            Standing::of("clock", format!("{server} is busy{goes_on}"), pause())
        }
        Some(ExportReason::PlaceGone) => place("The folder is gone."),
        Some(ExportReason::PlaceFull) => place("The disk is full."),
        Some(ExportReason::PlaceClosed) => place("You may not write to that folder."),
        Some(ExportReason::Blocked) => place(&format!(
            "{} doesn't let my-mail in.",
            server(data, row.account)
        )),
        Some(ExportReason::Refusing) => place(&format!(
            "{} refuses one message after the other.",
            server(data, row.account)
        )),
        None => Standing::of("warning", so_far, go_on()),
    }
}

fn what_face(
    step: &ExportWhat,
    ticks: &[ExportShelfTick],
    data: &MailData,
    calendar: &Calendar,
) -> Face {
    let day = |day: Option<Day>, none: &str| {
        day.map_or_else(|| none.to_owned(), |day| calendar.plain(day))
    };
    let accounts = step.accounts.iter();
    let messages = step.sum.map_or(0, |sum| sum.messages);
    let wants_things = ticks.iter().any(|tick| tick.is_wanted);
    // Without a folder it doesn't matter what is in them.
    let is_without_mail = wants_things && step.all == ImportTick::Off;
    let mail = match step.sum {
        _ if is_without_mail => None,
        // What is there is not known before the list of it is complete.
        _ if step.is_incomplete => Some("Getting your mail…".to_owned()),
        Some(sum) if sum.messages > 0 => Some(format!(
            "About {}. Mail that isn't on this computer is fetched first.",
            size(sum.bytes)
        )),
        _ => None,
    };
    let has_days = step.first.is_some() || step.last.is_some();
    let lines: Vec<String> = (mail.into_iter())
        .chain((!ticks.is_empty()).then(|| things::FILES.to_owned()))
        .chain((has_days && wants_things).then(|| things::DAYS.to_owned()))
        .collect();
    let can_go_on = is_without_mail
        || !step.is_incomplete && step.sum.is_some() && (messages > 0 || wants_things);
    Face {
        step: "what",
        accounts: accounts.map(|id| data.name(*id).to_owned()).collect(),
        account: index(step.accounts.iter().position(|id| *id == step.account)),
        first_text: day(step.first, "The beginning"),
        first_is_day: step.first.is_some(),
        last_text: day(step.last, "Today"),
        last_is_day: step.last.is_some(),
        message: lines.join("\n"),
        notes: vec![Note {
            sign: "info",
            text: things::DRAFTS.to_owned(),
            ..Note::default()
        }],
        buttons: vec![
            Button {
                enabled: can_go_on,
                ..primary(act::CONTINUE, "Continue")
            },
            button(act::CLOSE, "Cancel"),
        ],
        ..Face::default()
    }
}

fn as_face(step: &ExportAs, ticks: &[ExportShelfTick]) -> Face {
    let has_mail = step.sum.messages > 0;
    // A number would be that of the messages alone.
    let save = if ticks.iter().any(|tick| tick.is_wanted) {
        "Save".to_owned()
    } else {
        format!("Save {}", words::number(step.sum.messages))
    };
    let trouble = match &step.trouble {
        Some(ExportTrouble::NoRoom { needed, free }) => Some(format!(
            "Not enough room: {} are needed in {}, {} are free.",
            size(*needed),
            step.place.as_deref().map(last_name).unwrap_or_default(),
            size(*free)
        )),
        Some(ExportTrouble::Place(problem)) => Some(file_reason(problem, SERVER)),
        // The field is empty, and "Choose…" beside it.
        Some(ExportTrouble::NoPlace) | None => None,
        Some(_) => Some(String::new()),
    };
    let note = match trouble {
        Some(text) => Note {
            sign: "error",
            text,
            act: Some((CHOOSE, "Choose another folder…")),
            ..Note::default()
        },
        None => Note {
            sign: "lock",
            text: things::readable(has_mail),
            ..Note::default()
        },
    };
    Face {
        step: "as",
        account: -1,
        kind: match step.kind {
            _ if !has_mail => -1,
            ExportKind::Mbox => 0,
            ExportKind::Eml => 1,
        },
        place: (step.place.as_deref())
            .map(my_mail_system::folders::spoken)
            .unwrap_or_default(),
        notes: vec![note],
        buttons: vec![
            Button {
                enabled: step.trouble.is_none() && !step.is_starting,
                ..primary(SAVE, &save)
            },
            Button {
                enabled: !step.is_starting,
                ..button(act::CLOSE, "Cancel")
            },
        ],
        ..Face::default()
    }
}

#[cfg(test)]
#[path = "saving_view_tests.rs"]
mod tests;
