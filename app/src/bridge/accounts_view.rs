//! What the `Accounts` model shows, computed from the core's [`AccountSummary`] list, and how
//! one list becomes the next through row moves, inserts and removals. Plain Rust, so it is
//! tested without Qt; the `QObject` only replays the plan on the model (ARCHITECTURE §9.2).

use my_mail_core::{AccountId, AccountSummary, Provider, RemovalFacts, ServerSignIn as SignIn};

use crate::bridge::contacts_text::listed;
use crate::bridge::mail_data;

/// One row of Settings → Accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: AccountId,
    pub(crate) account_id: String,
    pub(crate) display_name: String,
    pub(crate) address: String,
    pub(crate) initials: String,
    pub(crate) kind_line: String,
    pub(crate) needs_sign_in: bool,
    pub(crate) spoken_name: String,
    /// The account as the core sent it.
    pub(crate) summary: AccountSummary,
}

/// The second line of a row: "Work · Microsoft 365", "Personal · Yahoo · app password" or "Mail server · mail.example.org", with
/// " · your organisation's own app registration" when it applies (DESIGN §3.10).
pub(crate) fn kind_line(account: &AccountSummary) -> String {
    let mut line = service_words(account).join(" · ");
    if account.own_registration {
        line.push_str(" · your organisation's own app registration");
    }
    line
}

/// "Work" or "Personal", the service, and an app password where it has one; a mail server my-mail doesn't know goes by its
/// name, so that two of them are told apart.
fn service_words(account: &AccountSummary) -> Vec<&str> {
    let Some(server) = account.server.as_deref() else {
        let kind = account.kind;
        return kind
            .word()
            .into_iter()
            .chain([mail_data::provider(kind)])
            .collect();
    };
    if account.is_on_this_computer() {
        return vec!["Mail server", "on this computer"];
    }
    let Some(provider) = account.provider() else {
        return vec!["Mail server", server];
    };
    let password = match provider.sign_in() {
        SignIn::AppPassword | SignIn::AppPasswordOrOwnClient if provider == Provider::ICloud => {
            Some("app-specific password")
        }
        SignIn::AppPassword | SignIn::AppPasswordOrOwnClient => Some("app password"),
        _ => None,
    };
    ["Personal", provider.name()]
        .into_iter()
        .chain(password)
        .collect()
}

/// The row's sentence for screen readers (DESIGN §5): "Alex Morgan, alex.morgan@example.com,
/// Work, Microsoft 365", then ", your organisation's own app registration" and ", needs you to
/// sign in again" when they apply. Without a name, the address leads.
pub(crate) fn spoken_name(account: &AccountSummary) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !account.display_name.trim().is_empty() {
        parts.push(&account.display_name);
    }
    parts.push(&account.address);
    for word in service_words(account) {
        parts.push(word);
    }
    if account.own_registration {
        parts.push("your organisation's own app registration");
    }
    if account.needs_sign_in {
        parts.push(if account.server.is_some() {
            "needs a new password"
        } else {
            "needs you to sign in again"
        });
    }
    parts.join(", ")
}

/// How an account is named in a sentence: its name, or its address when it has none.
pub(crate) fn name_of(account: &AccountSummary) -> &str {
    if account.display_name.trim().is_empty() {
        &account.address
    } else {
        &account.display_name
    }
}

/// What a screen reader hears after a move (DESIGN §3.10): "Moved Sam Lee to position 1 of 3".
pub(crate) fn moved(account: &AccountSummary, position: usize, count: usize) -> String {
    format!(
        "Moved {} to position {} of {count}",
        name_of(account),
        position.saturating_add(1)
    )
}

impl Row {
    pub(crate) fn of(account: &AccountSummary) -> Self {
        Self {
            id: account.id,
            account_id: account.id.to_string(),
            display_name: account.display_name.clone(),
            address: account.address.clone(),
            initials: account.initials.clone(),
            kind_line: kind_line(account),
            needs_sign_in: account.needs_sign_in,
            spoken_name: spoken_name(account),
            summary: account.clone(),
        }
    }
}

