#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(&'static str),
}

impl From<&'static str> for StoreError {
    fn from(message: &'static str) -> Self {
        Self::NotFound(message)
    }
}

pub type StoreResult<T> = Result<T, StoreError>;
