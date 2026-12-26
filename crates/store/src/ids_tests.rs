use my_mail_model::{
    CategoryName, DeltaCursor, DraftId, FailureReason, FlagChange, FolderRole, MailAction,
    References, RemoteMessage, Whereabouts,
};
use rusqlite::Connection;

use super::*;
use crate::actions::{self, act, delete_forever, queue, transaction};
use crate::folders::{FolderChange, FolderPage};
use crate::messages::{MessageChange, MessagePage};
use crate::testing::{add_account, add_folders, database, path, remote_folder, remote_message};
use crate::{Chosen, DraftAnswer, Work};

const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    trash: FolderId,
    work: FolderId,
}

fn id(text: &str) -> ServerId {
    text.parse().unwrap()
}

fn internet(text: &str) -> InternetId {
    InternetId::new(text).unwrap()
}

impl Bench {
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = [
            ("in", FolderRole::Inbox),
            ("bin", FolderRole::DeletedItems),
            ("work", FolderRole::Regular),
        ];
        let folders = folders.map(|(id, role)| remote_folder(id, role));
        let ids = add_folders(&mut connection, account, folders.into());
        Self {
            connection,
            account,
            inbox: ids[0],
            trash: ids[1],
            work: ids[2],
        }
    }

    /// A page of `folder` names message `server_id`; its number.
    fn named(&mut self, folder: FolderId, server_id: &str) -> i64 {
        self.page(folder, server_id, "m@example.com", 1);
        self.number(server_id).unwrap()
    }

    fn page(&mut self, folder: FolderId, server_id: &str, internet_id: &str, received_at: i64) {
        let message = remote_message(server_id, received_at);
        let page = MessagePage {
            changes: vec![MessageChange::UpsertNamed(
                message,
                Some(internet(internet_id)).into(),
            )],
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        messages::apply(&mut self.connection, path(), folder, page, NOW).unwrap();
    }

    /// A page of `folder` has all of `message`.
    fn whole(&mut self, folder: FolderId, message: RemoteMessage, name: Option<InternetId>) {
        let page = MessagePage {
            changes: vec![MessageChange::UpsertNamed(message, name.into())],
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        messages::apply(&mut self.connection, path(), folder, page, NOW).unwrap();
    }

    fn number(&self, server_id: &str) -> Option<i64> {
        let db = Db::new(&self.connection, path());
        overlay::find(db, &self.account.to_string(), server_id).unwrap()
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn rename(&mut self, old: &str, new: &str) -> Touched {
        let account = self.account.to_string();
        self.db(|db| {
            let mut touched = Touched::default();
            rename(db, &account, &id(old), &id(new), &mut touched)?;
            Ok(touched)
        })
    }

    fn act(&mut self, number: i64, action: &MailAction) -> actions::Acted {
        let chosen = Chosen::Messages(vec![MessageId::from_raw(number).unwrap()]);
        self.db(|db| act(db, &chosen, action, NOW))
    }

    fn sql(&self, sql: &str) {
        self.connection
            .execute_batch(&sql.replace("{account}", &self.account.to_string()))
            .unwrap();
    }

    fn texts(&self, sql: &str) -> Vec<String> {
        self.connection
            .prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn shown(&mut self, number: i64) -> actions::value::State {
        self.db(|db| overlay::shown(db, number)).unwrap()
    }
}

/// The columns that hold a message's id at the server.
const RENAMED: [(&str, &str); 11] = [
    ("draft_answers", "server_id"),
    ("draft_copies", "server_id"),
    ("draft_files", "origin_message"),
    ("drafts", "server_id"),
    ("mailbox_missing", "server_id"),
    ("message_deletions", "server_id"),
    ("messages", "server_id"),
    ("missing_messages", "server_id"),
    ("parcels", "copy_id"),
    ("snoozes", "server_id"),
    ("step_changes", "server_id"),
];

/// Those that hold the id of something else.
const OTHERS: [(&str, &str); 18] = [
    // An adapter's note of where a message was when its move began: it is about that place, so it stays as it was written.
    ("message_shadows", "begun"),
    ("agenda_events", "series_id"),
    // Of a folder.
    ("folder_changes", "server_parent"),
    ("parcels", "sent_folder"),
    // Of an event.
    ("meeting_answers", "event_id"),
    // Of an attachment, which goes with its message's.
    ("draft_files", "origin_attachment"),
    // In its `answers` there is a message's, which `writing::renamed` changes; the next test looks at it.
    ("drafts", "fields"),
    ("agenda_events", "server_id"),
    ("agenda_series", "server_id"),
    ("categories", "server_id"),
    ("confirmed_folders", "server_id"),
    // Attachments.
    ("draft_files", "server_id"),
    ("message_attachments", "server_id"),
    ("folders", "server_id"),
    ("folders", "parent_server_id"),
    // Folders, and a message as the server named it when it came in: it is looked for by its number and bytes too.
    ("imports", "target_folder"),
    ("import_folders", "server_id"),
    ("import_items", "remote_id"),
];

/// Every other column that can hold a text, but `account_id`: no server's id is in it. The steps and changes, which hold JSON, name folders
/// and messages by our own numbers.
const NO_IDS: [&str; 315] = [
    // Calendars: their ids are of the calendar's own server, and none of them names a mail, a folder or a conversation.
    "calendar_windows.cursor",
    "calendar_windows.rules",
    "calendar_windows.zone",
    "calendars.record",
    "calendars.remote_id",
    "change_kept.file",
    "change_kept.text",
    "event_drafts.fields",
    "event_files.stored",
    "event_left_out.key",
    "event_left_out.series",
    "event_texts.description",
    "event_texts.description_of",
    "event_texts.kept",
    "event_texts.kept_file",
    "event_texts.kept_with",
    "event_texts.print",
    "event_texts.record",
    "event_texts.uid",
    "events.counts",
    "events.key",
    "events.place",
    "events.remote_id",
    "events.series",
    "events.title",
    "handed_out.key",
    "handed_out.kind",
    "handed_out.name",
    "item_changes.call",
    "item_changes.kind",
    "item_changes.late_told",
    "item_changes.new_key",
    "item_changes.problem",
    "item_changes.state",
    "item_notices.what",
    "meeting_replies.about",
    "meeting_replies.occurrence",
    "meeting_replies.uid",
    "meeting_takes.about",
    "meeting_takes.fields",
    "meeting_takes.key",
    "meeting_takes.meeting",
    "meeting_takes.occurrence",
    "meeting_takes.state",
    "meeting_takes.uid",
    "meetings_by_mail.delegates",
    "meetings_by_mail.series",
    "meetings_by_mail.uid",
    "occurrences.key",
    "occurrences.place",
    "occurrences.title",
    "reminder_marks.key",
    // Contacts: theirs are of the address books' server.
    "change_kept.unseen",
    "change_own.fields",
    "change_own.file",
    "change_own.text",
    "item_changes.lost",
    "item_changes.seen",
    "contact_addresses.address",
    "contact_addresses.address_key",
    "contact_deletions.remote_id",
    "contact_group_says.member",
    "contact_groups.name",
    "contact_groups.name_key",
    "contact_groups.record",
    "contact_groups.remote_id",
    "contact_places.cursor",
    "contact_places.record",
    "contact_places.remote_id",
    "group_members_sought.now_id",
    "group_members_sought.remote_id",
    "contact_texts.kept",
    "contact_texts.kept_file",
    "contact_texts.print",
    "contact_texts.record",
    "contacts.address",
    "contacts.by_first",
    "contacts.by_last",
    "contacts.company",
    "contacts.job",
    "contacts.member_id",
    "contacts.name",
    "contacts.remote_id",
    "contacts.words",
    "account_addresses.address_key",
    "account_capabilities.sending",
    "account_capabilities.sent_copy",
    "account_capabilities.sync_scope",
    "account_capabilities.tags",
    "account_dav_declined.service",
    "account_dav_hosts.host",
    "account_dav_hosts.service",
    "account_dav_servers.address",
    "account_dav_servers.login",
    "account_dav_servers.origin",
    "account_dav_servers.service",
    "account_permissions.permission",
    "account_sending.copies_by_hand",
    "account_servers.incoming_encryption",
    "account_servers.incoming_host",
    "account_servers.incoming_login",
    "account_servers.incoming_pinned",
    "account_servers.origin",
    "account_servers.outgoing_encryption",
    "account_servers.outgoing_host",
    "account_servers.outgoing_login",
    "account_servers.outgoing_pinned",
    "accounts.access",
    "accounts.address",
    "accounts.display_name",
    "accounts.id",
    "accounts.identity",
    "accounts.kind",
    "accounts.object_id",
    "accounts.provider",
    "accounts.registration_client_id",
    "accounts.registration_tenant_id",
    "accounts.telling",
    "accounts.tenant_id",
    "action_steps.details",
    "action_steps.failed",
    "action_steps.kind",
    "action_steps.others",
    "action_steps.subject",
    "agenda_events.join_link",
    "agenda_events.location",
    "agenda_events.organiser",
    "agenda_events.people",
    "agenda_events.preview",
    "agenda_events.title",
    "agenda_events.uid",
    "agenda_events.web_link",
    "agenda_series.pattern",
    "automatic_replies.known",
    "automatic_replies.turned_off",
    "automatic_replies.unsaved",
    "categories.name",
    "categories.name_key",
    // A key's fingerprint, and the number of a part inside the message.
    "chosen_keys.key_name",
    "chosen_keys.part",
    "confirmed_folders.role",
    "contents.hash",
    "draft_answers.internet_id",
    "draft_answers.refs",
    "draft_copies.files",
    "draft_copies.internet_id",
    "draft_copies.remote",
    "draft_copies.state",
    "draft_files.content_id",
    "draft_files.hidden",
    "draft_files.media_type",
    "draft_files.name",
    "draft_files.origin_account",
    // Which of our keys opens it.
    "draft_files.sealed_for",
    "draft_files.sha256",
    "draft_files.stored",
    "drafts.body",
    "drafts.meeting",
    "drafts.protection",
    "drafts.purpose",
    // The text, encrypted.
    "drafts.sealed",
    "drafts.sealed_for",
    "drafts.seen",
    "drafts.server_key",
    "drafts.written",
    "export_files.name",
    "export_items.problem",
    "export_items.state",
    "export_losses.name",
    "export_losses.title",
    "export_losses.what",
    "export_shelves.name",
    "export_shelves.problem",
    "export_shelves.state",
    "exports.kind",
    "exports.place",
    "exports.reason",
    "exports.state",
    "folder_changes.server_name",
    "folder_changes.way",
    "folder_list_sync.cursor",
    "folder_list_sync.cursor_kind",
    // Names of entries in the keyring.
    "entries_to_remove.key",
    "entries_to_remove.provider",
    // With what the ids of a folder begin, not one of them.
    "folder_numberings.every",
    "folder_numberings.numbering",
    "folders.address",
    "folders.name",
    "folders.role",
    "import_folders.name",
    "import_folders.path",
    "import_folders.role",
    "import_folders.server_path",
    "import_folders.state",
    "import_items.message_id",
    "import_items.put_labels",
    "import_items.sha256",
    "import_items.state",
    "import_losses.name",
    "import_losses.what",
    "import_there.message_id",
    // Those of events and contacts, their calendars and address books are none of messages.
    "import_calls.does",
    "import_calls.kind",
    "import_losses.title",
    "import_made.kept",
    "import_made.kept_file",
    "import_made.remote_id",
    "import_made.state",
    "import_made.version",
    "import_shelves.kind",
    "import_shelves.name",
    "import_targets.kind",
    "import_targets.name",
    "import_targets.place",
    "import_targets.remote_id",
    "import_targets.state",
    "import_things.state",
    "imports.kind",
    "imports.name",
    "imports.new_name",
    "imports.reason",
    "imports.record",
    "imports.state",
    "loose_contents.hash",
    "labels.name_key",
    "mailbox_sync.cursor",
    "mailbox_sync.cursor_kind",
    "meeting_answers.comment",
    "message_attachments.content",
    "message_attachments.content_id",
    "message_attachments.file_name",
    "message_attachments.media_type",
    "message_attachments.name",
    "message_bodies.bcc",
    "message_bodies.content",
    "message_bodies.meeting",
    "message_bodies.reply_to",
    "message_bodies.web_link",
    "message_categories.name",
    "message_categories.name_key",
    "message_changes.value",
    // An adapter's note, which it reads for the message that has the id now.
    "message_deletions.begun",
    "message_deletions.internet_id",
    "message_deletions.was_way",
    "message_deletions.way",
    "message_refs.refs",
    "message_shadows.categories",
    // The hash of a content.
    "message_sources.content",
    "message_sync.cursor",
    "message_sync.cursor_kind",
    "messages.conversation_id",
    "messages.correspondent_key",
    "messages.from_address",
    "messages.from_name",
    "messages.internet_id",
    "messages.preview",
    "messages.sender_address",
    "messages.sender_name",
    "messages.subject",
    "messages.subject_key",
    "opened_messages.key_name",
    "opened_messages.subject",
    "opened_messages.subject_key",
    "opened_text_rule.state",
    "opened_texts.key_name",
    "opened_texts.text",
    "outbox.agreed_account",
    "outbox.agreed_files",
    "outbox.agreed_protection",
    "outbox.state",
    "parcel_ids.first_id",
    "parcel_ids.internet_id",
    "parcels.copy",
    "parcels.copy_file",
    "parcels.copy_sha256",
    "parcels.file",
    "parcels.files",
    "parcels.internet_id",
    "parcels.protection",
    "parcels.recipients",
    "parcels.refused",
    // Of Gmail and Microsoft, whose ids do not change.
    "parcels.remote",
    "parcels.sender",
    "parcels.sha256",
    "parcels.state",
    "picture_senders.address_key",
    "picture_senders.name",
    "recent_event_searches.text",
    "recent_searches.text",
    "recipients.address",
    "recipients.address_key",
    "recipients.name",
    // Of a message at Gmail or Microsoft, whose ids do not change; elsewhere of its Message-ID, time and size.
    "rule_marks.mark",
    // Ids of rules, and of folders at Gmail and Microsoft.
    "rules.before",
    "rules.name",
    "rules.problem",
    "rules.rule",
    "rules.said",
    "rules.server_id",
    "search_categories.name",
    "search_prints.print",
    "sender_rules.address",
    "sender_rules.address_key",
    "sender_rules.name",
    "signatures.html",
    "signatures.name",
    "snoozes.internet_id",
    "step_changes.became",
    "step_changes.details",
    "step_changes.failed",
    "step_changes.was",
    "step_changes.seen_way",
    // The ids messages carry themselves.
    "thread_ids.conversation_id",
    "thread_ids.internet_id",
    "work_times.zone",
];

#[test]
fn no_place_that_keeps_an_id_is_forgotten() {
    let bench = Bench::new();
    // Everything that can hold a text, whatever it is called: no name says for certain what is in a column.
    let there = bench.texts(
        "SELECT t.name || '.' || c.name FROM pragma_table_list AS t, pragma_table_info(t.name) AS c \
         WHERE t.schema = 'main' AND t.type = 'table' AND t.name NOT LIKE 'sqlite_%' \
         AND upper(c.type) NOT IN ('INTEGER', 'REAL') AND c.name <> 'account_id' ORDER BY 1",
    );
    let mut known: Vec<String> = RENAMED
        .iter()
        .chain(&OTHERS)
        .map(|(table, column)| format!("{table}.{column}"))
        .collect();
    known.extend(NO_IDS.iter().map(|&name| name.to_owned()));
    known.sort();
    let new: Vec<_> = there.iter().filter(|name| !known.contains(name)).collect();
    assert_eq!(
        new, [""; 0],
        "decide whether `ids.rs` has to rename what is new here"
    );
    assert_eq!(there, known, "named twice, or not there any more");
}

#[test]
fn a_new_id_is_written_everywhere_and_nobody_elses_is_touched() {
    let mut bench = Bench::new();
    let number = bench.named(bench.inbox, "old");
    let other = add_account(&mut bench.connection, 2).id.to_string();
    bench.act(number, &MailAction::Read(false));
    let step = bench.texts("SELECT CAST(id AS TEXT) FROM action_steps")[0].clone();
    bench.sql(&format!(
        "INSERT INTO snoozes (account_id, server_id, until) VALUES ('{{account}}', 'old', 7), ('{other}', 'old', 7);
         INSERT INTO message_deletions (account_id, server_id, shown_in, step_id) \
            VALUES ('{{account}}', 'old', 99, {step}), ('{other}', 'old', 99, {step});
         INSERT INTO missing_messages VALUES (1, 'old', 1, 1);
         INSERT INTO mailbox_missing VALUES ('{{account}}', 'old', 1, 1), ('{other}', 'old', 1, 1);
         INSERT INTO drafts (id, account_id, server_key, fields, body, revision, server_id, changed_at) VALUES \
            (1, '{{account}}', 'k1', '{{{{}}}}', '', 1, 'old', 1), (2, '{other}', 'k2', '{{{{}}}}', '', 1, 'old', 1), \
            (3, '{{account}}', 'k3', json_object('subject', 'S', 'answers', json_object('account', '{{account}}', \
                'message', {number}, 'server_id', 'old')), '', 1, NULL, 1), \
            (4, '{{account}}', 'k4', json_object('answers', json_object('account', '{other}', \
                'message', 77, 'server_id', 'old')), '', 1, NULL, 1), \
            (5, '{{account}}', 'k5', 'no json', '', 1, NULL, 1);
         INSERT INTO draft_files (draft_id, name, media_type, size, origin_account, origin_message, origin_attachment) \
            VALUES (1, 'a', '', 1, '{{account}}', 'old', 'x'), (1, 'b', '', 1, '{other}', 'old', 'x');
         INSERT INTO draft_answers VALUES (3, '{{account}}', {number}, 'old', NULL, ''), \
            (4, '{other}', 77, 'old', NULL, '');
         INSERT INTO parcels (position, version, account_id, files, protection, internet_id, written_at, \
            utc_offset_minutes, sender, recipients, file, size, sha256, is_8bit, is_international, copy_id, done_at) \
            SELECT 0, 1, id, '', 'none', id || '@example.com', 5, 0, 'me@example.com', '[]', id, 9, zeroblob(32), 0, 0, \
            'old', 7 FROM accounts;
         INSERT INTO draft_copies (draft_id, account_id, server_id, internet_id, size, revision, is_readable, state, asked_at) \
            SELECT 1, id, 'old', 'three@example.com', 9, 1, 1, 'there', 5 FROM accounts;"
    ).replace("{{}}", "{}"));
    // The deletion is of a folder nobody shows the message in, so it only waits.
    let touched = bench.rename("old", "new");
    assert!(
        touched
            .messages
            .contains(&MessageId::from_raw(number).unwrap())
    );
    assert_eq!(bench.number("new"), Some(number));
    for (table, column) in RENAMED {
        let left = bench.texts(&format!(
            "SELECT '{table}' FROM {table} WHERE {column} = 'old'"
        ));
        // Of the other account's: everything but its message, step and missing one, which it doesn't have.
        let others = usize::from(!matches!(
            table,
            "messages" | "step_changes" | "missing_messages"
        ));
        assert_eq!(left.len(), others, "{table}.{column}");
    }
    let answers = "SELECT json_extract(fields, '$.answers.server_id') FROM drafts WHERE id IN (3, 4) ORDER BY id";
    assert_eq!(bench.texts(answers), ["new", "old"]);
    assert_eq!(
        bench.texts("SELECT json_extract(fields, '$.subject') FROM drafts WHERE id = 3"),
        ["S"]
    );
    // Twice is once.
    bench.rename("old", "new");
    assert_eq!(bench.number("new"), Some(number));
}

#[test]
fn rows_of_drafts_of_this_computer_have_no_id_to_change() {
    let mut bench = Bench::new();
    let draft = ServerId::of_draft(DraftId::from_raw(1).unwrap());
    let number = bench.named(bench.inbox, draft.as_str());
    bench.rename(draft.as_str(), "new");
    assert_eq!(bench.number(draft.as_str()), Some(number));
    bench.rename("other", draft.as_str());
    assert_eq!(bench.number(draft.as_str()), Some(number));
}

/// The page was faster than the answer: the older number stays, the server's side is the page's, and of what the user did to either the
/// later holds.
#[test]
fn two_rows_become_one() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    bench.act(ours, &MailAction::Read(false));
    bench.act(ours, &MailAction::Flag(FlagChange::Set));
    let red = CategoryName::new("Red").unwrap();
    let blue = CategoryName::new("Blue").unwrap();
    let give = |add: &CategoryName| MailAction::Categories {
        add: vec![add.clone()],
        remove: vec![],
    };
    bench.act(ours, &give(&red));
    let theirs = bench.named(bench.work, "new");
    bench.act(theirs, &MailAction::Flag(FlagChange::Complete));
    bench.act(theirs, &give(&blue));
    bench.sql(&format!(
        "INSERT INTO snoozes (account_id, server_id, until) VALUES ('{{account}}', 'old', 9), ('{{account}}', 'new', 7);
         INSERT INTO meeting_answers (account_id, event_id, message_id, answer, comment, due_at) \
            VALUES ('{{account}}', 'e', {theirs}, 0, '', 1);
         INSERT INTO drafts (id, account_id, server_key, fields, body, revision, changed_at) VALUES \
            (1, '{{account}}', 'k', json_object('answers', json_object('account', '{{account}}', \
                'message', {theirs}, 'server_id', 'new')), '', 1, 1);
         INSERT INTO draft_answers VALUES (1, '{{account}}', {theirs}, 'new', NULL, '');"
    ));
    let touched = bench.rename("old", "new");
    let number = |raw| MessageId::from_raw(raw).unwrap();
    assert!(touched.messages.contains(&number(ours)));
    assert!(!touched.messages.contains(&number(theirs)));
    assert_eq!(touched.removed, [number(theirs)]);
    assert_eq!(bench.number("new"), Some(ours));
    assert_eq!(bench.number("old"), None);
    let shown = bench.shown(ours);
    assert_eq!(shown.folder, Some(bench.work.raw()));
    assert!(!shown.read, "only ours was changed");
    assert_eq!(shown.flag.status, 2, "the later word");
    assert_eq!(shown.categories, ["Red", "Blue"]);
    assert_eq!(
        bench.texts("SELECT CAST(until AS TEXT) FROM snoozes"),
        ["7"]
    );
    for sql in [
        "SELECT DISTINCT CAST(message_id AS TEXT) FROM step_changes",
        "SELECT CAST(message_id AS TEXT) FROM meeting_answers",
        "SELECT CAST(message_id AS TEXT) FROM draft_answers",
        "SELECT CAST(json_extract(fields, '$.answers.message') AS TEXT) FROM drafts",
    ] {
        assert_eq!(bench.texts(sql), [ours.to_string()], "{sql}");
    }
    // Everything the user did is still on its way, under the new id.
    let account = bench.account.to_string();
    let work = bench.db(|db| queue::next(db, &account, NOW)).unwrap();
    assert_eq!(work, Work::Ask(vec![id("new")]), "for its categories");
}

#[test]
fn of_two_rows_the_older_words_give_way_whichever_row_they_are_of() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    let theirs = bench.named(bench.work, "new");
    bench.act(theirs, &MailAction::Flag(FlagChange::Complete));
    bench.act(ours, &MailAction::Flag(FlagChange::Set));
    bench.rename("old", "new");
    assert_eq!(bench.shown(ours).flag.status, 1);
}

/// The later word is at the server already, and only the earlier one still waits: it must not be sent after it.
#[test]
fn an_earlier_word_that_still_waits_gives_way_to_a_later_one_that_was_done() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    let theirs = bench.named(bench.work, "new");
    let category = |add: &[&str], remove: &[&str]| {
        let names = |names: &[&str]| names.iter().filter_map(|n| CategoryName::new(n)).collect();
        MailAction::Categories {
            add: names(add),
            remove: names(remove),
        }
    };
    bench.act(ours, &category(&["Red", "Blue"], &[]));
    bench.act(ours, &MailAction::MoveTo(bench.trash));
    // Of the other row: given and taken again, and moved, all of it at the server.
    bench.act(theirs, &category(&["Red"], &[]));
    bench.act(theirs, &category(&[], &["Red"]));
    bench.act(theirs, &MailAction::MoveTo(bench.inbox));
    let inbox = bench.inbox;
    bench.page(inbox, "new", "m@example.com", 1);
    assert!(!bench.db(|db| overlay::is_changing(db, theirs)));
    bench.rename("old", "new");
    let shown = bench.shown(ours);
    assert_eq!(shown.folder, Some(inbox.raw()));
    assert_eq!(shown.categories, ["Blue"]);
}

