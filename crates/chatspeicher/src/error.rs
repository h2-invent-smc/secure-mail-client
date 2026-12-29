// Übernommen aus matrix-sdk-sqlite (Apache-2.0) und für den Tresor geändert,
// siehe UPSTREAM.md.
// Copyright 2022 The Matrix.org Foundation C.I.C.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0

use matrix_sdk_base::event_cache::store::EventCacheStoreError;
use matrix_sdk_base::media::store::MediaStoreError;
use matrix_sdk_base::store::StoreError as StateStoreError;
use matrix_sdk_crypto::CryptoStoreError;
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    Sqlite(rusqlite::Error),

    #[error("Failed to compute the maximum variable number from {0}")]
    SqliteMaximumVariableNumber(i32),

    #[error(transparent)]
    Encode(#[from] rmp_serde::encode::Error),

    #[error(transparent)]
    Decode(#[from] rmp_serde::decode::Error),

    #[error(transparent)]
    DecodeString(#[from] std::string::FromUtf8Error),

    #[error(transparent)]
    DecodeStr(#[from] std::str::Utf8Error),

    #[error(transparent)]
    DecodeRuma(#[from] ruma::IdParseError),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error("can't save/load sessions or group sessions in the store before an account is stored")]
    AccountUnset,

    #[error(transparent)]
    Pickle(#[from] vodozemac::PickleError),

    #[error("An object failed to be decrypted while unpickling")]
    Unpickle,

    #[error("Redaction failed: {0}")]
    Redaction(#[source] ruma::canonical_json::CanonicalJsonFieldError),

    #[error("An update keyed by unique ID touched more than one entry")]
    InconsistentUpdate,

    #[error("The store contains invalid data: {details}")]
    InvalidData { details: String },

    /// Der Tresor ist gesperrt, die Sitzung beendet oder der Speicher zu.
    #[error("The store is closed")]
    StoreClosed,
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) => Error::StoreClosed,
            _ => Error::Sqlite(error),
        }
    }
}

impl From<Error> for CryptoStoreError {
    fn from(e: Error) -> Self {
        CryptoStoreError::backend(e)
    }
}

impl From<Error> for StateStoreError {
    fn from(e: Error) -> Self {
        match e {
            Error::Json(e) => StateStoreError::Json(e),
            Error::Redaction(e) => StateStoreError::Redaction(e),
            e => StateStoreError::backend(e),
        }
    }
}

impl From<Error> for EventCacheStoreError {
    fn from(e: Error) -> Self {
        EventCacheStoreError::backend(e)
    }
}

impl From<Error> for MediaStoreError {
    fn from(e: Error) -> Self {
        MediaStoreError::backend(e)
    }
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;
