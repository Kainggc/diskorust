use thiserror::Error;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),

    #[error("ошибка базы данных (redb): {0}")]
    Database(#[from] redb::DatabaseError),

    #[error("ошибка транзакции (redb): {0}")]
    Transaction(#[from] redb::TransactionError),

    #[error("ошибка таблицы (redb): {0}")]
    Table(#[from] redb::TableError),

    #[error("ошибка хранилища (redb): {0}")]
    Storage(#[from] redb::StorageError),

    #[error("ошибка фиксации (redb): {0}")]
    Commit(#[from] redb::CommitError),

    #[error("ошибка долговечности транзакции (redb): {0}")]
    Durability(String),

    #[error("ошибка сериализации: {0}")]
    Json(#[from] serde_json::Error),

    #[error("не найдено: {0}")]
    NotFound(String),

    #[error("{0}")]
    InvalidInput(String),

    /// Ошибка обращения к API Яндекс.Диска (публикация, сеть, ответ).
    #[error("API Диска: {0}")]
    Api(String),

    /// Ошибка обращения к GitHub (проверка обновлений).
    #[error("GitHub: {0}")]
    GitHub(String),
}
