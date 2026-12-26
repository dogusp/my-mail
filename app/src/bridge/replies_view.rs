//! Settings → Automatic replies (DESIGN §3.22): the page of one account, with its form. Plain Rust, tested
//! without Qt. The core keeps what is changed, sends it and says what is true; the form here is that of the
//! core with what was changed since.

use my_mail_core::{
    AccountId, Command, Day, Event, LocalMinute, Outside, ParentWindow, RepliesCommand,
    RepliesEvent, RepliesForm, RepliesMode, RepliesOn, RepliesPage, RepliesState, Zone, times,
};

use super::mail_data::MailData;
use super::part_missing;
use super::reading_view::{Notice, Offer};
use super::replies_text as words;
use super::values::Switches;
use super::when::Calendar;

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) account_titles: Vec<String>,
    pub(crate) accounts_on: Switches,
    pub(crate) account: i32,
    pub(crate) state: &'static str,
    pub(crate) page_title: String,
    pub(crate) page_note: String,
    pub(crate) page_action: &'static str,
    pub(crate) notice: String,
    pub(crate) notice_kind: &'static str,
    pub(crate) notice_action: &'static str,
    pub(crate) mode: i32,
    pub(crate) mode_note: &'static str,
    pub(crate) from_day: String,
    pub(crate) from_time: String,
    pub(crate) until_day: String,
    pub(crate) until_time: String,
    pub(crate) date_problem: &'static str,
    pub(crate) zone_text: String,
    pub(crate) text_names: Vec<&'static str>,
    pub(crate) text: i32,
    pub(crate) audience: i32,
    pub(crate) unheard_text: &'static str,
    /// Whom Google narrows them to; empty for nobody.
    pub(crate) narrowed_text: &'static str,
    pub(crate) can_copy_other: bool,
    /// What stands above the text when a part of it is missing.
    pub(crate) text_missing: &'static str,
    pub(crate) save_text: &'static str,
    pub(crate) can_save: bool,
    pub(crate) can_discard: bool,
    pub(crate) saving: bool,
    pub(crate) foot_text: String,
    pub(crate) foot_kind: &'static str,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// The editor loads the text anew.
    ContentReplaced,
    /// The dates are wrong: the focus goes to them.
    DatesRefused,
    Announce(String),
    Tell(Notice),
}

/// One end of the time between two dates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum End {
    #[default]
    From,
    Until,
}

impl End {
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "from" => Some(Self::From),
            "until" => Some(Self::Until),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // each is asked on its own
pub(crate) struct RepliesView {
    mail: MailData,
    on: Vec<AccountId>,
    /// How many pages show it: a new one opens before the one it replaces has gone.
    seen: u32,
    account: Option<AccountId>,
    page: Option<RepliesPage>,
    /// The core's form with what was changed here.
    form: Option<RepliesForm>,
    /// The form that was shown before a page without one: what was typed last still belongs to it.
    hidden: Option<RepliesForm>,
    /// "Discard" waits for the core's form.
    discarded: bool,
    /// The text for everyone else is edited.
    everyone_else: bool,
    /// "Save" waits for its answer.
    asked: bool,
    /// They are being turned off; what the form said before.
    turning_off: Option<RepliesMode>,
    /// Of what was pasted into the text only the words came, as long as it is on the page.
    pasted_in_part: bool,
}

const MODES: [RepliesMode; 3] = [RepliesMode::Off, RepliesMode::On, RepliesMode::Between];
const AUDIENCES: [Outside; 3] = [Outside::Anyone, Outside::Contacts, Outside::Nobody];

fn index<T: PartialEq>(all: &[T], value: &T) -> i32 {
    let at = all.iter().position(|one| one == value);
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(0)
}

fn at<T: Copy>(all: &[T], index: i32) -> Option<T> {
    all.get(usize::try_from(index).ok()?).copied()
}

fn send(command: RepliesCommand) -> Effect {
    Effect::Send(Command::Replies(command))
}

impl RepliesView {
    // ----- What the core says -----