/// One row was snoozed, the other moved, and the first snoozed again: the last word is that it sleeps, whichever of the two it was.
#[test]
fn a_mail_that_was_snoozed_again_sleeps_when_its_rows_become_one() {
    let later = |by: i64| Timestamp::from_unix_millis(NOW.unix_millis() + by);
    for is_old_snoozed in [false, true] {
        let mut bench = Bench::new();
        let (inbox, work, trash) = (bench.inbox, bench.work, bench.trash);
        let old = bench.named(if is_old_snoozed { inbox } else { work }, "old");
        let new = bench.named(if is_old_snoozed { work } else { inbox }, "new");
        let (snoozed, moved) = if is_old_snoozed {
            (old, new)
        } else {
            (new, old)
        };
        bench.act(snoozed, &MailAction::Snooze(later(1000)));
        bench.act(moved, &MailAction::MoveTo(trash));
        bench.act(snoozed, &MailAction::Snooze(later(2000)));
        bench.rename("old", "new");
        assert_eq!(bench.number("old"), None);
        let number = bench.number("new").unwrap();
        let until = bench.db(|db| snooze::time_of(db, number));
        assert_eq!(
            until,
            Some(later(2000)),
            "the old one was snoozed: {is_old_snoozed}"
        );
    }
}

/// One step changed both rows, which were selected together.
#[test]
fn a_step_that_changed_both_changed_one() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    let theirs = bench.named(bench.work, "new");
    let both = Chosen::Messages(
        [ours, theirs]
            .into_iter()
            .filter_map(MessageId::from_raw)
            .collect(),
    );
    bench.db(|db| act(db, &both, &MailAction::Read(false), NOW));
    bench.rename("old", "new");
    assert_eq!(
        bench.texts("SELECT CAST(message_id AS TEXT) FROM step_changes"),
        [ours.to_string()]
    );
    bench.db(|db| actions::undo(db, None));
    assert!(bench.shown(ours).read);
}

