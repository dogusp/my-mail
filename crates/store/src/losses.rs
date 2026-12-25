//! What of an account is on this computer only, to say before the account is removed.
//!
//! Everything of an account goes with its row. Most of it the server has too; some of it is how the
//! user likes to see things; and some would be lost for good, which is what is counted here. The
//! decision for every table is in the tests below and, with its reasons, in `docs/ARCHITECTURE.md` §9.2: a
//! new table fails a test until somebody has decided about it.

use my_mail_model::{AccountId, DraftId};

use crate::actions::steps;
use crate::db::Db;
use crate::parcels::CopyState;
use crate::rules;
use crate::sync;
use crate::writing::drafts_not_on_server;
use crate::{Store, StoreError, calendars, contacts};

/// What of an account is on this computer only and would be lost with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotOnServer {
    /// How many things the user did are not on the server yet: steps, counted as in
    /// [`Store::waiting_steps`]; those in calendars and contacts; answers to invitations on their way; automatic replies that
    /// were changed and not saved; rules the server does not have as they are here; and mails that were sent and whose copy
    /// for Sent is on this computer only.
    pub changes: u32,
    /// The drafts the server does not have as they are here (never saved, or with words, files or their
    /// deletion still to come), but for those in the outbox.
    pub drafts: Vec<DraftId>,
    /// How many events were written and never sent.
    pub event_drafts: u32,
    /// How many mails are in the outbox, those that failed or may have been sent included. Not those that were sent.
    pub unsent: u32,
    /// How many messages wait in the Snoozed folder, on the server too. Only when they come back is
    /// lost: they would stay there.
    pub snoozed: u32,
}

impl Store {
    /// What only this computer has of `account`, and what would be lost with it.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn not_on_server(&self, account: AccountId) -> Result<NotOnServer, StoreError> {
        self.call(move |connection, path| of(Db::new(connection, path), &account.to_string()))
            .await
    }
}

pub(crate) fn of(db: Db<'_>, account: &str) -> Result<NotOnServer, StoreError> {
    let answers = db.count(
        "SELECT count(*) FROM meeting_answers WHERE account_id = ?1",
        [account],
    )?;
    let replies = db.count(
        "SELECT count(*) FROM automatic_replies WHERE account_id = ?1 AND unsaved IS NOT NULL",
        [account],
    )?;
    Ok(NotOnServer {
        changes: steps::waiting_of(db, account)?
            .saturating_add(answers)
            .saturating_add(replies)
            .saturating_add(calendars::waiting_steps(db, account)?)
            .saturating_add(contacts::waiting_steps(db, account)?)
            .saturating_add(copies_only_here(db, account)?)
            .saturating_add(rules::waiting(db, account)?),
        drafts: drafts_not_on_server(db, account)?,
        event_drafts: db.count(
            "SELECT count(*) FROM event_drafts WHERE account_id = ?1 AND sent_step IS NULL",
            [account],
        )?,
        unsent: db.count(
            "SELECT count(*) FROM outbox AS o JOIN drafts AS d ON d.id = o.draft_id \
             WHERE d.account_id = ?1 AND o.state <> 'sent'",
            [account],
        )?,
        snoozed: snoozed(db, account)?,
    })
}

/// How many mails were sent whose copy is, for all anybody knows, on this computer only. One the user let go is not here any more.
fn copies_only_here(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    let states = db.all(
        "SELECT copy FROM parcels WHERE account_id = ?1 AND state = 'sent' AND done_at IS NULL",
        [account],
        |row| row.get::<_, String>(0),
    )?;
    let mut count = 0_u32;
    for state in states {
        let state = CopyState::of(&state).ok_or_else(|| db.invalid("parcels", "copy"))?;
        count = count.saturating_add(u32::from(state.is_only_here()));
    }
    Ok(count)
}

