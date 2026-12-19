//! Ошибки MyShelf. Все пользовательские ошибки — `MyShelfError`;
//! panic/unwrap на обычных пользовательских данных запрещены.

use serde::Serialize;

pub type Result<T> = std::result::Result<T, MyShelfError>;

#[derive(Debug, thiserror::Error)]
pub enum MyShelfError {
    #[error("Произведение не найдено")]
    NotFound,

    #[error("Настройки не найдены")]
    PreferencesMissing,

    #[error("{0}")]
    Validation(String),

    #[error("Повторяющееся назначение адвент-календаря")]
    AdventAssignment,

    #[error("Резервная копия повреждена: {0}")]
    BackupCorrupted(String),

    #[error("Не удалось выполнить операцию с базой данных: {0}")]
    Database(String),

    #[error("Каталог недоступен: {0}")]
    Catalog(String),

    #[error("Не удалось сохранить обложку: {0}")]
    Cover(String),

    #[error("Сеть недоступна: {0}")]
    Network(String),

    #[error("Не удалось разобрать ответ каталога: {0}")]
    CatalogParse(String),

    #[error("Ошибка сериализации: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Внутренняя ошибка: {0}")]
    Internal(String),
}

impl From<rusqlite::Error> for MyShelfError {
    fn from(err: rusqlite::Error) -> Self {
        match err {
            rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
            other => MyShelfError::Database(other.to_string()),
        }
    }
}

impl From<std::io::Error> for MyShelfError {
    fn from(err: std::io::Error) -> Self {
        MyShelfError::Internal(format!("I/O: {err}"))
    }
}

#[cfg(feature = "network")]
impl From<reqwest::Error> for MyShelfError {
    fn from(err: reqwest::Error) -> Self {
        if err.is_timeout() {
            MyShelfError::Network("превышено время ожидания каталога".into())
        } else if err.is_connect() {
            MyShelfError::Network("нет соединения с каталогом".into())
        } else {
            // without_url: текст ошибки reqwest содержит полный URL,
            // включая api_key — в интерфейс и логи ключ попадать не должен.
            MyShelfError::Catalog(err.without_url().to_string())
        }
    }
}

/// Tauri требует, чтобы тип ошибки команды реализовывал Serialize.
/// Frontend показывает `.message` в тосте.
impl Serialize for MyShelfError {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct ErrorPayload<'a> {
            message: &'a str,
            code: &'a str,
        }

        let code = match self {
            MyShelfError::NotFound => "not_found",
            MyShelfError::PreferencesMissing => "preferences_missing",
            MyShelfError::Validation(_) => "validation",
            MyShelfError::AdventAssignment => "advent_assignment",
            MyShelfError::BackupCorrupted(_) => "backup_corrupted",
            MyShelfError::Database(_) => "database",
            MyShelfError::Catalog(_) => "catalog",
            MyShelfError::Cover(_) => "cover",
            MyShelfError::Network(_) => "network",
            MyShelfError::CatalogParse(_) => "catalog_parse",
            MyShelfError::Serde(_) => "serde",
            MyShelfError::Internal(_) => "internal",
        };

        ErrorPayload {
            message: &self.to_string(),
            code,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn assert_validation_error<T>(result: Result<T>, expected_fragment: &str) {
        match result {
            Err(MyShelfError::Validation(msg)) => {
                assert!(
                    msg.contains(expected_fragment),
                    "ожидалось сообщение с «{expected_fragment}», получено «{msg}»"
                );
            }
            Err(other) => panic!("ожидалась Validation, получено {other:?}"),
            Ok(_) => panic!("ожидалась ошибка Validation, получен Ok"),
        }
    }

    #[test]
    fn errors_serialize_message_for_frontend() {
        let payload = serde_json::to_value(MyShelfError::NotFound).unwrap();
        assert_eq!(payload["message"], "Произведение не найдено");
        let validation = serde_json::to_value(MyShelfError::Validation("тест".into())).unwrap();
        assert_eq!(validation["code"], "validation");
        let backup = serde_json::to_value(MyShelfError::BackupCorrupted("битый".into())).unwrap();
        assert_eq!(backup["code"], "backup_corrupted");
    }
}
