//! Short ways to run cached statements with the store's error, for the modules with many of them.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Params, Row};

use crate::StoreError;

/// The connection (inside the caller's transaction) and the path its errors name.
#[derive(Clone, Copy)]
pub(crate) struct Db<'a> {
    pub(crate) connection: &'a Connection,
    pub(crate) path: &'a Path,
}

impl<'a> Db<'a> {
    pub(crate) fn new(connection: &'a Connection, path: &'a Path) -> Self {
        Self { connection, path }
    }

    fn sqlite(self, error: rusqlite::Error) -> StoreError {
        StoreError::from_sqlite(self.path, error)
    }

    /// Runs a statement; how many rows it changed.
    pub(crate) fn run(self, sql: &str, params: impl Params) -> Result<usize, StoreError> {
        self.connection
            .prepare_cached(sql)
            .and_then(|mut statement| statement.execute(params))
            .map_err(|error| self.sqlite(error))
    }

    /// The first row, if there is one.
    pub(crate) fn first<T>(
        self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, StoreError> {
        self.connection
            .prepare_cached(sql)
            .and_then(|mut statement| statement.query_row(params, read).optional())
            .map_err(|error| self.sqlite(error))
    }

    /// Every row.
    pub(crate) fn all<T>(
        self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, StoreError> {
        self.connection
            .prepare_cached(sql)
            .and_then(|mut statement| statement.query_map(params, read)?.collect())
            .map_err(|error| self.sqlite(error))
    }

    /// Goes through every row and keeps none.
    pub(crate) fn each(
        self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row<'_>) -> rusqlite::Result<()>,
    ) -> Result<(), StoreError> {
        self.connection
            .prepare_cached(sql)
            .and_then(|mut statement| {
                let mut rows = statement.query(params)?;
                while let Some(row) = rows.next()? {
                    read(row)?;
                }
                Ok(())
            })
            .map_err(|error| self.sqlite(error))
    }

    /// Whether there is a row.
    pub(crate) fn exists(self, sql: &str, params: impl Params) -> Result<bool, StoreError> {
        Ok(self.first(sql, params, |_| Ok(()))?.is_some())
    }

    /// The first column of the first row as a number; 0 without a row.
    pub(crate) fn count(self, sql: &str, params: impl Params) -> Result<u32, StoreError> {
        let count: Option<i64> = self.first(sql, params, |row| row.get(0))?;
        Ok(u32::try_from(count.unwrap_or(0)).unwrap_or(u32::MAX))
    }

    /// The error for a value my-mail never writes.
    pub(crate) fn invalid(self, table: &'static str, column: &'static str) -> StoreError {
        StoreError::InvalidRow {
            path: self.path.to_path_buf(),
            table,
            column,
        }
    }
}
