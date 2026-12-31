//! YouTube Music client errors and result types.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Network errors omit request URLs. `after_write` marks uncertain outcomes so
// callers can check the remote state before repeating a change.

/// Результат вызова библиотеки с общим типом ошибки `Error`.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
/// Причина ошибки. После `UnknownOutcome` проверь состояние аккаунта перед повторной
/// записью.
pub enum Error {
    #[error("authentication required")]
    /// Для вызова нужна сессия.
    AuthenticationRequired,
    #[error("session expired or rejected")]
    /// Сервис отклонил запрос с авторизацией. Проверь вход в аккаунт.
    SessionExpired,
    #[error("OAuth: {0}")]
    /// Ошибка входа по коду устройства или обновления токенов.
    OAuth(&'static str),
    #[error("request rejected by YouTube Music")]
    /// Сервис сообщил об отказе в теле ответа.
    Rejected,
    #[error("playlist unavailable")]
    /// Сервис не показал содержимое плейлиста. Проверь ID и права доступа.
    PlaylistUnavailable,
    #[error("confirmation required by YouTube Music")]
    /// Подтверди действие в интерфейсе YouTube Music.
    ConfirmationRequired,
    #[error("write result unknown; check the remote state before retrying")]
    /// Связь прервалась или ответ не подтверждает исход записи. Перед повтором запроси текущее
    /// состояние.
    UnknownOutcome,
    #[error("local I/O failed: {0}")]
    /// Ошибка чтения или записи файла.
    Io(#[from] std::io::Error),
    #[error("invalid argument: {0}")]
    /// Неверный аргумент. В сообщении указано проблемное поле.
    Invalid(&'static str),
    #[error("request failed: {0}")]
    /// Не удалось отправить запрос или прочитать ответ.
    Network(#[source] reqwest::Error),
    #[error("HTTP status {0}")]
    /// Сервис вернул ошибку HTTP. Внутри находится код статуса.
    Http(u16),
    #[error("invalid JSON: {0}")]
    /// Ответ не удалось разобрать как JSON.
    Json(#[from] serde_json::Error),
    #[error("unexpected response: {0}")]
    /// В ответе нет ожидаемых полей или их тип изменился.
    Format(&'static str),
    #[error("repeated continuation token")]
    /// Сервис повторно прислал тот же ключ следующей страницы.
    PaginationLoop,
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Network(error.without_url())
    }
}

impl Error {
    pub(crate) fn after_write(self) -> Self {
        match self {
            Self::Network(ref e) if !e.is_connect() && !e.is_builder() => Self::UnknownOutcome,
            Self::Json(_) | Self::Format(_) | Self::Http(500..=599) => Self::UnknownOutcome,
            other => other,
        }
    }
}