    /// Takes in `event`; `None` when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) -> Option<Vec<Effect>> {
        match event {
            Event::Accounts(_) => {
                self.mail.apply(event);
                Some(self.follow_accounts())
            }
            Event::Replies(RepliesEvent::On(on)) => {
                self.on = on.iter().map(|one| one.account).collect();
                Some(Vec::new())
            }
            Event::Replies(RepliesEvent::Page(page)) if self.account == Some(page.account) => {
                Some(self.told(page, calendar))
            }
            Event::Replies(RepliesEvent::TurnedOff { account })
                if self.account == Some(*account) =>
            {
                self.turning_off = None;
                Some(Vec::new())
            }
            Event::Replies(RepliesEvent::TurnOffFailed { account, .. })
                if self.account == Some(*account) =>
            {
                // They are still on, and so says the form. The toast tells why.
                let before = self.turning_off.take()?;
                Some(self.edit(|form| form.mode = before))
            }
            Event::Replies(RepliesEvent::LinkFailed { url }) => Some(vec![Effect::Tell(Notice {
                text: "Couldn't open your browser.".to_owned(),
                offer: Some(("Copy the link", Offer::Copy(url.clone()))),
                error: true,
                undoable: false,
            })]),
            _ => None,
        }
    }

    /// The account of the page may have left.
    fn follow_accounts(&mut self) -> Vec<Effect> {
        let here = |id| self.mail.account(id).is_some();
        if self.account.is_some_and(here) {
            return Vec::new();
        }
        self.forget();
        self.account = self.mail.accounts().first().map(|account| account.id);
        self.ask()
    }

    fn forget(&mut self) {
        self.page = None;
        self.form = None;
        self.hidden = None;
        self.discarded = false;
        self.everyone_else = false;
        self.asked = false;
        self.turning_off = None;
        self.pasted_in_part = false;
    }

    /// Has the core read the page, when it is seen.
    fn ask(&self) -> Vec<Effect> {
        let account = self.account.filter(|_| self.seen > 0);
        let open = account.map(|account| send(RepliesCommand::Open { account }));
        open.into_iter().collect()
    }

    /// Whether a part of a text is missing: of the one for everyone else, or of the other.
    fn is_missing(&self, everyone_else: bool) -> bool {
        let page = self.page.as_ref();
        page.is_some_and(|page| page.missing[usize::from(everyone_else)])
    }

    /// Tells the core that the page says that a part of its text is missing.
    fn missing_shown(&self) -> Option<Effect> {
        let account = self.account?;
        let is_shown = self.form.is_some() && self.is_missing(self.everyone_else);
        is_shown.then(|| {
            send(RepliesCommand::MissingShown {
                account,
                everyone_else: self.everyone_else,
            })
        })
    }

    /// Of what was pasted into the text only the words came.
    pub(crate) fn pasted_in_part(&mut self) -> Vec<Effect> {
        self.pasted_in_part = true;
        Vec::new()
    }

    fn told(&mut self, page: &RepliesPage, calendar: &Calendar) -> Vec<Effect> {
        let before = self.page.replace(page.clone());
        let mut effects = Vec::new();
        match &page.form {
            None => self.hidden = self.form.take().or(self.hidden.take()),
            // What was changed here is on its way to the core, or has come back.
            Some(_)
                if self.form.is_some()
                    && before.as_ref().map(|page| page.revision) == Some(page.revision) => {}
            Some(form) => {
                let text = |form: &RepliesForm| self.text_of(form).to_owned();
                let shown = self.form.as_ref().or(self.hidden.as_ref()).map(text);
                self.form = Some(form.clone());
                self.hidden = None;
                if page.one_text {
                    self.everyone_else = false;
                }
                // Another audience or time is no reason to load the text again: the caret would be lost.
                let is_same = shown.is_some_and(|shown| shown == self.html());
                if std::mem::take(&mut self.discarded) || !is_same {
                    self.pasted_in_part = false;
                    effects.push(Effect::ContentReplaced);
                }
            }
        }
        effects.extend(self.missing_shown());
        if !self.asked || page.saving {
            return effects;
        }
        if page.mistake.is_some() {
            self.asked = false;
            effects.push(Effect::DatesRefused);
        } else if let Some(problem) = &page.problem {
            self.asked = false;
            effects.push(Effect::Announce(words::not_saved(
                problem,
                &page.on,
                self.whose(),
            )));
        } else if page.in_doubt {
            if !before.is_some_and(|before| before.in_doubt) {
                effects.push(Effect::Announce(words::NOT_SURE.to_owned()));
            }
        } else if before.is_some_and(|before| before.saving || before.in_doubt) {
            self.asked = false;
            effects.push(Effect::Announce(words::state(calendar, &page.on)));
        }
        effects
    }

