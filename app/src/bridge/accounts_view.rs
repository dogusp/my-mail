//! What the `Accounts` model shows, computed from the core's [`AccountSummary`] list, and how
//! one list becomes the next through row moves, inserts and removals. Plain Rust, so it is
//! tested without Qt; the `QObject` only replays the plan on the model (ARCHITECTURE §9.2).

use my_mail_core::{AccountId, AccountKind, AccountSummary};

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

/// The second line of a row: "Work · Microsoft 365" or "Personal · Outlook.com", with
/// " · your organisation's own app registration" when it applies (DESIGN §3.10).
pub(crate) fn kind_line(account: &AccountSummary) -> String {
    let mut line = service_words(account.kind).join(" · ");
    if account.own_registration {
        line.push_str(" · your organisation's own app registration");
    }
    line
}

fn service_words(kind: AccountKind) -> [&'static str; 2] {
    match kind {
        AccountKind::Personal => ["Personal", "Outlook.com"],
        AccountKind::WorkOrSchool => ["Work", "Microsoft 365"],
    }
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
    parts.extend(service_words(account.kind));
    if account.own_registration {
        parts.push("your organisation's own app registration");
    }
    if account.needs_sign_in {
        parts.push("needs you to sign in again");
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

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn account(name: &str, address: &str, kind: AccountKind) -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: name.to_owned(),
            address: address.to_owned(),
            initials: "X".to_owned(),
            kind,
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