/// How many messages would stay snoozed for ever: those the server has in the Snoozed folder. One it does
/// not have there yet is a change on its way. One that is not stored here counts while the folder is being
/// read, since it may be in what is still to come.
fn snoozed(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    db.count(
        &format!(
            "SELECT count(*) FROM snoozes AS s \
         JOIN snoozed_folders AS f ON f.account_id = s.account_id \
         LEFT JOIN messages AS m ON m.account_id = s.account_id AND m.server_id = s.server_id \
         LEFT JOIN message_shadows AS h ON h.message_id = m.id \
         JOIN {} AS y ON y.folder_id = f.folder_id \
         WHERE s.account_id = ?1 AND NOT EXISTS (SELECT 1 FROM message_deletions AS d \
           WHERE d.account_id = s.account_id AND d.server_id = s.server_id) AND CASE WHEN m.id IS NULL \
           THEN y.cursor IS NULL OR y.pass_open = 1 \
           ELSE m.folder_id = f.folder_id \
             AND (h.message_id IS NULL OR h.folder_id = f.folder_id) END",
            sync::OF_FOLDERS
        ),
        [account],
    )
}

#[cfg(test)]
mod tests {
    use my_mail_model::{MessageId, Timestamp};

    use super::*;
    use crate::testing::{add_account, database, path};
    use crate::{InvitationAnswer, KeptReplies, PendingAnswer};