    // ----- What the user does -----

    /// The page is seen; at the account it was left at.
    pub(crate) fn open(&mut self) -> Vec<Effect> {
        self.seen += 1;
        self.ask()
    }

    pub(crate) fn close(&mut self) -> Vec<Effect> {
        self.seen = self.seen.saturating_sub(1);
        if self.seen > 0 {
            return Vec::new();
        }
        // What Microsoft has then is read when it is seen again.
        self.forget();
        vec![send(RepliesCommand::Close)]
    }

    /// The reminder leads here, to the first account that has them on.
    pub(crate) fn show_on(&mut self) -> Vec<Effect> {
        match self.on.first() {
            Some(account) => self.show(*account),
            None => Vec::new(),
        }
    }

    pub(crate) fn show(&mut self, account: AccountId) -> Vec<Effect> {
        if self.account == Some(account) || self.mail.account(account).is_none() {
            return Vec::new();
        }
        self.forget();
        self.account = Some(account);
        self.ask()
    }

    pub(crate) fn select_account(&mut self, index: i32) -> Vec<Effect> {
        let accounts = self.mail.accounts();
        let account = usize::try_from(index).ok().and_then(|at| accounts.get(at));
        let account = account.map(|account| account.id);
        account.map_or_else(Vec::new, |account| self.show(account))
    }

    /// The page's button or the bar's.
    pub(crate) fn act(&mut self, window: ParentWindow) -> Vec<Effect> {
        let (Some(page), Some(account)) = (&self.page, self.account) else {
            return Vec::new();
        };
        match page.state {
            RepliesState::NotAllowed => {
                vec![send(RepliesCommand::OpenOnTheWeb { account, window })]
            }
            RepliesState::Unavailable(_) => vec![send(RepliesCommand::TryAgain { account })],
            // It is looked for, not sent again.
            RepliesState::Current if page.in_doubt => {
                vec![send(RepliesCommand::TryAgain { account })]
            }
            RepliesState::Current if page.problem.is_some() => {
                self.asked = true;
                vec![send(RepliesCommand::TryAgain { account })]
            }
            _ => Vec::new(),
        }
    }