/// One step that turns the model's rows into the core's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Remove the row at this index.
    Remove(usize),
    /// Insert the list's row `from_list` at this index.
    Insert { at: usize, from_list: usize },
    /// Move the row at `from` up to `to` (`to < from`).
    Move { from: usize, to: usize },
    /// The row at this index shows other values now.
    Change(usize),
}

/// The steps that turn `old` into `new`, each applied to the result of the ones before: removals
/// (from the bottom), then, top to bottom, every row that is not in its place is moved up or
/// inserted, then changed rows. Rows are matched by id; a list without repeated ids is assumed
/// (the core's ids are unique).
pub(crate) fn plan(old: &[Row], new: &[Row]) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut current: Vec<AccountId> = old.iter().map(|row| row.id).collect();
    for index in (0..current.len()).rev() {
        if !new.iter().any(|row| row.id == current[index]) {
            steps.push(Step::Remove(index));
            current.remove(index);
        }
    }
    for (target, row) in new.iter().enumerate() {
        if current.get(target) == Some(&row.id) {
            continue;
        }
        if let Some(from) = current.iter().position(|id| *id == row.id) {
            steps.push(Step::Move { from, to: target });
            let id = current.remove(from);
            current.insert(target, id);
        } else {
            steps.push(Step::Insert {
                at: target,
                from_list: target,
            });
            current.insert(target, row.id);
        }
    }
    for (index, row) in new.iter().enumerate() {
        if let Some(before) = old.iter().find(|before| before.id == row.id)
            && before != row
        {
            steps.push(Step::Change(index));
        }
    }
    steps
}

/// Applies `steps` to `rows` the way the model does, with `new` as the source of inserted and
/// changed rows.
pub(crate) fn apply(rows: &mut Vec<Row>, new: &[Row], steps: &[Step]) {
    for step in steps {
        match *step {
            Step::Remove(index) => {
                rows.remove(index);
            }
            Step::Insert { at, from_list } => rows.insert(at, new[from_list].clone()),
            Step::Move { from, to } => {
                let row = rows.remove(from);
                rows.insert(to, row);
            }
            Step::Change(index) => rows[index] = new[index].clone(),
        }
    }
}

/// Moves `rows[from]` to `to`, when both are rows and differ.
pub(crate) fn move_row(rows: &mut Vec<Row>, from: usize, to: usize) -> bool {
    if from >= rows.len() || to >= rows.len() || from == to {
        return false;
    }
    let row = rows.remove(from);
    rows.insert(to, row);
    true
}

/// The moves made on screen that the core has not answered yet. Each move is answered by a list
/// and then `AccountMoved` (or, when it failed, a list and `AccountsProblem`). A list that comes
/// while moves wait is older than the rows on screen (two quick Alt+Down: the first answer would
/// put the row back one place before the second answer moves it on), so it is held, and the
/// last one held is shown when every move has been answered. A list with other accounts in it (one
/// added or removed meanwhile) is shown at once and ends the wait: the core's list is the truth.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Moves {
    waiting: usize,
    held: Option<Vec<AccountSummary>>,
}

impl Moves {
    /// A move was made on screen and sent to the core.
    pub(crate) fn sent(&mut self) {
        self.waiting = self.waiting.saturating_add(1);
    }

    /// The core sent `list` while `rows` are on screen: the list to show now, or `None` when it is
    /// older than the moves on screen.
    pub(crate) fn list(
        &mut self,
        list: &[AccountSummary],
        rows: &[Row],
    ) -> Option<Vec<AccountSummary>> {
        let same_accounts = list.len() == rows.len()
            && list
                .iter()
                .all(|account| rows.iter().any(|row| row.id == account.id));
        if self.waiting > 0 && same_accounts {
            self.held = Some(list.to_vec());
            return None;
        }
        self.waiting = 0;
        self.held = None;
        Some(list.to_vec())
    }

    /// The core answered a move (`AccountMoved`, or `AccountsProblem` about a move): the list to
    /// show now that every move is answered, if one was held.
    pub(crate) fn answered(&mut self) -> Option<Vec<AccountSummary>> {
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting == 0 {
            self.held.take()
        } else {
            None
        }
    }
}

