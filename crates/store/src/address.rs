//! Addresses in the database: they are compared by [`my_mail_model::address_key`], in queries too.
//!
//! Rows written before 2026-12-25 have in their `address_key` the address as it was written, with only its ASCII letters made
//! small, and an index is on `lower(messages.from_address)`. For addresses of ASCII letters that is the key. The few others are
//! found all the same: small tables are compared with `address_key()` around the column, and those with an index are asked for
//! each way the address can have been written ([`written`]).

use my_mail_model::{address_key, address_spellings};
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

/// Teaches `connection` the function `address_key()`. It is used in queries alone, never in the schema.
pub(crate) fn register(connection: &Connection) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_DIRECTONLY;
    connection.create_scalar_function("address_key", 1, flags, |values| {
        Ok(values.get_raw(0).as_str_or_null()?.map(address_key))
    })
}

/// How the address with `key` can stand in a column with an index: its key, and as older rows have it.
pub(crate) fn written(key: &str) -> Vec<String> {
    let mut all = vec![key.to_owned()];
    all.extend(address_spellings(key));
    all
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
