use thiserror::Error;

#[derive(Debug, Error)]
pub enum ControlError {
    #[error("приложение не запущено (нет control.json или сервер недоступен): {0}")]
    NotRunning(String),

    #[error("сетевая ошибка контрольного API: {0}")]
    Http(#[from] reqwest::Error),

    #[error("контрольный API вернул {status}: {body}")]
    Api { status: u16, body: String },

    #[error("не удалось разобрать ответ контрольного API: {0}")]
    Decode(String),
}