    /// Whether the form can be changed now.
    fn open_to_change(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|page| page.state == RepliesState::Current && !page.saving)
    }

    /// Changes the form and has the core keep it.
    fn edit(&mut self, change: impl FnOnce(&mut RepliesForm)) -> Vec<Effect> {
        if !self.open_to_change() {
            return Vec::new();
        }
        let (Some(form), Some(account)) = (&mut self.form, self.account) else {
            return Vec::new();
        };
        let before = form.clone();
        change(form);
        if *form == before {
            return Vec::new();
        }
        let form = form.clone();
        vec![send(RepliesCommand::Edit {
            account,
            before,
            form,
        })]
    }

    fn is_on(&self) -> bool {
        let page = self.page.as_ref();
        page.is_some_and(|page| page.on != RepliesOn::Off)
    }

    /// Off goes to Microsoft at once, as the reminder's button does; the rest waits for "Turn on".
    pub(crate) fn set_mode(&mut self, index: i32) -> Vec<Effect> {
        let Some(mode) = at(&MODES, index) else {
            return Vec::new();
        };
        let Some(before) = self.form.as_ref().map(|form| form.mode) else {
            return Vec::new();
        };
        // A later choice stands, whatever becomes of an earlier "Off".
        self.turning_off = None;
        let mut effects = self.edit(|form| form.mode = mode);
        if mode == RepliesMode::Off
            && !effects.is_empty()
            && self.is_on()
            && let Some(account) = self.account
        {
            self.turning_off = Some(before);
            effects.push(send(RepliesCommand::TurnOff { account }));
        }
        effects
    }

    pub(crate) fn select_text(&mut self, index: i32) -> Vec<Effect> {
        let one_text = self.page.as_ref().is_none_or(|page| page.one_text);
        let everyone_else = match index {
            0 => false,
            1 if !one_text => true,
            _ => return Vec::new(),
        };
        if std::mem::replace(&mut self.everyone_else, everyone_else) == everyone_else {
            return Vec::new();
        }
        self.pasted_in_part = false;
        let mut effects = vec![Effect::ContentReplaced];
        effects.extend(self.missing_shown());
        effects
    }

    /// The text that is edited.
    pub(crate) fn html(&self) -> &str {
        self.form.as_ref().map_or("", |form| self.text_of(form))
    }

    fn text_of<'a>(&self, form: &'a RepliesForm) -> &'a str {
        if self.everyone_else {
            &form.everyone_else
        } else {
            &form.organisation
        }
    }

    pub(crate) fn set_html(&mut self, html: String) -> Vec<Effect> {
        // The editor tells it when the typing rests. The page may show something else by then, and the
        // text is kept all the same.
        let form = self.form.as_mut().or(self.hidden.as_mut());
        let (Some(form), Some(account)) = (form, self.account) else {
            return Vec::new();
        };
        let before = form.clone();
        let text = if self.everyone_else {
            &mut form.everyone_else
        } else {
            &mut form.organisation
        };
        if *text == html {
            return Vec::new();
        }
        *text = html;
        let form = form.clone();
        vec![send(RepliesCommand::Edit {
            account,
            before,
            form,
        })]
    }

    pub(crate) fn set_audience(&mut self, index: i32) -> Vec<Effect> {
        match at(&AUDIENCES, index) {
            Some(outside) => self.edit(|form| form.outside = outside),
            None => Vec::new(),
        }
    }

    pub(crate) fn copy_other(&mut self) -> Vec<Effect> {
        if !self.everyone_else {
            return Vec::new();
        }
        self.pasted_in_part = false;
        let mut effects = self.edit(|form| form.everyone_else.clone_from(&form.organisation));
        if !effects.is_empty() {
            effects.push(Effect::ContentReplaced);
        }
        effects
    }

    pub(crate) fn save(&mut self) -> Vec<Effect> {
        if !self.can_save() {
            return Vec::new();
        }
        self.asked = true;
        let account = self.account;
        let save = account.map(|account| send(RepliesCommand::Save { account }));
        save.into_iter().collect()
    }

    pub(crate) fn discard(&mut self) -> Vec<Effect> {
        if !self.open_to_change() {
            return Vec::new();
        }
        // The core sends its form with a new revision. What is typed and was not handed over goes too.
        self.discarded = true;
        let account = self.account;
        let discard = account.map(|account| send(RepliesCommand::Discard { account }));
        discard.into_iter().collect()
    }

    // ----- The dates -----

    /// An end of the time, as its picker starts.
    pub(crate) fn end(&self, end: End) -> Option<LocalMinute> {
        self.form.as_ref().map(|form| match end {
            End::From => form.from,
            End::Until => form.until,
        })
    }

    fn change_end(&mut self, end: End, change: impl FnOnce(&mut LocalMinute)) -> Vec<Effect> {
        self.edit(|form| {
            change(match end {
                End::From => &mut form.from,
                End::Until => &mut form.until,
            });
        })
    }

    pub(crate) fn set_day(&mut self, end: End, day: Day) -> Vec<Effect> {
        let (year, month, date) = day.date();
        self.change_end(end, |minute| {
            (minute.year, minute.month, minute.day) = (year, month, date);
        })
    }

    pub(crate) fn set_time(&mut self, end: End, (hour, minute): (u8, u8)) -> Vec<Effect> {
        self.change_end(end, |at| (at.hour, at.minute) = (hour, minute))
    }

    pub(crate) fn set_zone(&mut self, zone: &str) -> Vec<Effect> {
        self.edit(|form| zone.clone_into(&mut form.zone))
    }

    // ----- What is shown -----

    fn can_save(&self) -> bool {
        let speaks = |form: &RepliesForm| form.mode != RepliesMode::Off;
        self.open_to_change()
            && self.form.as_ref().is_some_and(speaks)
            && (!self.is_on() || self.page.as_ref().is_some_and(|page| page.changed))
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let accounts = self.mail.accounts();
        let current = accounts
            .iter()
            .position(|account| Some(account.id) == self.account);
        let mut face = Face {
            account_titles: accounts
                .iter()
                .map(|account| self.mail.name(account.id).to_owned())
                .collect(),
            accounts_on: Switches(
                accounts
                    .iter()
                    .map(|account| self.on.contains(&account.id))
                    .collect(),
            ),
            account: current.and_then(|at| i32::try_from(at).ok()).unwrap_or(0),
            notice_kind: "info",
            ..Face::default()
        };
        let name = self.account.map_or("", |id| self.mail.name(id));
        match self.page.as_ref().map(|page| &page.state) {
            None | Some(RepliesState::Loading) => {
                face.state = "loading";
                face.page_title = format!("Getting the automatic replies of {name}");
            }
            Some(RepliesState::Unavailable(problem)) => {
                face.state = "failed";
                face.page_title = format!("Couldn't get the automatic replies of {name}");
                face.page_note = words::not_read(problem, self.whose());
                face.page_action = "Try again";
            }
            Some(RepliesState::NotAllowed) => {
                face.state = "not-allowed";
                face.page_title = format!("{name} doesn't let my-mail change this");
                let place = if self.is_at_google() {
                    face.page_action = "Open Gmail on the web";
                    "Gmail"
                } else {
                    face.page_action = "Open Outlook on the web";
                    "Outlook"
                };
                // Google has no link that names the account, so its page is that of whoever is signed in there first.
                let account = self.account.and_then(|id| self.mail.account(id));
                let switch = account.filter(|_| self.is_at_google()).map(|account| {
                    let address = &account.address;
                    format!(" If another account\nopens, switch to {address} there.")
                });
                face.page_note = format!(
                    "Your organisation decides that. You can set automatic replies\nin {place} on the web.{}",
                    switch.unwrap_or_default()
                );
            }
            Some(RepliesState::Current | RepliesState::AsOf { .. }) => {
                if let (Some(page), Some(form)) = (&self.page, &self.form) {
                    self.form_face(&mut face, page, form, calendar);
                }
            }
        }
        face
    }

    /// Who has them, at the start of a sentence.
    fn whose(&self) -> &'static str {
        let account = self.account.as_slice();
        self.mail.company(account)
    }

    fn is_at_google(&self) -> bool {
        self.whose() == "Google"
    }

    fn form_face(
        &self,
        face: &mut Face,
        page: &RepliesPage,
        form: &RepliesForm,
        calendar: &Calendar,
    ) {
        face.mode = index(&MODES, &form.mode);
        let day = |minute: LocalMinute| minute.date().map(|day| calendar.whole(day));
        face.from_day = day(form.from).unwrap_or_default();
        face.until_day = day(form.until).unwrap_or_default();
        face.from_time = calendar.hour(form.from.hour, form.from.minute);
        face.until_time = calendar.hour(form.until.hour, form.until.minute);
        face.zone_text = form.clock().map_or_else(
            || form.zone.clone(),
            |(city, offset)| words::clock(&city, offset),
        );
        if !page.one_text {
            face.text_names = vec!["Your organisation", "Everyone else"];
        }
        face.text = i32::from(self.everyone_else);
        face.audience = index(&AUDIENCES, &form.outside);
        let is_missing = self.is_missing(self.everyone_else);
        face.narrowed_text = page.narrowed.map_or("", words::narrowed);
        face.text_missing = part_missing::words(is_missing || self.pasted_in_part);
        if let RepliesState::AsOf { read_at } = page.state {
            face.state = "fixed";
            face.notice = words::as_of(calendar, read_at);
            face.notice_kind = "offline";
            return;
        }
        face.state = "form";
        face.saving = page.saving;
        face.date_problem = page.mistake.map_or("", words::mistake);
        face.mode_note = match form.mode {
            _ if page.in_doubt => "",
            RepliesMode::Off => {
                "Nobody gets an automatic reply. Your last text is kept for the next time."
            }
            RepliesMode::On => "On until you turn it off. my-mail reminds you in the main window.",
            RepliesMode::Between => "",
        };
        let unheard = self.everyone_else && form.outside == Outside::Nobody;
        if unheard {
            face.unheard_text = "People outside your organisation get no automatic reply.";
        }
        face.can_copy_other = self.everyone_else && !form.organisation.is_empty();
        if page.in_doubt {
            words::NOT_SURE.clone_into(&mut face.notice);
            face.notice_kind = "warning";
            face.notice_action = "Look again";
        } else if let Some(problem) = &page.problem {
            face.notice = words::not_saved(problem, &page.on, self.whose());
            face.notice_kind = "error";
            face.notice_action = "Try again";
        } else if page.outside_refused {
            "Your organisation doesn't allow automatic replies to people outside it. Colleagues get yours."
                .clone_into(&mut face.notice);
            face.notice_kind = "warning";
        }
        let on = self.is_on();
        let speaks = form.mode != RepliesMode::Off;
        face.save_text = match (speaks, on) {
            (false, _) => "",
            (true, true) => "Save changes",
            (true, false) => "Turn on",
        };
        face.can_save = self.can_save();
        face.can_discard = speaks && page.changed && !page.saving;
        (face.foot_text, face.foot_kind) = if page.problem.is_some() || page.in_doubt {
            ("Your text is kept.".to_owned(), "")
        } else if !speaks {
            let same = "Every app that uses this account shows the same.";
            (same.to_owned(), "")
        } else if !on {
            let once = if self.is_at_google() {
                "Each person gets it once, and again if they still write after four days."
            } else {
                "Each person gets it once, however often they write."
            };
            (once.to_owned(), "")
        } else if page.changed {
            ("People still get the text from before.".to_owned(), "note")
        } else {
            (words::state(calendar, &page.on), "on")
        };
    }
}