/// One step changed both rows, and the server answered for one of them only: what the other waits for is not lost.
#[test]
fn a_step_that_is_done_for_one_row_waits_on_for_the_other() {
    for answered in ["old", "new"] {
        let mut bench = Bench::new();
        let ours = bench.named(bench.inbox, "old");
        let theirs = bench.named(bench.work, "new");
        let both = [ours, theirs].into_iter().filter_map(MessageId::from_raw);
        let both = Chosen::Messages(both.collect());
        bench.db(|db| act(db, &both, &MailAction::Flag(FlagChange::Set), NOW));
        let account = bench.account.to_string();
        let Some(Work::Messages(work)) = bench.db(|db| queue::next(db, &account, NOW)) else {
            panic!("both are to be sent");
        };
        assert_eq!(work.len(), 2);
        let answer = |one: &crate::MessageWork| {
            if one.server_id.as_str() == answered {
                queue::Sent::Done
            } else {
                queue::Sent::Unknown
            }
        };
        let report: Vec<_> = work
            .into_iter()
            .map(|one| (one.clone(), vec![answer(&one)]))
            .collect();
        bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        bench.rename("old", "new");
        assert_eq!(bench.shown(ours).flag.status, 1, "{answered}");
        let waiting = "SELECT CAST(message_id AS TEXT) FROM message_changes";
        assert_eq!(bench.texts(waiting), [ours.to_string()], "{answered}");
    }
}

