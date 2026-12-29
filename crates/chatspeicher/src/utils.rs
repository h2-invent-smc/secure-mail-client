// Übernommen aus matrix-sdk-sqlite (Apache-2.0) und für den Tresor geändert,
// siehe UPSTREAM.md.
// Copyright 2022 The Matrix.org Foundation C.I.C.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use core::fmt;
use std::{
    borrow::{Borrow, Cow},
    cmp::min,
    iter,
    ops::Deref,
};

use async_trait::async_trait;
use itertools::Itertools;
use ruma::time::SystemTime;
use rusqlite::{Params, Row, Statement, Transaction, TransactionBehavior, limits::Limit};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    db::{Connection as SqliteAsyncConn, InteractError},
    error::{Error, Result},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key(pub(crate) Vec<u8>);

impl Deref for Key {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Borrow<[u8]> for Key {
    fn borrow(&self) -> &[u8] {
        self.deref()
    }
}

impl rusqlite::ToSql for Key {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        self.deref().to_sql()
    }
}

#[async_trait]
pub(crate) trait SqliteAsyncConnExt {
    async fn execute<P>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
    ) -> rusqlite::Result<usize>
    where
        P: Params + Send + 'static;

    async fn prepare<T, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(Statement<'_>) -> rusqlite::Result<T> + Send + 'static;

    async fn query_row<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T> + Send + 'static;

    async fn query_one<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T> + Send + 'static;

    async fn query_many<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<Vec<T>>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnMut(&Row<'_>) -> rusqlite::Result<T> + Send + 'static;

    async fn with_transaction<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<rusqlite::Error> + Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T, E> + Send + 'static;

    /// Like `deadpool::managed::Object::with_transaction`, but starts the
    /// transaction in immediate (write) mode from the beginning, precluding
    /// errors of the kind SQLITE_BUSY from happening, for transactions that
    /// may involve both reads and writes, and start with a read.
    async fn with_immediate_transaction<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<rusqlite::Error> + Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T, E> + Send + 'static;

    /// Chunk a large query over some keys.
    ///
    /// Imagine there is a _dynamic_ query that runs potentially large number of
    /// parameters, so much that the maximum number of parameters can be hit.
    /// Then, this helper is for you. It will execute the query on chunks of
    /// parameters.
    async fn chunk_large_query_over<Query, Res>(
        &self,
        mut keys_to_chunk: Vec<Key>,
        result_capacity: Option<usize>,
        do_query: Query,
    ) -> Result<Vec<Res>>
    where
        Res: Send + 'static,
        Query: Fn(&Transaction<'_>, ChunkFromLargeQuery<Key>) -> Result<Vec<Res>> + Send + 'static;
}

#[async_trait]
impl SqliteAsyncConnExt for SqliteAsyncConn {
    async fn execute<P>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
    ) -> rusqlite::Result<usize>
    where
        P: Params + Send + 'static,
    {
        self.interact(move |conn| conn.execute(sql.as_ref(), params))
            .await
            .map_err(map_interact_err)?
    }

    async fn prepare<T, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(Statement<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.interact(move |conn| f(conn.prepare(sql.as_ref())?))
            .await
            .map_err(map_interact_err)?
    }

    async fn query_row<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.interact(move |conn| conn.query_row(sql.as_ref(), params, f))
            .await
            .map_err(map_interact_err)?
    }

    async fn query_one<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.interact(move |conn| conn.query_one(sql.as_ref(), params, f))
            .await
            .map_err(map_interact_err)?
    }

    async fn query_many<T, P, F>(
        &self,
        sql: impl AsRef<str> + Send + 'static,
        params: P,
        f: F,
    ) -> rusqlite::Result<Vec<T>>
    where
        T: Send + 'static,
        P: Params + Send + 'static,
        F: FnMut(&Row<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.interact(move |conn| {
            let mut stmt = conn.prepare(sql.as_ref())?;
            stmt.query_and_then(params, f)?.collect()
        })
        .await
        .map_err(map_interact_err)?
    }

    async fn with_transaction<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<rusqlite::Error> + Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T, E> + Send + 'static,
    {
        self.interact(move |conn| {
            let txn = conn.transaction()?;
            let result = f(&txn)?;
            txn.commit()?;
            Ok(result)
        })
        .await
        .map_err(map_interact_err)
        .map_err(E::from)?
    }

    async fn with_immediate_transaction<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<rusqlite::Error> + Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T, E> + Send + 'static,
    {
        self.interact(move |conn| -> Result<T, E> {
            // Start the transaction in IMMEDIATE mode since all updates may
            // cause writes, to avoid read transactions upgrading to write mode
            // and causing SQLITE_BUSY errors. See also:
            // https://www.sqlite.org/lang_transaction.html#deferred_immediate_and_exclusive_transactions
            conn.set_transaction_behavior(TransactionBehavior::Immediate);

            let code = || -> Result<T, E> {
                let txn = conn.transaction()?;
                let res = f(&txn)?;
                txn.commit()?;
                Ok(res)
            };

            let res = code();

            // Reset the transaction behavior to use Deferred, after this
            // transaction has been run, whether it was successful or not.
            conn.set_transaction_behavior(TransactionBehavior::Deferred);

            res
        })
        .await
        .map_err(map_interact_err)
        .map_err(E::from)?
    }

    async fn chunk_large_query_over<Query, Res>(
        &self,
        keys_to_chunk: Vec<Key>,
        result_capacity: Option<usize>,
        do_query: Query,
    ) -> Result<Vec<Res>>
    where
        Res: Send + 'static,
        Query: Fn(&Transaction<'_>, ChunkFromLargeQuery<Key>) -> Result<Vec<Res>> + Send + 'static,
    {
        self.with_transaction(move |txn| {
            txn.chunk_large_query_over(keys_to_chunk, result_capacity, do_query)
        })
        .await
    }
}