/// The half hours of a day, and any other time that is typed.
#[derive(Debug, Default)]
pub(crate) struct TimesView {
    end: End,
    time: (u8, u8),
    marked: usize,
    unread: bool,
}

const HALF_HOURS: usize = 48;

fn half_hour(row: usize) -> (u8, u8) {
    let hour = u8::try_from(row / 2).unwrap_or(23);
    (hour, if row.is_multiple_of(2) { 0 } else { 30 })
}

impl TimesView {
    pub(crate) fn rows(calendar: &Calendar) -> Vec<String> {
        let rows = (0..HALF_HOURS).map(half_hour);
        rows.map(|(hour, minute)| calendar.hour(hour, minute))
            .collect()
    }

    /// Starts at `time`, with the half hour it is in marked.
    pub(crate) fn open(&mut self, end: End, time: (u8, u8)) {
        self.end = end;
        self.unread = false;
        self.set(time);
    }

    fn set(&mut self, time: (u8, u8)) {
        self.time = time;
        self.marked = usize::from(time.0) * 2 + usize::from(time.1 >= 30);
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        let last = i32::try_from(HALF_HOURS - 1).unwrap_or(0);
        let at = i32::try_from(self.marked).unwrap_or(0);
        let next = at.saturating_add(step).clamp(0, last);
        self.unread = false;
        self.set(half_hour(usize::try_from(next).unwrap_or(0)));
    }