/// The page's row had left its folder again and waits to be asked for.
#[test]
fn a_row_nobody_knows_the_place_of_is_asked_for() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    let theirs = bench.named(bench.work, "new");
    bench.act(theirs, &MailAction::Read(false));
    bench.db(|db| overlay::left_its_folder(db, theirs));
    bench.rename("old", "new");
    assert!(!bench.shown(ours).read);
    let shadow = bench.db(|db| overlay::shadow(db, ours)).unwrap();
    assert!(shadow.unsure && shadow.state.folder.is_none());
}

/// Deleted for good while the move was on its way: the yes holds for the message under its new id, where the user saw it.
#[test]
fn a_deletion_follows_the_message() {
    for (into_bin, is_gone) in [(true, true), (false, false)] {
        let mut bench = Bench::new();
        let number = bench.named(bench.inbox, "old");
        bench.act(number, &MailAction::Delete);
        let account = bench.account.to_string();
        let Some(Work::Messages(work)) = bench.db(|db| queue::next(db, &account, NOW)) else {
            panic!("the move is to be sent");
        };
        let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        assert_eq!(bench.number("old"), None);
        // A page brings it under its new id before the answer comes.
        let folder = if into_bin { bench.trash } else { bench.work };
        bench.named(folder, "new");
        let report = [(work[0].clone(), vec![queue::Sent::Moved(id("new"))])];
        bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        assert_eq!(bench.number("new").is_none(), is_gone);
        let waiting = bench.texts("SELECT server_id FROM message_deletions");
        assert_eq!(waiting, vec!["new"; usize::from(is_gone)]);
        // A page that names it again brings it back no more.
        if is_gone {
            bench.page(folder, "new", "m@example.com", 1);
            assert_eq!(bench.number("new"), None);
        }
    }
}

#[test]
fn the_new_id_comes_with_the_answer_of_the_move() {
    let mut bench = Bench::new();
    let number = bench.named(bench.inbox, "old");
    bench.act(number, &MailAction::MoveTo(bench.work));
    let account = bench.account.to_string();
    let Some(Work::Messages(work)) = bench.db(|db| queue::next(db, &account, NOW)) else {
        panic!("the move is to be sent");
    };
    let report = [(work[0].clone(), vec![queue::Sent::Moved(id("new"))])];
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert_eq!(bench.number("new"), Some(number));
    // Undo is about the same message.
    bench.db(|db| actions::undo(db, None));
    let Some(Work::Messages(work)) = bench.db(|db| queue::next(db, &account, NOW)) else {
        panic!("the way back is to be sent");
    };
    assert_eq!(work[0].server_id, id("new"));
    // Its answer was lost, and it is found by its `Message-ID`.
    let found = queue::Answer::There(
        Box::new(remote_message("newer", 1)),
        Whereabouts::Folder(id("in")),
    );
    let of = bench.account;
    bench.db(|db| queue::learn(db, of, &id("new"), &found, NOW, &mut Touched::default()));
    assert_eq!(bench.number("newer"), Some(number));
    assert_eq!(bench.shown(number).folder, Some(bench.inbox.raw()));
    assert_eq!(bench.db(actions::steps::waiting), 0);
}

/// Anybody can write a mail with the `Message-ID` of another. What the user did to the one stays with it.
#[test]
fn a_message_id_alone_makes_no_two_mails_one() {
    let same = || (internet("m@example.com"), remote_message("new", 1));
    let mut cases = vec![same(), same(), same()];
    cases[0].1.received_at = Timestamp::from_unix_millis(2);
    cases[1].1.size = Some(1001);
    cases[2].1.size = None;
    for (index, (name, stranger)) in cases.into_iter().enumerate() {
        for (is_stored, is_moved) in [(false, false), (true, false), (true, true)] {
            let mut bench = Bench::new();
            let (inbox, work) = (bench.inbox, bench.work);
            let ours = bench.named(inbox, "old");
            bench.act(ours, &MailAction::MoveTo(bench.trash));
            bench.sql(
                "INSERT INTO snoozes (account_id, server_id, until) VALUES ('{account}', 'old', 9)",
            );
            let account = bench.account;
            let Some(Work::Messages(sent)) =
                bench.db(|db| queue::next(db, &account.to_string(), NOW))
            else {
                panic!("the move is to be sent");
            };
            if is_stored {
                bench.whole(work, stranger.clone(), Some(name.clone()));
            }
            let what = format!("{index}, stored: {is_stored}, moved: {is_moved}");
            if is_moved {
                let report = [(sent[0].clone(), vec![queue::Sent::Moved(id("new"))])];
                bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
            } else {
                let there = Whereabouts::Folder(id("work"));
                let found = queue::Answer::There(Box::new(stranger.clone()), there);
                bench.db(|db| {
                    queue::learn(
                        db,
                        account,
                        &id("old"),
                        &found,
                        NOW,
                        &mut Touched::default(),
                    )
                });
                let shadow = bench.db(|db| overlay::shadow(db, ours)).unwrap();
                assert!(shadow.unsure, "{what}");
                assert_eq!(shadow.state.folder, Some(inbox.raw()), "{what}");
                assert!(bench.db(|db| overlay::is_changing(db, ours)), "{what}");
                // It is asked for again, and not at once.
                let next = bench.db(|db| queue::next(db, &account.to_string(), NOW));
                assert_eq!(next, None, "{what}");
            }
            assert_eq!(bench.number("old"), Some(ours), "{what}");
            assert_eq!(bench.shown(ours).folder, Some(bench.trash.raw()), "{what}");
            assert_eq!(bench.texts("SELECT server_id FROM snoozes"), ["old"]);
            let theirs = bench.number("new");
            assert_eq!(theirs.is_some(), is_stored, "{what}");
            if let Some(theirs) = theirs {
                assert_eq!(bench.shown(theirs).folder, Some(work.raw()), "{what}");
                assert!(!bench.db(|db| overlay::is_changing(db, theirs)), "{what}");
            }
        }
    }
}

