//! myshelf-core: бизнес-логика MyShelf — локального приложения
//! для личной библиотеки фильмов, сериалов, аниме, манги, книг и видео.
//!
//! GUI-независимый слой: SQLite-хранилище, миграции, рекомендации,
//! сезонный адвент, адаптеры каталогов, резервные копии.

pub mod actions;
pub mod advent;
pub mod backup;
pub mod catalog;
pub mod clock;
pub mod collections;
pub mod continue_list;
pub mod dto;
pub mod error;
pub mod events;
pub mod franchises;
pub mod history;
pub mod migrations;
pub mod planner;
pub mod recommendations;
pub mod repository;
pub mod smart_collections;
pub mod statistics;
pub mod tags;
#[cfg(feature = "network")]
pub mod urlmeta;

#[cfg(test)]
pub mod test_support {
    use crate::repository::Repository;

    /// Создаёт временную файловую БД — для тестов, которым важна персистентность.
    pub fn temp_repo() -> (Repository, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("создать tempdir");
        let repo = Repository::open(&dir.path().join("test.db")).expect("открыть БД");
        (repo, dir)
    }
}

/// Ре-экспорт для тестов других крейтов.
#[cfg(test)]
pub use repository::Repository as TestRepository;

/// Модуль-помощник, который используют тесты из других файлов.
#[cfg(test)]
pub mod repository_tests_shim {
    pub use crate::repository::Repository;
}