    /// What becomes of what a table holds when the account goes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fate {
        /// It would be lost, and the question counts it.
        Counted,
        /// The server has it, or it can be read or worked out again.
        Elsewhere,
        /// It would be lost, and is no work of the user's: how things are shown, or what helps along.
        Taste,
        /// It belongs to no account and stays.
        Stays,
    }
    use Fate::{Counted, Elsewhere, Stays, Taste};

    /// Every table. One that is new belongs here and in ARCHITECTURE §9.2, once it is decided whether
    /// the question before an account is removed has to count it.
    const TABLES: [(&str, Fate); 122] = [
        ("account_addresses", Elsewhere),
        ("account_capabilities", Elsewhere),
        ("account_dav_declined", Taste),
        ("account_dav_hosts", Taste),
        ("account_dav_servers", Taste),
        ("account_permissions", Elsewhere),
        ("account_servers", Taste),
        ("account_sending", Elsewhere),
        ("accounts", Elsewhere),
        ("action_steps", Counted),
        ("agenda_events", Elsewhere),
        ("agenda_series", Elsewhere),
        ("agendas", Elsewhere),
        ("automatic_replies", Counted),
        ("calendar_windows", Elsewhere),
        ("calendars", Taste),
        ("categories", Counted),
        ("change_kept", Elsewhere),
        ("change_own", Elsewhere),
        ("chosen_keys", Taste),
        ("collapsed_accounts", Taste),
        ("collapsed_folders", Taste),
        ("confirmed_folders", Taste),
        ("contact_accounts", Taste),
        ("contact_addresses", Elsewhere),
        ("contact_deletions", Elsewhere),
        ("contact_group_says", Elsewhere),
        ("contact_groups", Elsewhere),
        ("contact_index", Elsewhere),
        ("contact_places", Elsewhere),
        ("contact_texts", Elsewhere),
        ("contacts", Taste),
        ("contacts_apart", Taste),
        ("contents", Elsewhere),
        ("draft_answers", Counted),
        ("draft_copies", Elsewhere),
        ("draft_files", Counted),
        ("drafts", Counted),
        ("drafts_to_list", Elsewhere),
        ("event_drafts", Counted),
        // With the drafts and the changes they are for.
        ("event_files", Counted),
        ("event_index", Elsewhere),
        ("event_left_out", Elsewhere),
        ("event_texts", Elsewhere),
        ("events", Elsewhere),
        // The files are not touched: it can be begun again.
        ("export_files", Taste),
        ("export_items", Taste),
        ("export_losses", Taste),
        ("export_shelves", Taste),
        ("exports", Taste),
        ("favourite_folders", Taste),
        ("folder_changes", Counted),
        ("folder_list_sync", Elsewhere),
        ("folder_numberings", Elsewhere),
        ("folders", Elsewhere),
        ("group_members", Elsewhere),
        ("group_members_sought", Elsewhere),
        ("handed_out", Elsewhere),
        ("item_change_links", Elsewhere),
        ("item_changes", Counted),
        ("item_notices", Taste),
        ("import_folders", Taste),
        ("import_hours", Taste),
        ("import_items", Taste),
        ("import_losses", Taste),
        ("import_calls", Taste),
        ("import_made", Taste),
        ("import_shelves", Taste),
        ("import_targets", Taste),
        ("import_there", Taste),
        ("import_things", Taste),
        ("imports", Taste),
        ("labels", Taste),
        ("loose_contents", Elsewhere),
        ("mailbox_missing", Elsewhere),
        ("mailbox_sync", Elsewhere),
        ("meeting_answers", Counted),
        // The mail in Sent says it; one on its way is counted with the outbox.
        ("meeting_replies", Elsewhere),
        // Counted with the change it belongs to.
        ("meeting_takes", Elsewhere),
        ("meetings_by_mail", Elsewhere),
        ("message_arrivals", Elsewhere),
        ("message_attachments", Elsewhere),
        ("message_bodies", Elsewhere),
        ("message_categories", Elsewhere),
        ("message_changes", Counted),
        ("message_deletions", Counted),
        ("message_shadows", Elsewhere),
        ("message_sources", Elsewhere),
        ("message_sync", Elsewhere),
        ("message_refs", Elsewhere),
        ("messages", Elsewhere),
        ("missing_messages", Elsewhere),
        ("notice_mails", Taste),
        ("occurrences", Elsewhere),
        ("opened_messages", Elsewhere),
        // It is opened again.
        ("opened_texts", Elsewhere),
        ("outbox", Counted),
        ("parcel_ids", Taste),
        ("parcels", Counted),
        ("picture_senders", Taste),
        ("read_marks", Counted),
        ("recent_event_searches", Stays),
        ("recent_folders", Taste),
        ("recent_searches", Stays),
        ("recipients", Elsewhere),
        ("reminder_marks", Taste),
        ("rule_accounts", Taste),
        ("rule_mail", Elsewhere),
        ("rules", Counted),
        ("search_categories", Elsewhere),
        ("search_documents", Elsewhere),
        ("search_index", Elsewhere),
        ("search_prints", Elsewhere),
        ("search_queue", Elsewhere),
        ("sender_rules", Counted),
        ("sending_pace", Elsewhere),
        ("signature_choices", Taste),
        ("signatures", Stays),
        ("snoozed_folders", Elsewhere),
        ("snoozes", Counted),
        ("thread_ids", Elsewhere),
        ("work_times", Elsewhere),
    ];
    /// The rest: how far things are, and what "Undo" and "Try again" go by.
    const OURS: [(&str, Fate); 7] = [
        ("entries_to_remove", Stays),
        ("opened_text_rule", Stays),
        ("rule_marks", Taste),
        ("rule_steps", Taste),
        ("space_freed", Stays),
        ("step_changes", Taste),
        ("sync_passes", Stays),
    ];

    #[test]
    fn somebody_decided_about_every_table() {
        let connection = database();
        let mut there: Vec<String> = connection
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
                 AND name NOT LIKE 'search_index_%' AND name NOT LIKE 'event_index_%' AND name NOT LIKE 'contact_index_%' ORDER BY name",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        there.sort();
        let mut decided: Vec<&str> = TABLES.iter().chain(&OURS).map(|(name, _)| *name).collect();
        decided.sort_unstable();
        assert_eq!(
            there, decided,
            "decide what removing an account means for it"
        );

        let docs = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ARCHITECTURE.md");
        let docs = std::fs::read_to_string(docs).unwrap();
        for (name, _) in TABLES.iter().chain(&OURS) {
            let row = format!("`{name}`");
            let said = docs
                .lines()
                .any(|line| line.starts_with("| ") && line.contains(&row));
            assert!(said, "{name} is not in the table of ARCHITECTURE §9.2");
        }
    }

    #[test]
    fn what_stays_belongs_to_no_account() {
        let connection = database();
        for (name, fate) in TABLES.iter().chain(&OURS) {
            let hangs_on_one: bool = connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_list(?1) \
                     WHERE on_delete = 'CASCADE')",
                    [name],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(
                !(hangs_on_one && *fate == Stays),
                "{name} goes with an account"
            );
        }
    }

    #[tokio::test]
    async fn answers_on_their_way_and_replies_that_were_not_saved_are_changes() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().to_owned()).await.unwrap();
        let account = store
            .call(|connection, _| Ok(add_account(connection, 1).id))
            .await
            .unwrap();
        let other = store
            .call(|connection, _| Ok(add_account(connection, 2).id))
            .await
            .unwrap();
        let changes = async || store.not_on_server(account).await.unwrap().changes;
        let answer = PendingAnswer {
            account,
            event: "meeting".parse().unwrap(),
            message: MessageId::from_raw(1).unwrap(),
            answer: InvitationAnswer::Accepted,
            before: None,
            propose: None,
            comment: "See you there".to_owned(),
            due_at: Timestamp::from_unix_millis(1),
            asked_at: None,
        };
        store.put_answer(answer.clone()).await.unwrap();
        assert_eq!(changes().await, 1);
        // Sent, and nobody knows whether it arrived.
        let asked = PendingAnswer {
            asked_at: Some(Timestamp::from_unix_millis(2)),
            ..answer.clone()
        };
        store.put_answer(asked).await.unwrap();
        assert_eq!(changes().await, 1);

        let known = KeptReplies {
            known: Some(("{}".to_owned(), Timestamp::from_unix_millis(3))),
            unsaved: None,
            turned_off: Some("{}".to_owned()),
        };
        store.keep_replies(account, known.clone()).await.unwrap();
        assert_eq!(changes().await, 1, "the server has these");
        let unsaved = KeptReplies {
            unsaved: Some("{}".to_owned()),
            ..known
        };
        store.keep_replies(account, unsaved).await.unwrap();
        assert_eq!(changes().await, 2);
        store.drop_answer(account, answer.event).await.unwrap();
        assert_eq!(changes().await, 1);
        let nothing = store.not_on_server(other).await.unwrap();
        assert_eq!(nothing, NotOnServer::default());
    }

    #[test]
    fn a_snooze_counts_while_its_folder_is_read() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id.to_string();
        connection
            .execute_batch(&format!(
                "INSERT INTO folders (id, account_id, server_id, name, role, unread_count, \
                 total_count, is_hidden) \
                 VALUES (7, '{account}', 'z', 'Snoozed', 'regular', 0, 1, 0); \
                 INSERT INTO snoozed_folders VALUES ('{account}', 7); \
                 INSERT INTO snoozes (account_id, server_id, until) VALUES ('{account}', 'm', 5);"
            ))
            .unwrap();
        let count = |connection: &rusqlite::Connection| {
            snoozed(Db::new(connection, path()), &account).unwrap()
        };
        assert_eq!(count(&connection), 1, "nothing is read of it yet");
        connection
            .execute_batch(
                "INSERT INTO message_sync (folder_id, cursor_kind, cursor, pass, pass_open) \
                 VALUES (7, 'done', 'c', 1, 1);",
            )
            .unwrap();
        assert_eq!(count(&connection), 1, "read once more");
        connection
            .execute_batch("UPDATE message_sync SET pass_open = 0;")
            .unwrap();
        assert_eq!(count(&connection), 0, "it is not there any more");
        // Followed as a whole, the mailbox has the word, whatever is left of the folder's own.
        for (is_open, still_there) in [(1, 1), (0, 0)] {
            connection
                .execute_batch(&format!(
                    "INSERT OR REPLACE INTO mailbox_sync (account_id, cursor_kind, cursor, pass, pass_open) \
                     VALUES ('{account}', 'done', 'c', 1, {is_open});"
                ))
                .unwrap();
            assert_eq!(count(&connection), still_there);
        }
    }
}