/// A copy that was there before cannot be where the message went.
#[test]
fn a_mail_that_was_there_first_is_another_one() {
    let mut bench = Bench::new();
    let copy = bench.named(bench.work, "copy");
    let ours = bench.named(bench.inbox, "old");
    bench.act(ours, &MailAction::Read(false));
    bench.rename("old", "copy");
    assert_eq!(bench.number("old"), Some(ours));
    assert_eq!(bench.number("copy"), Some(copy));
    assert!(bench.shown(copy).read);
}

/// Two pages said another `Message-ID`, or none.
#[test]
fn two_rows_with_other_names_stay_two() {
    for name in [None, Some(internet("other@example.com"))] {
        let mut bench = Bench::new();
        let ours = bench.named(bench.inbox, "old");
        bench.whole(bench.work, remote_message("new", 1), name);
        bench.rename("old", "new");
        assert_eq!(bench.number("old"), Some(ours));
        assert!(bench.number("new").is_some());
    }
}

/// Its message has no row any more, so the deletion says what it is about.
#[test]
fn a_yes_to_delete_one_mail_is_none_to_another() {
    let mut bench = Bench::new();
    let number = bench.named(bench.trash, "old");
    let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let trash = bench.trash;
    bench.page(trash, "new", "m@example.com", 2);
    bench.rename("old", "new");
    assert!(bench.number("new").is_some());
    assert_eq!(
        bench.texts("SELECT server_id FROM message_deletions"),
        ["old"]
    );
}

/// The server said that it left its folder, and nobody can say where it is: that ends, and the user hears of what was not done.
#[test]
fn a_mail_nobody_finds_is_not_asked_for_for_ever() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    bench.act(ours, &MailAction::Flag(FlagChange::Set));
    let account = bench.account;
    let ask = |bench: &mut Bench| {
        let touched = &mut Touched::default();
        bench.db(|db| queue::not_found(db, account, &id("old"), NOW, touched));
    };
    for _ in 0..9 {
        ask(&mut bench);
    }
    assert_eq!(
        bench.number("old"),
        Some(ours),
        "it is where it was, as far as is known"
    );
    bench.db(|db| overlay::left_its_folder(db, ours));
    for _ in 0..9 {
        ask(&mut bench);
        assert_eq!(bench.number("old"), Some(ours));
    }
    ask(&mut bench);
    assert_eq!(bench.number("old"), None);
    let told = bench.db(actions::steps::failures);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].reason, my_mail_model::FailureReason::NoAnswer);
    assert_eq!(bench.db(actions::steps::waiting), 0);
}

/// It is where it was, as far as is known, and nobody can say more: the change is given up and told, and the mail stays as the
/// server had it. The looks are further and further apart, and do not count as failures of the change.
#[test]
fn a_doubt_about_a_mail_that_did_not_move_ends_too() {
    let mut bench = Bench::new();
    let number = bench.named(bench.inbox, "old");
    bench.act(number, &MailAction::Flag(FlagChange::Set));
    let account = bench.account;
    let key = account.to_string();
    let sent = bench.db(|db| queue::next(db, &key, NOW));
    assert!(matches!(sent, Some(Work::Messages(_))));
    let mut now = NOW;
    let mut looks = 0;
    while let Some(work) = bench.db(|db| queue::next(db, &key, now)) {
        assert_eq!(work, Work::Ask(vec![id("old")]));
        assert_eq!(bench.shown(number).flag.status, 1);
        looks += 1;
        assert!(looks < 50, "it is asked about for ever");
        bench.db(|db| queue::not_found(db, account, &id("old"), now, &mut Touched::default()));
        assert_eq!(
            bench.db(|db| queue::next(db, &key, now)),
            None,
            "not at once"
        );
        // The next look, however far it is.
        if let [next] = bench
            .texts("SELECT CAST(retry_at AS TEXT) FROM message_shadows")
            .as_slice()
        {
            now = Timestamp::from_unix_millis(next.parse().unwrap());
        }
    }
    assert_eq!(looks, 10);
    let hours = (now.unix_millis() - NOW.unix_millis()) / 3_600_000;
    assert!((12..48).contains(&hours), "{hours}");
    assert_eq!(bench.shown(number).flag.status, 0);
    let told = bench.db(actions::steps::failures);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].reason, my_mail_model::FailureReason::NoAnswer);
    assert_eq!(
        bench.texts("SELECT CAST(message_id AS TEXT) FROM message_shadows"),
        [""; 0]
    );
}

/// A server that fails to say how a mail is has given no answer: that ends nothing, wherever the mail was last, and what the user did goes
/// through when it can say again.
#[test]
fn a_server_that_fails_to_say_ends_no_change() {
    for has_left in [false, true] {
        let mut bench = Bench::new();
        let number = bench.named(bench.inbox, "old");
        bench.act(number, &MailAction::Flag(FlagChange::Set));
        let (account, key) = (bench.account, bench.account.to_string());
        bench.db(|db| queue::next(db, &key, NOW));
        if has_left {
            bench.db(|db| overlay::left_its_folder(db, number));
        }
        let mut now = NOW;
        let mut looks = 0;
        while now.unix_millis() < NOW.unix_millis() + 24 * 3_600_000 {
            if let Some(work) = bench.db(|db| queue::next(db, &key, now)) {
                assert_eq!(work, Work::Ask(vec![id("old")]));
                looks += 1;
                bench.db(|db| queue::ask_later(db, account, &id("old"), now));
                assert_eq!(
                    bench.db(|db| queue::next(db, &key, now)),
                    None,
                    "not at once"
                );
            }
            now = Timestamp::from_unix_millis(now.unix_millis() + 60_000);
        }
        assert!(looks > 100, "{looks}");
        assert_eq!(bench.db(actions::steps::failures), []);
        assert_eq!(bench.shown(number).flag.status, 1);
        let there = queue::Answer::There(
            Box::new(remote_message("old", 1)),
            Whereabouts::Folder(id("in")),
        );
        bench.db(|db| {
            queue::learn(
                db,
                account,
                &id("old"),
                &there,
                now,
                &mut Touched::default(),
            )
        });
        let work = bench.db(|db| queue::next(db, &key, now));
        assert!(matches!(work, Some(Work::Messages(_))), "{work:?}");
    }
}

/// However often it was looked for: once the mail is found, its change is sent as if nothing had been.
#[test]
fn looking_for_a_mail_does_not_count_against_its_change() {
    let mut bench = Bench::new();
    let number = bench.named(bench.inbox, "old");
    bench.act(number, &MailAction::Flag(FlagChange::Set));
    let account = bench.account;
    let key = account.to_string();
    bench.db(|db| queue::next(db, &key, NOW));
    bench.db(|db| overlay::left_its_folder(db, number));
    for _ in 0..9 {
        bench.db(|db| queue::not_found(db, account, &id("old"), NOW, &mut Touched::default()));
    }
    let there = queue::Answer::There(
        Box::new(remote_message("old", 1)),
        Whereabouts::Folder(id("in")),
    );
    bench.db(|db| {
        queue::learn(
            db,
            account,
            &id("old"),
            &there,
            NOW,
            &mut Touched::default(),
        )
    });
    assert_eq!(bench.shown(number).flag.status, 1);
    let work = bench.db(|db| queue::next(db, &key, NOW));
    assert!(matches!(work, Some(Work::Messages(_))), "{work:?}");
}

/// What was sent for the page's row was not answered, so nobody knows how the message is.
#[test]
fn a_doubt_about_either_row_is_one_about_both() {
    let mut bench = Bench::new();
    let ours = bench.named(bench.inbox, "old");
    let theirs = bench.named(bench.work, "new");
    bench.act(theirs, &MailAction::Flag(FlagChange::Set));
    let account = bench.account.to_string();
    let sent = bench.db(|db| queue::next(db, &account, NOW));
    assert!(matches!(sent, Some(Work::Messages(_))));
    bench.rename("old", "new");
    let work = bench.db(|db| queue::next(db, &account, NOW));
    assert_eq!(work, Some(Work::Ask(vec![id("new")])));
    assert_eq!(bench.shown(ours).flag.status, 1);
}