pub(crate) trait SqliteTransactionExt {
    /// See [`SqliteAsyncConnExt::chunk_large_query_over`].
    fn chunk_large_query_over<Key, Query, Res>(
        &self,
        keys_to_chunk: Vec<Key>,
        result_capacity: Option<usize>,
        do_query: Query,
    ) -> Result<Vec<Res>>
    where
        Res: Send + 'static,
        Query: Fn(&Transaction<'_>, ChunkFromLargeQuery<Key>) -> Result<Vec<Res>> + Send + 'static;
}

/// Represent the new chunk prepared by
/// [`SqliteAsyncConnExt::chunk_large_query_over`] or
/// [`SqliteTransactionExt::chunk_large_query_over`].
#[repr(transparent)]
pub(crate) struct ChunkFromLargeQuery<Key>(Vec<Key>);

impl<Key> IntoIterator for ChunkFromLargeQuery<Key> {
    type Item = Key;
    type IntoIter = std::vec::IntoIter<Key>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<Key> ChunkFromLargeQuery<Key> {
    /// Return the correct number of host parameters (the `?` variable in an SQL
    /// query) equals to the size of the chunk.
    pub fn host_parameters(&self) -> impl fmt::Display + use<Key> {
        host_parameters(self.0.len())
    }

    /// Iterate over the keys in the chunk, by reference.
    ///
    /// To get an owned iterator, see the `IntoIterator` implementation.
    pub fn iter(&self) -> std::slice::Iter<'_, Key> {
        self.0.iter()
    }
}

impl SqliteTransactionExt for Transaction<'_> {
    fn chunk_large_query_over<Key, Query, Res>(
        &self,
        mut keys_to_chunk: Vec<Key>,
        result_capacity: Option<usize>,
        do_query: Query,
    ) -> Result<Vec<Res>>
    where
        Res: Send + 'static,
        Query: Fn(&Transaction<'_>, ChunkFromLargeQuery<Key>) -> Result<Vec<Res>> + Send + 'static,
    {
        // Divide by 2 to allow space for more static parameters (not part of
        // `keys_to_chunk`).
        let maximum_chunk_size = self.limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER)? / 2;
        let maximum_chunk_size: usize = maximum_chunk_size
            .try_into()
            .map_err(|_| Error::SqliteMaximumVariableNumber(maximum_chunk_size))?;

        if keys_to_chunk.len() < maximum_chunk_size {
            // Chunking isn't necessary.
            let chunk = keys_to_chunk;

            Ok(do_query(self, ChunkFromLargeQuery(chunk))?)
        } else {
            // Chunking _is_ necessary.

            // Define the accumulator.
            let capacity = result_capacity.unwrap_or_default();
            let mut all_results = Vec::with_capacity(capacity);

            while !keys_to_chunk.is_empty() {
                // Chunk and run the query.
                let tail = keys_to_chunk.split_off(min(keys_to_chunk.len(), maximum_chunk_size));
                let chunk = keys_to_chunk;
                keys_to_chunk = tail;

                all_results.extend(do_query(self, ChunkFromLargeQuery(chunk))?);
            }

            Ok(all_results)
        }
    }
}

/// Repeat `?` n times, where n is defined by `count`. `?` are comma-separated.
pub(crate) fn host_parameters(count: usize) -> impl fmt::Display {
    assert_ne!(count, 0, "Can't generate zero host parameters");

    iter::repeat_n("?", count).format(",")
}

/// Convert the given `SystemTime` to a timestamp, as the number of seconds
/// since Unix Epoch.
///
/// Returns an `i64` as it is the numeric type used by SQLite.
pub(crate) fn time_to_timestamp(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_secs().try_into().ok())
        // It is unlikely to happen unless the time on the system is seriously
        // wrong, but we always need a value.
        .unwrap_or(0)
}