    pub(crate) fn typed(&mut self, text: &str) {
        match times::parse_time(text) {
            Some(time) => {
                self.unread = false;
                self.set(time);
            }
            None => self.unread = true,
        }
    }

    /// The time of a row.
    pub(crate) fn choose(&self, row: i32) -> Option<(End, (u8, u8))> {
        let row = usize::try_from(row).ok().filter(|row| *row < HALF_HOURS)?;
        Some((self.end, half_hour(row)))
    }

    /// The time in the field; `None` when it is none.
    pub(crate) fn take(&self) -> Option<(End, (u8, u8))> {
        (!self.unread).then_some((self.end, self.time))
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> TimesFace {
        TimesFace {
            value: calendar.hour(self.time.0, self.time.1),
            problem: if self.unread {
                "Type a time like 08:00."
            } else {
                ""
            },
            marked_row: i32::try_from(self.marked).unwrap_or(0),
            marked_text: calendar.hour(self.time.0, self.time.1),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TimesFace {
    pub(crate) value: String,
    pub(crate) problem: &'static str,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
}

/// A time zone in the list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ZoneRow {
    id: String,
    pub(crate) heading: &'static str,
    pub(crate) separated: bool,
    pub(crate) city: String,
    pub(crate) marks: String,
    pub(crate) note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ZonesFace {
    pub(crate) empty_text: String,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
}

/// The time zones that match, then always this computer's and the mailbox's.
#[derive(Debug, Default)]
pub(crate) struct ZonesView {
    /// "None" stands over one's own zones: one can do without.
    has_none: bool,
    /// Something else was typed, and what stands here is what matched before: `Enter` waits for the answer.
    is_stale: bool,
    query: String,
    rows: Vec<ZoneRow>,
    found: bool,
    marked: usize,
}

impl ZonesView {
    /// With "None", which has no id.
    pub(crate) fn with_none() -> Self {
        Self {
            has_none: true,
            ..Self::default()
        }
    }

    /// What is looked for now.
    pub(crate) fn query(&mut self, text: &str) -> String {
        self.is_stale = text.trim() != self.query;
        text.trim().clone_into(&mut self.query);
        self.query.clone()
    }

    pub(crate) fn search(&mut self, text: &str) -> Command {
        let text = self.query(text);
        Command::Replies(RepliesCommand::FindZone { text })
    }

    /// "None" is there until something else is looked for: `Enter` after a slip of the fingers doesn't choose it.
    fn none(&self) -> Option<ZoneRow> {
        let is_meant = "none".starts_with(&self.query.to_lowercase());
        (self.has_none && is_meant).then(|| ZoneRow {
            city: "None".to_owned(),
            marks: super::shortcuts_view::marks("None", &self.query),
            ..ZoneRow::default()
        })
    }

    pub(crate) fn told(&mut self, zones: &[Zone]) {
        let here = zones.iter().find(|zone| zone.is_computers);
        let here = here.map(|zone| zone.offset_minutes);
        let is_own = |zone: &&Zone| zone.is_computers || zone.is_mailboxes;
        let row = |zone: &Zone| ZoneRow {
            id: zone.id.clone(),
            city: zone.city.clone(),
            marks: super::shortcuts_view::marks(&zone.city, &self.query),
            note: words::zone(zone, here),
            ..ZoneRow::default()
        };
        let mut rows: Vec<ZoneRow> = zones.iter().filter(|zone| !is_own(zone)).map(row).collect();
        let matches = rows.len();
        rows.extend(self.none());
        rows.extend(zones.iter().filter(is_own).map(row));
        if matches > 0 {
            rows[0].heading = "Matches";
            if let Some(first) = rows.get_mut(matches) {
                first.separated = true;
            }
        }
        self.found = matches > 0 || rows.iter().any(|row| !row.marks.is_empty());
        self.rows = rows;
        self.marked = 0;
        self.is_stale = false;
    }

    pub(crate) fn rows(&self) -> &[ZoneRow] {
        &self.rows
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        let last = i32::try_from(self.rows.len()).unwrap_or(i32::MAX) - 1;
        let at = i32::try_from(self.marked).unwrap_or(0);
        let next = at.saturating_add(step).min(last).max(0);
        self.marked = usize::try_from(next).unwrap_or(0);
    }

    pub(crate) fn choose(&self, row: i32) -> Option<&str> {
        if self.is_stale {
            return None;
        }
        let row = self.rows.get(usize::try_from(row).ok()?)?;
        Some(&row.id)
    }

    pub(crate) fn face(&self) -> ZonesFace {
        let marked = self.rows.get(self.marked);
        ZonesFace {
            empty_text: if self.query.is_empty() || self.found || self.rows.is_empty() {
                String::new()
            } else {
                format!("No city or time zone matches “{}”.", self.query)
            },
            marked_row: marked.map_or(-1, |_| i32::try_from(self.marked).unwrap_or(-1)),
            marked_text: marked.map_or_else(String::new, |row| {
                if row.note.is_empty() {
                    row.city.clone()
                } else {
                    format!("{}, {}", row.city, row.note)
                }
            }),
        }
    }
}

#[cfg(test)]
#[path = "replies_view_tests.rs"]
mod tests;