/// A message that was moved is waited for in a page of its new folder, but not when one has named it already.
#[test]
fn what_a_page_named_before_the_answer_is_not_waited_for() {
    for page_first in [false, true] {
        let mut bench = Bench::new();
        let (work, account) = (bench.work, bench.account.to_string());
        let number = bench.named(bench.inbox, "old");
        bench.act(number, &MailAction::MoveTo(work));
        let Some(Work::Messages(sent)) = bench.db(|db| queue::next(db, &account, NOW)) else {
            panic!("the move is to be sent");
        };
        if page_first {
            bench.named(work, "new");
        }
        let report = [(sent[0].clone(), vec![queue::Sent::Moved(id("new"))])];
        bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        let waits = bench.texts("SELECT CAST(folder_id AS TEXT) FROM message_arrivals");
        let expected = if page_first {
            vec![]
        } else {
            vec![work.raw().to_string()]
        };
        assert_eq!(waits, expected);
        // A round that does not name it: only then it is asked for.
        let page = MessagePage {
            changes: vec![],
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        let applied = messages::apply(&mut bench.connection, path(), work, page, NOW).unwrap();
        assert_eq!(applied.asks, !page_first);
    }
}

#[test]
fn of_two_drafts_of_one_message_one_is_a_draft_of_its_own() {
    for (going, parted) in [(None, 1), (Some(1), 2), (Some(2), 1)] {
        let mut bench = Bench::new();
        bench.sql(
            "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, server_id, changed_at) VALUES \
             (1, '{account}', 'k1', '{}', 'one', 1, 'old', 1), (2, '{account}', 'k2', '{}', 'two', 1, 'new', 1);",
        );
        if let Some(draft) = going {
            bench.sql(&format!(
                "INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at) \
                 VALUES ({draft}, 'queued', 0, 0, 0, 1)"
            ));
        }
        bench.rename("old", "new");
        let left =
            bench.texts("SELECT id || body || coalesce(server_id, '') FROM drafts ORDER BY id");
        let expected = if parted == 1 {
            ["1one", "2twonew"]
        } else {
            ["1onenew", "2two"]
        };
        assert_eq!(left, expected, "{going:?}");
        let key = bench.texts(&format!(
            "SELECT server_key FROM drafts WHERE id = {parted}"
        ));
        assert_eq!(key[0].len(), 32);
    }
}

fn renumbered(server_id: &str, internet_id: &str, received_at: i64) -> Renumbered {
    Renumbered {
        server_id: id(server_id),
        internet_id: internet(internet_id),
        received_at: Timestamp::from_unix_millis(received_at),
        size: 1000,
    }
}

#[test]
fn a_folder_numbered_anew_is_found_again() {
    let mut bench = Bench::new();
    let folder = bench.inbox;
    for (server_id, internet_id, received_at) in [
        ("in.1.1", "a@x", 1),
        ("in.1.2", "twice@x", 2),
        ("in.1.3", "twice@x", 2),
        ("in.1.4", "date@x", 4),
        ("in.1.5", "size@x", 5),
        ("in.1.6", "snoozed@x", 6),
        ("in.1.7", "both@x", 7),
        ("in.2.8", "done@x", 8),
    ] {
        bench.page(folder, server_id, internet_id, received_at);
    }
    bench.page(bench.work, "work.1.1", "elsewhere@x", 9);
    let number = bench.number("in.1.1");
    let snoozed = bench.number("in.1.6").unwrap();
    bench.db(|db| snooze::write(db, snoozed, None, Some(99)));
    let mut size = renumbered("in.2.5", "size@x", 5);
    size.size = 1001;
    let found = [
        renumbered("in.2.1", "a@x", 1),
        renumbered("in.2.2", "twice@x", 2),
        renumbered("in.2.4", "date@x", 40),
        size,
        renumbered("in.2.6", "snoozed@x", 6),
        renumbered("in.2.70", "both@x", 7),
        renumbered("in.2.71", "both@x", 7),
        renumbered("in.2.9", "done@x", 8),
        renumbered("in.2.10", "elsewhere@x", 9),
        renumbered("in.2.11", "unknown@x", 9),
    ];
    let again = |bench: &mut Bench| {
        bench.db(|db| match_renumbered(db, folder, "in.2.", &found, &mut Touched::default()));
        bench.texts("SELECT server_id FROM messages ORDER BY 1")
    };
    let expected = [
        "in.1.2", "in.1.3", "in.1.4", "in.1.5", "in.1.7", "in.2.1", "in.2.6", "in.2.8", "work.1.1",
    ];
    assert_eq!(again(&mut bench), expected);
    assert_eq!(bench.number("in.2.1"), number);
    // Once more changes nothing.
    assert_eq!(again(&mut bench), expected);
    let nowhere = FolderId::from_raw(999).unwrap();
    let error = transaction(&mut bench.connection, path(), |db| {
        match_renumbered(db, nowhere, "x", &[], &mut Touched::default())
    });
    assert!(matches!(error, Err(StoreError::FolderNotFound { .. })));
}

/// The folder of snoozed mail is numbered anew, and at the end of the pass the server fails to give some of it: they have their times once they
/// come, also when it has passed by then.
#[test]
fn a_snooze_waits_for_a_mail_the_server_fails_to_give() {
    for is_overdue in [false, true] {
        let mut bench = Bench::new();
        let folder = bench.work;
        bench.sql(&format!(
            "INSERT INTO snoozed_folders VALUES ('{{account}}', {})",
            folder.raw()
        ));
        let at = |time: i64| Timestamp::from_unix_millis(NOW.unix_millis() + time);
        for (server_id, name, time) in [
            ("w.1.1", Some("a@x"), 10),
            ("w.1.2", None, 20),
            ("w.1.3", Some("twice@x"), 30),
            ("w.1.4", Some("twice@x"), 40),
        ] {
            let received_at = if name == Some("twice@x") { 3 } else { time };
            bench.whole(
                folder,
                remote_message(server_id, received_at),
                name.map(internet),
            );
            let number = bench.number(server_id).unwrap();
            let until = Some(at(time).unix_millis());
            bench.db(|db| snooze::write(db, number, until, until));
        }
        messages::restart_sync(&mut bench.connection, path(), folder).unwrap();
        let named = |server_id: &str, name: Option<&str>, received_at: i64| {
            let message = remote_message(server_id, received_at);
            MessageChange::UpsertNamed(message, name.map(internet).into())
        };
        let missing = |server_id: &str| MessageChange::Missing {
            server_id: id(server_id),
            retry_at: NOW,
        };
        let page = |bench: &mut Bench, changes: Vec<MessageChange>| {
            let page = MessagePage {
                changes,
                cursor: DeltaCursor::Done("link".parse().unwrap()),
            };
            messages::apply(&mut bench.connection, path(), folder, page, NOW).unwrap();
        };
        page(
            &mut bench,
            vec![
                missing("w.2.1"),
                missing("w.2.2"),
                named("w.2.3", Some("twice@x"), 3),
                missing("w.2.4"),
            ],
        );
        assert_eq!(bench.number("w.1.1"), None);
        if is_overdue {
            assert_eq!(bench.db(|db| snooze::wake(db, at(50))).messages.len(), 1);
        }
        page(
            &mut bench,
            vec![
                named("w.2.1", Some("a@x"), 10),
                named("w.2.2", None, 20),
                named("w.2.4", Some("twice@x"), 3),
                named("w.2.5", Some("stranger@x"), 10),
            ],
        );
        let times = bench.texts(
            "SELECT s.server_id || ' ' || (until - 1000000) FROM snoozes AS s \
             JOIN messages AS m USING (account_id, server_id) ORDER BY 1",
        );
        let expected = ["w.2.1 10", "w.2.2 20", "w.2.3 30", "w.2.4 40"];
        let expected: Vec<_> = expected
            .into_iter()
            // That one was here, and came back already.
            .filter(|time| !is_overdue || *time != "w.2.3 30")
            .collect();
        assert_eq!(times, expected, "{is_overdue}");
        let woken = bench.db(|db| snooze::wake(db, at(50))).messages.len();
        assert_eq!(woken, expected.len());
    }
}

/// A folder of snoozed mail is numbered anew, and not every one can be found again. The time of each holds for all it can be, the
/// earliest first: too early is better than never.
#[test]
fn a_snooze_outlives_a_numbering_in_which_its_mail_is_not_found() {
    for wakes_before in [false, true] {
        let mut bench = Bench::new();
        let folder = bench.work;
        bench.sql(&format!(
            "INSERT INTO snoozed_folders VALUES ('{{account}}', {})",
            folder.raw()
        ));
        let until = |time: i64| Some(NOW.unix_millis() + time);
        for (server_id, name, received_at, time) in [
            ("w.1.1", Some("twice@x"), 1, until(20)),
            ("w.1.2", Some("twice@x"), 1, until(10)),
            ("w.1.3", Some("date@x"), 3, until(30)),
            ("w.1.4", None, 4, until(40)),
            ("w.1.5", Some("gone@x"), 5, until(50)),
            ("w.1.6", Some("elsewhere@x"), 6, None),
        ] {
            bench.whole(
                folder,
                remote_message(server_id, received_at),
                name.map(internet),
            );
            let number = bench.number(server_id).unwrap();
            bench.db(|db| snooze::write(db, number, time, time));
        }
        messages::restart_sync(&mut bench.connection, path(), folder).unwrap();
        let found = [
            renumbered("w.2.1", "twice@x", 1),
            renumbered("w.2.2", "twice@x", 1),
            renumbered("w.2.3", "date@x", 33),
        ];
        bench.db(|db| match_renumbered(db, folder, "w.2.", &found, &mut Touched::default()));
        let wake = |bench: &mut Bench, time: i64| {
            let at = Timestamp::from_unix_millis(NOW.unix_millis() + time);
            bench.db(|db| snooze::wake(db, at))
        };
        if wakes_before {
            // Their time comes in the middle of it: they are shown, and cannot be moved under a number that is no more.
            assert_eq!(wake(&mut bench, 45).messages.len(), 4);
        }
        let names = [
            ("w.2.1", Some("twice@x"), 1),
            ("w.2.2", Some("twice@x"), 1),
            ("w.2.3", Some("date@x"), 33),
            ("w.2.4", None, 4),
            ("w.2.6", Some("elsewhere@x"), 6),
            ("w.2.7", Some("stranger@x"), 7),
        ];
        let changes = names.map(|(server_id, name, received_at)| {
            let message = remote_message(server_id, received_at);
            MessageChange::UpsertNamed(message, name.map(internet).into())
        });
        let page = MessagePage {
            changes: changes.into(),
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        messages::apply(&mut bench.connection, path(), folder, page, NOW).unwrap();
        let times = bench.texts(
            "SELECT s.server_id || ' ' || (until - 1000000) FROM snoozes AS s \
             JOIN messages AS m USING (account_id, server_id) ORDER BY 1",
        );
        let expected = ["w.2.1 10", "w.2.2 10", "w.2.3 30", "w.2.4 40"];
        assert_eq!(times, expected, "{wakes_before}");
        let woken = wake(&mut bench, 45).messages.len();
        assert_eq!(woken, 4);
        for server_id in ["w.2.1", "w.2.2", "w.2.3", "w.2.4"] {
            let number = bench.number(server_id).unwrap();
            assert_eq!(bench.shown(number).folder, Some(bench.inbox.raw()));
        }
        // These were never snoozed here.
        for server_id in ["w.2.6", "w.2.7"] {
            let number = bench.number(server_id).unwrap();
            assert_eq!(bench.shown(number).folder, Some(folder.raw()));
        }
    }
}

#[test]
fn a_deletion_is_found_again_only_when_it_is_the_same_mail() {
    for (received_at, now_waits_for) in [(3, "bin.2.1"), (4, "bin.1.1")] {
        let mut bench = Bench::new();
        let trash = bench.trash;
        bench.page(trash, "bin.1.1", "a@x", 3);
        let number = bench.number("bin.1.1").unwrap();
        let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        let found = [renumbered("bin.2.1", "a@x", received_at)];
        bench.db(|db| match_renumbered(db, trash, "bin.2.", &found, &mut Touched::default()));
        assert_eq!(
            bench.texts("SELECT server_id FROM message_deletions"),
            [now_waits_for]
        );
    }
}

/// The mail nobody finds again: its deletion ends with the search, once, and only one with an id of this folder's older numberings.
#[test]
fn a_deletion_with_an_id_that_is_no_more_ends_and_is_told() {
    let mut bench = Bench::new();
    let (trash, work) = (bench.trash, bench.work);
    for (folder, server_id) in [
        (trash, "bin.1.1"),
        (trash, "bin.2.7"),
        (trash, "binder.1.1"),
        (work, "work.1.1"),
    ] {
        bench.page(folder, server_id, &format!("{server_id}@x"), 3);
        let number = bench.number(server_id).unwrap();
        let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
    }
    let mut touched = Touched::default();
    bench.db(|db| numbered_anew(db, trash, "bin.", "bin.2.", &mut touched));
    assert!(touched.accounts.contains(&bench.account));
    let waiting = "SELECT server_id FROM message_deletions ORDER BY 1";
    assert_eq!(bench.texts(waiting), ["bin.2.7", "binder.1.1", "work.1.1"]);
    let failures = bench.db(actions::steps::failures);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].reason, FailureReason::MovedElsewhere);
    // Once more there is nothing to end, and nothing to tell.
    let mut touched = Touched::default();
    bench.db(|db| numbered_anew(db, trash, "bin.", "bin.2.", &mut touched));
    assert!(touched.is_empty());
    assert_eq!(bench.db(actions::steps::failures).len(), 0);
    let nowhere = FolderId::from_raw(999).unwrap();
    let error = transaction(&mut bench.connection, path(), |db| {
        numbered_anew(db, nowhere, "x", "x", &mut Touched::default())
    });
    assert!(matches!(error, Err(StoreError::FolderNotFound { .. })));
}

