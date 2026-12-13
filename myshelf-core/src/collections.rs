//! Коллекции — пользовательские подборки и undo-восстановление.
//!
//! Методы работы с коллекциями (`list_collections`, `create_collection`,
//! `update_collection`, `delete_collection`, `add_item_to_collection`,
//! `remove_item_from_collection`) и восстановление удалённых записей
//! (`restore_item`) реализованы в `impl Repository` внутри `repository.rs`,
//! потому что требуют прямого доступа к приватному `conn`.
//! DTO коллекций — в `dto.rs` (`Collection`, `CollectionInput`,
//! `CollectionWithItems`). Тесты — в `repository.rs::tests`.