/// Übersetzt Fehler beim Zugriff auf den Tresor. Eine Sperre meldet sich als
/// `SQLITE_AUTH`, daraus wird [`Error::StoreClosed`].
pub(crate) fn map_interact_err(error: InteractError) -> rusqlite::Error {
    match error {
        InteractError::Panic(p) => std::panic::resume_unwind(p),
        InteractError::Cancelled => failure(rusqlite::ffi::SQLITE_ABORT),
        InteractError::Locked => failure(rusqlite::ffi::SQLITE_AUTH),
        InteractError::Database(e) => e,
    }
}

fn failure(code: i32) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
}

/// Zugriff auf die Schlüssel-Wert-Tabelle eines Speichers. Upstream hat dafür
/// eine Tabelle `kv` je Datei; hier liegt jede unter eigenem Namen im Tresor.
macro_rules! key_value_table {
    ($table:literal) => {
        const KV_SET: &str = concat!(
            "INSERT INTO ",
            $table,
            " VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2"
        );

        /// Zugriff innerhalb einer Transaktion.
        #[allow(dead_code)] // nicht jeder Speicher braucht jede Methode
        trait KeyValueConn {
            fn set_kv(&self, key: &str, value: &[u8]) -> rusqlite::Result<()>;
            fn set_serialized_kv<T: serde::Serialize>(&self, key: &str, value: T) -> Result<()>;
        }

        impl KeyValueConn for rusqlite::Connection {
            fn set_kv(&self, key: &str, value: &[u8]) -> rusqlite::Result<()> {
                self.execute(KV_SET, (key, value)).map(|_| ())
            }

            fn set_serialized_kv<T: serde::Serialize>(&self, key: &str, value: T) -> Result<()> {
                Ok(self.set_kv(key, &rmp_serde::to_vec_named(&value)?)?)
            }
        }

        /// Einzelner Zugriff.
        #[allow(dead_code)] // nicht jeder Speicher braucht jede Methode
        #[async_trait::async_trait]
        trait KeyValueAsyncConn {
            async fn get_kv(&self, key: &str) -> rusqlite::Result<Option<Vec<u8>>>;
            async fn set_kv(&self, key: &str, value: Vec<u8>) -> rusqlite::Result<()>;
            async fn clear_kv(&self, key: &str) -> rusqlite::Result<()>;

            async fn get_serialized_kv<T: serde::de::DeserializeOwned>(
                &self,
                key: &str,
            ) -> Result<Option<T>> {
                match self.get_kv(key).await? {
                    Some(bytes) => Ok(Some(rmp_serde::from_slice(&bytes)?)),
                    None => Ok(None),
                }
            }

            async fn set_serialized_kv<T: serde::Serialize + Send + 'static>(
                &self,
                key: &str,
                value: T,
            ) -> Result<()> {
                let bytes = rmp_serde::to_vec_named(&value)?;
                Ok(self.set_kv(key, bytes).await?)
            }
        }

        #[async_trait::async_trait]
        impl KeyValueAsyncConn for crate::db::Connection {
            async fn get_kv(&self, key: &str) -> rusqlite::Result<Option<Vec<u8>>> {
                let sql = concat!("SELECT value FROM ", $table, " WHERE key = ?");
                self.query_row(sql, (key.to_owned(),), |row| row.get(0))
                    .await
                    .optional()
            }

            async fn set_kv(&self, key: &str, value: Vec<u8>) -> rusqlite::Result<()> {
                self.execute(KV_SET, (key.to_owned(), value))
                    .await
                    .map(|_| ())
            }

            async fn clear_kv(&self, key: &str) -> rusqlite::Result<()> {
                let sql = concat!("DELETE FROM ", $table, " WHERE key = ?");
                self.execute(sql, (key.to_owned(),)).await.map(|_| ())
            }
        }
    };
}
pub(crate) use key_value_table;

/// Kodiert Schlüssel und Werte. Upstream verschlüsselt sie hier; im Tresor
/// entfällt das, SQLCipher verschlüsselt die ganze Datenbank.
pub(crate) trait EncryptableStore {
    fn encode_key(&self, _table_name: &str, key: impl AsRef<[u8]>) -> Key {
        Key(key.as_ref().to_owned())
    }

    fn encode_value(&self, value: impl Into<Vec<u8>>) -> Result<Vec<u8>> {
        Ok(value.into())
    }

    fn decode_value<'a>(&self, value: &'a [u8]) -> Result<Cow<'a, [u8]>> {
        Ok(Cow::Borrowed(value))
    }

    fn serialize_value(&self, value: &impl Serialize) -> Result<Vec<u8>> {
        Ok(rmp_serde::to_vec_named(value)?)
    }

    fn deserialize_value<T: DeserializeOwned>(&self, value: &[u8]) -> Result<T> {
        Ok(rmp_serde::from_slice(value)?)
    }

    fn serialize_json(&self, value: &impl Serialize) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(value)?)
    }

    /// Anders als upstream ohne Protokolleintrag: Raum- und
    /// Nachrichtenkennungen gehören nicht in Logs.
    fn deserialize_json<T: DeserializeOwned>(&self, data: &[u8]) -> Result<T> {
        Ok(serde_json::from_slice(data)?)
    }
}