/// The question before an account is removed with something only this computer has (DESIGN §3.10): its
/// title, what would be lost, and with `stops` which files are no longer brought in. Snoozed mail is on the server, but only my-mail knows when it comes back.
pub(crate) fn removal_question(facts: &RemovalFacts, stops: &str) -> [String; 2] {
    let mut lost = Vec::new();
    match facts.unsent {
        0 => {}
        1 => lost.push("1 unsent message".to_owned()),
        unsent => lost.push(format!("{unsent} unsent messages")),
    }
    match facts.event_drafts {
        0 => {}
        1 => lost.push("1 draft of an event".to_owned()),
        drafts => lost.push(format!("{drafts} drafts of events")),
    }
    match facts.changes {
        0 => {}
        1 => lost.push("1 change that hasn't reached the server".to_owned()),
        changes => lost.push(format!("{changes} changes that haven't reached the server")),
    }
    let mut text = if lost.is_empty() {
        "Your mail stays on the server".to_owned()
    } else {
        let lost = listed(&lost);
        format!("{lost} would be lost. Everything else stays on the server")
    };
    match facts.snoozed {
        0 => {}
        1 => text.push_str(", but 1 snoozed message won't come back by itself"),
        snoozed => {
            text.push_str(", but ");
            text.push_str(&snoozed.to_string());
            text.push_str(" snoozed messages won't come back by themselves");
        }
    }
    text.push('.');
    text.push_str(stops);
    [format!("Remove {}?", facts.account.address), text]
}

/// Where the removal the user asked for is: one at a time, and always about an account, never a row,
/// which may be another one by the time of the answer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    /// None is asked for.
    #[default]
    None,
    /// The core was asked what would be lost.
    Asked(AccountId),
    /// The question is on screen.
    Open(AccountId),
}

/// What the core's answer leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answered {
    /// Nobody waits for it any more.
    Nothing,
    /// Nothing would be lost: the account goes without a question.
    Remove(AccountId),
    /// The question to show: its title and its text.
    Ask([String; 2]),
}

impl Removal {
    /// The user wants `account` removed. Whether to ask the core about it: not while another removal
    /// waits for its answer.
    pub(crate) fn ask(&mut self, account: AccountId) -> bool {
        let free = *self == Self::None;
        if free {
            *self = Self::Asked(account);
        }
        free
    }

    /// The core said what would be lost.
    pub(crate) fn told(&mut self, facts: &RemovalFacts, stops: &str) -> Answered {
        let account = facts.account.id;
        if *self != Self::Asked(account) {
            return Answered::Nothing;
        }
        if facts.loses_nothing() {
            *self = Self::None;
            return Answered::Remove(account);
        }
        *self = Self::Open(account);
        Answered::Ask(removal_question(facts, stops))
    }

    /// The core could not say what would be lost; the account stays.
    pub(crate) fn failed(&mut self, account: AccountId) {
        if *self == Self::Asked(account) {
            *self = Self::None;
        }
    }

    /// The user answered the question, or went away from it: the account to remove, if any.
    pub(crate) fn answer(&mut self, remove: bool) -> Option<AccountId> {
        match std::mem::take(self) {
            Self::Open(account) if remove => Some(account),
            _ => None,
        }
    }

