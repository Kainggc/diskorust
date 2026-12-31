use thiserror::Error;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("сетевая ошибка: {0}")]
    Http(#[from] reqwest::Error),

    #[error("API Яндекс.Диска: {status} {code} — {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
        /// Значение заголовка `Retry-After` из ответа (секунды), если он был.
        retry_after: Option<u64>,
    },

    #[error("Google Диск: {status} {reason} — {message}")]
    Google {
        status: u16,
        reason: String,
        message: String,
        retry_after: Option<u64>,
    },

    #[error("не удалось разобрать ответ API: {0}")]
    Decode(String),

    #[error(
        "не похоже на поддерживаемую публичную ссылку (Яндекс.Диск, Облако Mail.ru, Google Диск): {0}"
    )]
    BadLink(String),
}

impl ApiError {
    /// Имеет ли смысл повторить запрос (сеть, 429, 5xx).
    pub fn is_retryable(&self) -> bool {
        match self {
            ApiError::Http(e) => e.is_timeout() || e.is_connect() || e.is_request() || e.is_body(),
            ApiError::Api { status, .. } => *status == 429 || *status >= 500,
            ApiError::Google { status, reason, .. } => {
                *status == 429
                    || *status >= 500
                    || (*status == 403
                        && matches!(
                            reason.to_ascii_lowercase().as_str(),
                            "ratelimitexceeded"
                                | "userratelimitexceeded"
                                | "sharingratelimitexceeded"
                        ))
            }
            _ => false,
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            ApiError::Api { status: 404, .. } | ApiError::Google { status: 404, .. }
        )
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            ApiError::Api { status, .. } | ApiError::Google { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// `Retry-After` (секунды) из ответа сервера, если он был.
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            ApiError::Api { retry_after, .. } | ApiError::Google { retry_after, .. } => {
                *retry_after
            }
            _ => None,
        }
    }
}
