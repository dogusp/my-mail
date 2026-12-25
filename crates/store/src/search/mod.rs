//! Search over what is stored: keeping the index of `my-mail-search` true to the messages
//! ([`fill`]), searching it beside everything else ([`reader`], [`find`]), and the searches the user
//! made before ([`recent`]).
//!
//! What is gone or moved, read or flagged is right in the same transaction: a message that is deleted
//! takes its place in the index with it, and the rest are conditions on `messages`. New words are not
//! indexed by whoever writes a message: triggers note the message in `search_queue`, in the
//! transaction of the change, and [`Store::index_waiting`](crate::Store::index_waiting) works that off
//! in small pieces. So a sync does not wait for the index, nothing is forgotten in a crash, and mail
//! from before there was an index gets into it the same way.

pub(crate) mod fill;
mod find;
pub(crate) mod reader;
mod recent;
mod weigh;

pub(crate) use fill::problem;
pub use find::{
    FolderOfResults, FoundMessage, FoundPerson, MAX_FOUND, MailQuery, SNIPPET_CHARS, SearchOrder,
};
pub use recent::{MAX_RECENT, Searched};

/// The tables of the index and what keeps them, for the migrations after `my_mail_search::SCHEMA`.
///
/// `news` counts what happened to a message since it was noted, so that what happens while it is being
/// indexed is not lost. `search_prints` has a hash of what was indexed: most news of a message (it was
/// read, its recipients were written again) change nothing in it.
///
/// A message that is deleted deletes its recipients, categories and body too, after itself: the
/// triggers look for it in `messages` and then find nothing to note.
pub(crate) const KEEPING: &str = "
    CREATE TABLE search_queue (
        message_id  INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        received_at INTEGER NOT NULL,
        news        INTEGER NOT NULL DEFAULT 1
    ) STRICT;
    CREATE INDEX search_queue_by_time ON search_queue (received_at, message_id);
    CREATE TABLE search_prints (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        print      BLOB    NOT NULL CHECK (length(print) = 32)
    ) STRICT;
    CREATE TABLE recent_searches (
        text    TEXT    NOT NULL PRIMARY KEY CHECK (text <> ''),
        used_at INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
    INSERT INTO search_queue (message_id, received_at) SELECT id, received_at FROM messages;

    CREATE TRIGGER messages_search_added AFTER INSERT ON messages BEGIN
        INSERT INTO search_queue (message_id, received_at) VALUES (new.id, new.received_at)
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER messages_search_changed
        AFTER UPDATE OF subject, from_name, from_address, sender_name, sender_address, received_at,
            arrived_at ON messages
        WHEN new.subject IS NOT old.subject OR new.from_name IS NOT old.from_name
            OR new.from_address IS NOT old.from_address OR new.sender_name IS NOT old.sender_name
            OR new.sender_address IS NOT old.sender_address
            OR coalesce(new.arrived_at, new.received_at)
                IS NOT coalesce(old.arrived_at, old.received_at)
    BEGIN
        INSERT INTO search_queue (message_id, received_at) VALUES (new.id, new.received_at)
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER recipients_search_added AFTER INSERT ON recipients BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = new.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER recipients_search_gone AFTER DELETE ON recipients BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = old.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER categories_search_added AFTER INSERT ON message_categories BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = new.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER categories_search_gone AFTER DELETE ON message_categories BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = old.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    -- The attachments are written with the body, in its transaction.
    CREATE TRIGGER bodies_search_added AFTER INSERT ON message_bodies BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = new.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER bodies_search_gone AFTER DELETE ON message_bodies BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = old.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
";

/// The index anew with the first three letters of words (`my_mail_search::three_letters!`): every message is indexed again, the newest first, while
/// my-mail runs.
pub(crate) const THREE_LETTERS: &str = concat!(
    my_mail_search::three_letters!(),
    "
    DELETE FROM search_prints;
    INSERT INTO search_queue (message_id, received_at) SELECT id, received_at FROM messages WHERE true
        ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
"
);

#[cfg(test)]
mod tests;