    /// These accounts are shown now. Whether the question on screen is about one that is not among them.
    pub(crate) fn shown(&mut self, rows: &[Row]) -> bool {
        let (Self::Asked(account) | Self::Open(account)) = *self else {
            return false;
        };
        if rows.iter().any(|row| row.id == account) {
            return false;
        }
        matches!(std::mem::take(self), Self::Open(_))
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::AccountKind;
    use proptest::prelude::*;

    use super::*;

    fn account(name: &str, address: &str, kind: AccountKind) -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: name.to_owned(),
            address: address.to_owned(),
            initials: "X".to_owned(),
            kind,
            server: None,
            own_registration: false,
            needs_sign_in: false,
        }
    }

    #[test]
    fn rows_say_the_kind_and_the_registration() {
        let mut work = account(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::WorkOrSchool,
        );
        assert_eq!(kind_line(&work), "Work · Microsoft 365");
        assert_eq!(
            spoken_name(&work),
            "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365"
        );
        work.own_registration = true;
        work.needs_sign_in = true;
        assert_eq!(
            kind_line(&work),
            "Work · Microsoft 365 · your organisation's own app registration"
        );
        assert_eq!(
            spoken_name(&work),
            "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365, your organisation's own \
             app registration, needs you to sign in again"
        );
        let personal = account("Sam Lee", "sam.lee@example.org", AccountKind::Personal);
        assert_eq!(kind_line(&personal), "Personal · Outlook.com");
        let row = Row::of(&personal);
        assert_eq!(row.account_id, personal.id.to_string());
        assert_eq!(row.display_name, "Sam Lee");
        assert_eq!(row.address, "sam.lee@example.org");
        assert_eq!(row.initials, "X");
        assert!(!row.needs_sign_in);
    }

    #[test]
    fn an_account_says_whose_service_it_is() {
        for (kind, line) in [
            (AccountKind::Gmail, "Personal · Gmail"),
            (AccountKind::GoogleWorkspace, "Work · Google Workspace"),
        ] {
            assert_eq!(kind_line(&account("Sam", "sam@example.org", kind)), line);
        }
        for (server, line) in [
            ("mail.example.org", "Mail server · mail.example.org"),
            ("127.0.0.1", "Mail server · on this computer"),
            ("localhost", "Mail server · on this computer"),
            ("::1", "Mail server · on this computer"),
            ("imap.gmail.com", "Personal · Gmail · app password"),
            ("imap.mail.yahoo.com", "Personal · Yahoo · app password"),
            (
                "imap.mail.me.com",
                "Personal · iCloud · app-specific password",
            ),
            ("imap.fastmail.com", "Personal · Fastmail"),
        ] {
            let mut account = account("Sam", "sam@example.org", AccountKind::MailServer);
            account.server = Some(server.to_owned());
            assert_eq!(kind_line(&account), line);
            let spoken = line.replace(" · ", ", ");
            assert_eq!(
                spoken_name(&account),
                format!("Sam, sam@example.org, {spoken}")
            );
        }
    }

    #[test]
    fn an_account_without_a_name_is_spoken_and_announced_by_its_address() {
        let nameless = account(" ", "sam.lee@example.org", AccountKind::Personal);
        assert_eq!(
            spoken_name(&nameless),
            "sam.lee@example.org, Personal, Outlook.com"
        );
        assert_eq!(
            moved(&nameless, 0, 3),
            "Moved sam.lee@example.org to position 1 of 3"
        );
        let named = account("Sam Lee", "sam.lee@example.org", AccountKind::Personal);
        assert_eq!(moved(&named, 2, 3), "Moved Sam Lee to position 3 of 3");
    }

    fn facts(account: &AccountSummary, changes: u32, unsent: u32) -> RemovalFacts {
        RemovalFacts {
            account: account.clone(),
            changes,
            unsent,
            event_drafts: 0,
            snoozed: 0,
        }
    }

    #[test]
    fn the_question_counts_what_would_be_lost() {
        const REST: &str = "would be lost. Everything else stays on the server";
        const ONE: &str = "1 change that hasn't reached the server";
        const THREE: &str = "3 changes that haven't reached the server";
        const BACK: &str = "but 1 snoozed message won't come back by itself.";
        const ALL_BACK: &str = "but 4 snoozed messages won't come back by themselves.";
        let sam = account("Sam Lee", "sam.lee@example.org", AccountKind::Personal);
        for (unsent, changes, snoozed, text) in [
            (0, 1, 0, format!("{ONE} {REST}.")),
            (0, 3, 0, format!("{THREE} {REST}.")),
            (1, 0, 0, format!("1 unsent message {REST}.")),
            (2, 0, 0, format!("2 unsent messages {REST}.")),
            (1, 1, 0, format!("1 unsent message and {ONE} {REST}.")),
            (2, 3, 0, format!("2 unsent messages and {THREE} {REST}.")),
            (0, 0, 1, format!("Your mail stays on the server, {BACK}")),
            (
                0,
                0,
                4,
                format!("Your mail stays on the server, {ALL_BACK}"),
            ),
            (0, 3, 1, format!("{THREE} {REST}, {BACK}")),
            (1, 0, 4, format!("1 unsent message {REST}, {ALL_BACK}")),
            (
                2,
                1,
                4,
                format!("2 unsent messages and {ONE} {REST}, {ALL_BACK}"),
            ),
        ] {
            let facts = RemovalFacts {
                snoozed,
                ..facts(&sam, changes, unsent)
            };
            assert_eq!(
                removal_question(&facts, ""),
                ["Remove sam.lee@example.org?".to_owned(), text]
            );
        }
    }

    #[test]
    fn events_being_written_stand_after_the_unsent_mail() {
        let sam = account("Sam Lee", "sam.lee@example.org", AccountKind::Personal);
        for (drafts, unsent, changes, lost) in [
            (1, 0, 0, "1 draft of an event"),
            (3, 0, 0, "3 drafts of events"),
            (1, 1, 0, "1 unsent message and 1 draft of an event"),
            (
                1,
                2,
                1,
                "2 unsent messages, 1 draft of an event and 1 change that hasn't reached the server",
            ),
        ] {
            let facts = RemovalFacts {
                event_drafts: drafts,
                ..facts(&sam, changes, unsent)
            };
            assert!(!facts.loses_nothing());
            assert_eq!(
                removal_question(&facts, "")[1],
                format!("{lost} would be lost. Everything else stays on the server.")
            );
        }
    }

    #[test]
    fn snoozed_mail_alone_is_asked_about() {
        let (sam, ..) = three();
        let mut removal = Removal::default();
        assert!(removal.ask(sam.id));
        let facts = RemovalFacts {
            snoozed: 1,
            ..facts(&sam, 0, 0)
        };
        assert!(matches!(removal.told(&facts, ""), Answered::Ask(_)));
    }

    #[test]
    fn with_nothing_to_lose_nothing_is_asked() {
        let (sam, alex, _) = three();
        let mut removal = Removal::default();
        assert!(removal.ask(sam.id));
        assert!(!removal.ask(sam.id), "a second Delete asks nothing more");
        assert!(!removal.ask(alex.id), "one at a time");
        assert_eq!(removal.told(&facts(&alex, 0, 0), ""), Answered::Nothing);
        assert_eq!(
            removal.told(&facts(&sam, 0, 0), ""),
            Answered::Remove(sam.id)
        );
        assert_eq!(
            removal.told(&facts(&sam, 0, 0), ""),
            Answered::Nothing,
            "never removed twice"
        );
        assert!(removal.ask(alex.id));
    }

    #[test]
    fn a_question_is_answered_once() {
        let (sam, alex, _) = three();
        let mut removal = Removal::default();
        for remove in [true, false] {
            assert!(removal.ask(sam.id));
            assert_eq!(
                removal.told(&facts(&sam, 1, 0), ""),
                Answered::Ask(removal_question(&facts(&sam, 1, 0), ""))
            );
            assert!(!removal.ask(alex.id), "the question is open");
            assert_eq!(removal.answer(remove), remove.then_some(sam.id));
            assert_eq!(removal.answer(true), None);
        }
    }

    #[test]
    fn who_goes_away_is_not_asked_later() {
        let (sam, ..) = three();
        let mut removal = Removal::default();
        assert!(removal.ask(sam.id));
        assert_eq!(removal.answer(true), None, "nothing was asked yet");
        assert_eq!(removal.told(&facts(&sam, 1, 0), ""), Answered::Nothing);
        assert_eq!(removal.told(&facts(&sam, 0, 0), ""), Answered::Nothing);
    }

    #[test]
    fn a_failure_and_an_account_that_is_gone_end_it() {
        let (sam, alex, _) = three();
        let (both, only_alex) = (
            [Row::of(&sam), Row::of(&alex)],
            std::slice::from_ref(&alex).iter().map(Row::of),
        );
        let only_alex: Vec<Row> = only_alex.collect();
        let mut removal = Removal::default();
        assert!(!removal.shown(&only_alex));
        assert!(removal.ask(sam.id));
        removal.failed(alex.id);
        assert_eq!(removal, Removal::Asked(sam.id), "about another one");
        removal.failed(sam.id);
        assert_eq!(removal, Removal::None);

        // Gone before the answer: nothing is on screen to take away.
        assert!(removal.ask(sam.id));
        assert!(!removal.shown(&both));
        assert!(!removal.shown(&only_alex));
        assert_eq!(removal, Removal::None);

        // Gone while the question is open.
        assert!(removal.ask(sam.id));
        assert!(matches!(
            removal.told(&facts(&sam, 0, 1), ""),
            Answered::Ask(_)
        ));
        removal.failed(sam.id);
        assert!(!removal.shown(&both), "the question stays");
        assert!(removal.shown(&only_alex));
        assert_eq!(removal.answer(true), None);
    }

    #[test]
    fn a_local_move_keeps_to_the_rows() {
        let rows: Vec<Row> = (0..3)
            .map(|n| {
                Row::of(&account(
                    "N",
                    &format!("{n}@example.com"),
                    AccountKind::Personal,
                ))
            })
            .collect();
        let mut moved_rows = rows.clone();
        assert!(move_row(&mut moved_rows, 0, 2));
        assert_eq!(moved_rows[2], rows[0]);
        for (from, to) in [(0, 0), (3, 0), (0, 3), (5, 9)] {
            let mut same = rows.clone();
            assert!(!move_row(&mut same, from, to));
            assert_eq!(same, rows);
        }
    }

    #[test]
    fn a_plan_names_each_kind_of_step() {
        let a = Row::of(&account("A", "a@example.com", AccountKind::Personal));
        let b = Row::of(&account("B", "b@example.com", AccountKind::Personal));
        let c = Row::of(&account("C", "c@example.com", AccountKind::Personal));
        assert_eq!(plan(&[a.clone(), b.clone()], &[a.clone(), b.clone()]), []);
        assert_eq!(
            plan(&[a.clone(), b.clone()], std::slice::from_ref(&a)),
            [Step::Remove(1)]
        );
        assert_eq!(
            plan(std::slice::from_ref(&a), &[c.clone(), a.clone()]),
            [Step::Insert {
                at: 0,
                from_list: 0
            }]
        );
        assert_eq!(
            plan(&[a.clone(), b.clone()], &[b.clone(), a.clone()]),
            [Step::Move { from: 1, to: 0 }]
        );
        let mut changed = b.clone();
        changed.needs_sign_in = true;
        assert_eq!(plan(&[a.clone(), b], &[a, changed]), [Step::Change(1)]);
    }

    fn rows_from(ids: &[u8], pool: &[AccountSummary], flags: &[bool]) -> Vec<Row> {
        ids.iter()
            .map(|&n| {
                let mut row = Row::of(&pool[usize::from(n)]);
                row.needs_sign_in = flags[usize::from(n)];
                row
            })
            .collect()
    }

    proptest! {
        /// Any list turns into any other, row moves only upwards and every index in range.
        #[test]
        fn a_plan_turns_any_list_into_any_other(
            old in proptest::sample::subsequence((0_u8..8).collect::<Vec<_>>(), 0..=8).prop_shuffle(),
            new in proptest::sample::subsequence((0_u8..8).collect::<Vec<_>>(), 0..=8).prop_shuffle(),
            old_flags in proptest::collection::vec(any::<bool>(), 8),
            new_flags in proptest::collection::vec(any::<bool>(), 8),
        ) {
            let pool: Vec<AccountSummary> = (0..8)
                .map(|n| account("N", &format!("{n}@example.com"), AccountKind::Personal))
                .collect();
            let old = rows_from(&old, &pool, &old_flags);
            let new = rows_from(&new, &pool, &new_flags);
            let steps = plan(&old, &new);
            let mut rows = old.clone();
            let mut length = rows.len();
            for step in &steps {
                match *step {
                    Step::Remove(index) => { prop_assert!(index < length); length -= 1; }
                    Step::Insert { at, .. } => { prop_assert!(at <= length); length += 1; }
                    Step::Move { from, to } => { prop_assert!(to < from && from < length); }
                    Step::Change(index) => prop_assert!(index < length),
                }
            }
            apply(&mut rows, &new, &steps);
            prop_assert_eq!(&rows, &new);
            // Nothing to do between equal lists.
            prop_assert!(plan(&new, &new).is_empty());
        }
    }
    fn ids(rows: &[Row]) -> Vec<AccountId> {
        rows.iter().map(|row| row.id).collect()
    }

    /// Shows `list` on `rows` the way the model does.
    fn show(rows: &mut Vec<Row>, list: &[AccountSummary]) {
        let new: Vec<Row> = list.iter().map(Row::of).collect();
        let steps = plan(rows, &new);
        apply(rows, &new, &steps);
    }

    fn three() -> (AccountSummary, AccountSummary, AccountSummary) {
        (
            account("A", "a@example.com", AccountKind::WorkOrSchool),
            account("B", "b@example.org", AccountKind::Personal),
            account("C", "c@example.net", AccountKind::WorkOrSchool),
        )
    }

    #[test]
    fn two_quick_moves_down_never_put_the_row_back() {
        let (a, b, c) = three();
        let mut rows: Vec<Row> = [&a, &b, &c].into_iter().map(Row::of).collect();
        let mut moves = Moves::default();
        // Alt+Down twice, before the core answers either.
        assert!(move_row(&mut rows, 0, 1));
        moves.sent();
        assert!(move_row(&mut rows, 1, 2));
        moves.sent();
        let end = vec![b.id, c.id, a.id];
        assert_eq!(ids(&rows), end);
        // The first answer: its list is older than the screen.
        let first = [b.clone(), a.clone(), c.clone()];
        assert_eq!(moves.list(&first, &rows), None, "held, not shown");
        assert_eq!(ids(&rows), end);
        assert_eq!(moves.answered(), None, "one move still waits");
        // The second answer.
        let second = [b.clone(), c.clone(), a.clone()];
        assert_eq!(moves.list(&second, &rows), None);
        let shown = moves
            .answered()
            .expect("every move answered: the last list");
        show(&mut rows, &shown);
        assert_eq!(ids(&rows), end);
        // Nothing waits now: the next list shows at once.
        assert_eq!(moves.list(&second, &rows), Some(second.to_vec()));
    }

    #[test]
    fn a_failed_move_puts_the_rows_back_once_every_move_is_answered() {
        let (a, b, c) = three();
        let mut rows: Vec<Row> = [&a, &b, &c].into_iter().map(Row::of).collect();
        let mut moves = Moves::default();
        move_row(&mut rows, 0, 1);
        moves.sent();
        move_row(&mut rows, 1, 2);
        moves.sent();
        // The first move worked, the second failed: the core's list is the order after the first.
        assert_eq!(moves.list(&[b.clone(), a.clone(), c.clone()], &rows), None);
        assert_eq!(moves.answered(), None);
        assert_eq!(moves.list(&[b.clone(), a.clone(), c.clone()], &rows), None);
        let shown = moves.answered().expect("the list after the problem");
        show(&mut rows, &shown);
        assert_eq!(ids(&rows), vec![b.id, a.id, c.id]);
    }

    #[test]
    fn a_list_with_other_accounts_shows_at_once_and_ends_the_wait() {
        let (a, b, c) = three();
        let mut rows: Vec<Row> = [&a, &b].into_iter().map(Row::of).collect();
        let mut moves = Moves::default();
        move_row(&mut rows, 0, 1);
        moves.sent();
        // A sign-in added C meanwhile.
        let list = [b.clone(), a.clone(), c.clone()];
        assert_eq!(moves.list(&list, &rows), Some(list.to_vec()));
        // The move's own answer comes later and changes nothing.
        assert_eq!(moves.answered(), None);
        assert_eq!(
            moves.list(&list, &[&b, &a, &c].map(Row::of)),
            Some(list.to_vec())
        );
    }

    #[test]
    fn without_moves_every_list_shows() {
        let (a, b, _) = three();
        let rows: Vec<Row> = [&a, &b].into_iter().map(Row::of).collect();
        let mut moves = Moves::default();
        let list = [b.clone(), a.clone()];
        assert_eq!(moves.list(&list, &rows), Some(list.to_vec()));
        assert_eq!(moves.answered(), None, "an answer nobody waits for");
    }
}