/// A mail whose move nobody heard of is here under its old id when its folder is numbered anew and looked through, and is deleted for good only then.
/// The server can't say where such an id is, and that ends it; one it may still say something of waits on.
#[test]
fn a_deletion_after_the_search_ends_when_its_id_is_no_more() {
    let mut bench = Bench::new();
    let (account, work) = (bench.account, bench.work);
    for server_id in ["work.1.1", "work.2.1", "workshop.1.1"] {
        bench.page(work, server_id, &format!("{server_id}@x"), 3);
    }
    bench.db(|db| numbered_anew(db, work, "work.", "work.2.", &mut Touched::default()));
    let mut told: Vec<FailureReason> = Vec::new();
    for server_id in ["work.1.1", "work.2.1", "workshop.1.1"] {
        let number = bench.number(server_id).unwrap();
        let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        let id = server_id.parse().unwrap();
        let answer = queue::DeletionResult::Failing(None);
        bench.db(|db| {
            let touched = &mut Touched::default();
            queue::deleted(db, account, &id, &answer, NOW, touched)
        });
        let failures = bench.db(actions::steps::failures);
        told.extend(failures.iter().map(|failure| failure.reason));
    }
    assert_eq!(told, [FailureReason::MovedElsewhere]);
    let waiting = "SELECT server_id FROM message_deletions ORDER BY 1";
    assert_eq!(bench.texts(waiting), ["work.2.1", "workshop.1.1"]);
}

/// Two accounts can have folders of the same name: only what waits in this one ends.
#[test]
fn numbers_of_another_account_are_not_looked_at() {
    let mut bench = Bench::new();
    let (trash, other) = (bench.trash, add_account(&mut bench.connection, 2).id);
    let folders = vec![remote_folder("bin", FolderRole::DeletedItems)];
    let theirs = add_folders(&mut bench.connection, other, folders)[0];
    bench.page(trash, "bin.1.1", "a@x", 3);
    bench.page(theirs, "bin.1.1", "b@x", 3);
    for account in [bench.account, other] {
        let key = account.to_string();
        let number = bench.db(|db| overlay::find(db, &key, "bin.1.1")).unwrap();
        let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
    }
    bench.db(|db| numbered_anew(db, trash, "bin.", "bin.2.", &mut Touched::default()));
    let whose = "SELECT account_id FROM message_deletions";
    assert_eq!(bench.texts(whose), [other.to_string()]);
}

/// An id says nothing in another account, and the numbering that counts is the last one.
#[test]
fn an_older_numbering_is_one_of_this_account_and_not_the_last() {
    let mut bench = Bench::new();
    let (account, work) = (bench.account.to_string(), bench.work);
    let is_older = |bench: &mut Bench, account: &str, id: &str| {
        bench.db(|db| is_of_an_older_numbering(db, account, id))
    };
    assert!(!is_older(&mut bench, &account, "work.1.1"));
    for (numbering, first, second) in [("work.2.", true, false), ("work.3.", true, true)] {
        bench.db(|db| numbered_anew(db, work, "work.", numbering, &mut Touched::default()));
        assert_eq!(is_older(&mut bench, &account, "work.1.1"), first);
        assert_eq!(is_older(&mut bench, &account, "work.2.1"), second);
        assert!(!is_older(&mut bench, "another", "work.1.1"));
    }
}

/// The folder was numbered anew again since it was looked through, and a page brought a mail under that number already: the next look finds it.
/// A server that counts downwards has no such order, and there nothing may wait for ever.
#[test]
fn a_later_numbering_is_not_an_older_one() {
    let mut bench = Bench::new();
    let (account, work) = (bench.account.to_string(), bench.work);
    for (numbering, ids) in [
        ("work.9.", [("work.8.1", true), ("work.10.1", false)]),
        ("work.10.", [("work.9.1", true), ("work.11.1", false)]),
        ("work.4.", [("work.10.1", true), ("work.3.1", true)]),
        ("work.5.", [("work.4.1", true), ("work.6.1", true)]),
    ] {
        bench.db(|db| numbered_anew(db, work, "work.", numbering, &mut Touched::default()));
        for (id, is_older) in ids {
            let found = bench.db(|db| is_of_an_older_numbering(db, &account, id));
            assert_eq!(found, is_older, "{id} after {numbering}");
        }
    }
}

#[test]
fn a_folder_has_ids_while_a_mail_of_it_is_here_or_waits_to_be_deleted() {
    let mut bench = Bench::new();
    let (inbox, trash) = (bench.inbox, bench.trash);
    let has = |bench: &mut Bench, folder| bench.db(|db| has_ids_of(db, folder));
    assert!(!has(&mut bench, trash));
    bench.page(trash, "bin.1.1", "a@x", 3);
    assert!(has(&mut bench, trash) && !has(&mut bench, inbox));
    let number = bench.number("bin.1.1").unwrap();
    let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    assert_eq!(bench.texts("SELECT server_id FROM messages").len(), 0);
    assert!(has(&mut bench, trash) && !has(&mut bench, inbox));
    // Nobody knows where the server had it: any folder's id can be the one it waits under.
    bench.sql("UPDATE message_deletions SET was_in = NULL");
    assert!(has(&mut bench, inbox));
}

#[test]
fn folders_have_addresses_that_change() {
    let mut bench = Bench::new();
    let account = bench.account;
    let addresses = |bench: &Bench| {
        bench.texts(
            "SELECT server_id || '=' || address FROM folders WHERE address IS NOT NULL ORDER BY 1",
        )
    };
    let page = |bench: &mut Bench, changes: Vec<FolderChange>| {
        let page = FolderPage {
            changes,
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        folders::apply(&mut bench.connection, path(), account, page, NOW).unwrap();
    };
    let at = |server_id: &str, address: &str| {
        let folder = remote_folder(server_id, FolderRole::Regular);
        FolderChange::UpsertAt(folder, address.to_owned())
    };
    page(&mut bench, vec![at("work", "Work"), at("play", "Play")]);
    assert_eq!(addresses(&bench), ["play=Play", "work=Work"]);
    // Two that change places, and a round that doesn't say.
    page(&mut bench, vec![at("work", "Play"), at("play", "Work")]);
    assert_eq!(addresses(&bench), ["play=Work", "work=Play"]);
    let silent = FolderChange::Upsert(remote_folder("work", FolderRole::Regular));
    page(&mut bench, vec![silent]);
    assert_eq!(addresses(&bench), ["play=Work", "work=Play"]);
}

#[tokio::test]
async fn the_store_hands_out_what_it_keeps() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (account, folder) = store
        .call(|connection, _| {
            let account = add_account(connection, 1).id;
            let folders = vec![remote_folder("in", FolderRole::Inbox)];
            Ok((account, add_folders(connection, account, folders)[0]))
        })
        .await
        .unwrap();
    let named = |server_id: &str, internet_id: Option<&str>| {
        MessageChange::UpsertNamed(
            remote_message(server_id, 1),
            internet_id.map(internet).into(),
        )
    };
    let page = MessagePage {
        changes: vec![named("in.1.1", Some("a@x")), named("in.1.2", None)],
        cursor: DeltaCursor::Done("link".parse().unwrap()),
    };
    store.apply_message_page(folder, page).await.unwrap();
    let ids = ["in.1.1", "in.1.2", "in.1.3"].map(id);
    let known = store.internet_ids(account, ids.to_vec()).await.unwrap();
    assert_eq!(known, HashMap::from([(id("in.1.1"), internet("a@x"))]));
    let facts = store.mail_facts(account, ids.to_vec()).await.unwrap();
    let expected = MailFacts {
        internet_id: internet("a@x"),
        received_at: Timestamp::from_unix_millis(1),
        size: 1000,
    };
    assert_eq!(facts, HashMap::from([(id("in.1.1"), expected)]));
    let nobody = store.not_found(account, id("in.1.3"), NOW).await.unwrap();
    assert!(nobody.is_empty());
    // A page that doesn't say it takes nothing away.
    let page = MessagePage {
        changes: vec![named("in.1.1", None)],
        cursor: DeltaCursor::Done("link".parse().unwrap()),
    };
    store.apply_message_page(folder, page).await.unwrap();
    let touched = store
        .match_renumbered(
            folder,
            "in.2.".to_owned(),
            vec![renumbered("in.2.1", "a@x", 1)],
        )
        .await
        .unwrap();
    assert_eq!(touched.messages.len(), 1);
    store
        .rename_messages(account, vec![(id("in.1.2"), id("in.2.2"))])
        .await
        .unwrap();
    let known = store
        .internet_ids(account, vec![id("in.2.1")])
        .await
        .unwrap();
    assert_eq!(known.len(), 1);
    assert!(store.folder_addresses(account).await.unwrap().is_empty());
    store
        .set_folder_addresses(account, vec![(id("in"), "INBOX".to_owned())])
        .await
        .unwrap();
    let addresses = store.folder_addresses(account).await.unwrap();
    assert_eq!(addresses[&id("in")], "INBOX");
}

#[tokio::test]
async fn a_draft_keeps_what_it_answers() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store
        .call(|connection, _| Ok(add_account(connection, 1).id))
        .await
        .unwrap();
    let draft = store
        .add_draft(crate::NewDraft {
            account,
            key: "k".to_owned(),
            fields: "{}".to_owned(),
            body: String::new(),
            server: None,
        })
        .await
        .unwrap();
    assert_eq!(store.draft_answer(draft).await.unwrap(), None);
    let answer = |internet_id: Option<&str>| DraftAnswer {
        account,
        message: MessageId::from_raw(5).unwrap(),
        server_id: id("old"),
        internet_id: internet_id.map(internet),
        references: References::new("<a@x> <b@x>"),
    };
    for wanted in [answer(None), answer(Some("m@x"))] {
        store
            .set_draft_answer(draft, Some(wanted.clone()))
            .await
            .unwrap();
        assert_eq!(store.draft_answer(draft).await.unwrap(), Some(wanted));
    }
    // It is not stored here any more, and has another id all the same.
    store
        .rename_messages(account, vec![(id("old"), id("new"))])
        .await
        .unwrap();
    let now = store.draft_answer(draft).await.unwrap().unwrap();
    assert_eq!(now.server_id, id("new"));
    for (column, value) in [
        ("account_id", "'x'"),
        ("message_id", "0"),
        ("server_id", "'a b'"),
        ("internet_id", "'a b'"),
    ] {
        store
            .set_draft_answer(draft, Some(now.clone()))
            .await
            .unwrap();
        store
            .call(move |connection, _| {
                connection
                    .execute_batch(&format!(
                        "PRAGMA ignore_check_constraints = ON; UPDATE draft_answers SET {column} = {value}; \
                         PRAGMA ignore_check_constraints = OFF;"
                    ))
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        let error = store.draft_answer(draft).await.unwrap_err();
        assert!(
            matches!(error, StoreError::InvalidRow { table: "draft_answers", column: c, .. } if c == column),
            "{error:?}"
        );
    }
    store.set_draft_answer(draft, None).await.unwrap();
    assert_eq!(store.draft_answer(draft).await.unwrap(), None);
    // For a draft that is gone nothing is noted, and that is no error.
    let gone = DraftId::from_raw(99).unwrap();
    store.set_draft_answer(gone, Some(now)).await.unwrap();
    assert_eq!(store.draft_answer(gone).await.unwrap(), None);
}
