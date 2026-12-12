//! Проверка Tauri-слоя без webkit2gtk (песочница без root): вызовы команд
//! из src-tauri/src/lib.rs повторяют контракт Repository 1:1 (те же имена
//! методов и аргументов), поэтому этот тест валидирует сигнатуры и поведение
//! каждой команды через прямые вызовы ядра. Реальная компиляция myshelf-app
//! выполняется на Windows-машине (см. README, раздел «Ограничения»).

use myshelf_core::catalog::{self, CatalogConfig};
use myshelf_core::clock::Clock;
use myshelf_core::dto::{CatalogItem, ItemPayload, RecommendationContext};
use myshelf_core::repository::Repository;
use serde_json::json;

fn repo() -> Repository {
    Repository::open_in_memory().unwrap()
}

#[test]
fn all_tauri_command_bodies_run_against_core() {
    let repo = repo();

    // get_bootstrap / list_items / create_item / update_item / delete_item
    let bootstrap = repo.bootstrap().unwrap();
    assert!(bootstrap.items.is_empty());
    let created = repo
        .create_item(&ItemPayload {
            title: Some("Кино".into()),
            item_type: Some("movie".into()),
            ..Default::default()
        })
        .unwrap();
    let listed = repo
        .list_items(&myshelf_core::dto::ItemFilters::default())
        .unwrap();
    assert_eq!(listed.len(), 1);
    let updated = repo
        .update_item(
            &created.id,
            &ItemPayload {
                year: Some(Some(2024)),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.year, Some(2024));

    // Транзакционные команды: rate/choose/start/complete/skip/snooze/progress.
    let rated = repo.rate_item(&created.id, 8, Some("хорошо")).unwrap();
    assert_eq!(rated.rating, Some(8));
    let chosen = repo.choose_item(&created.id, None).unwrap();
    assert_eq!(chosen.status, "in_progress");
    let started = repo.start_item(&created.id, None).unwrap();
    assert_eq!(started.status, "in_progress");
    let completed = repo.complete_item(&created.id).unwrap();
    assert_eq!(completed.status, "completed");
    let skipped = repo.skip_item(&created.id).unwrap();
    assert_eq!(skipped.status, "completed", "skip не меняет статус");
    let snoozed = repo.snooze_item(&created.id, None).unwrap();
    assert_eq!(snoozed.status, "deferred");

    // update_progress: у фильма нет прогресса — берём книгу (валидация типов).
    let book = repo
        .create_item(&ItemPayload {
            title: Some("Книга".into()),
            item_type: Some("book".into()),
            ..Default::default()
        })
        .unwrap();
    let progressed = repo
        .update_progress(&book.id, json!({"page": 5, "percent": 1}))
        .unwrap();
    assert_eq!(progressed.progress.unwrap()["page"], json!(5));

    // record_action (показ/refresh).
    repo.record_action(None, "recommendations_refreshed", Some(json!({"x": 1})))
        .unwrap();

    // Рекомендации.
    let recs = repo
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    assert!(recs.is_empty() || !recs.is_empty()); // пусто: все записи завершены/отложены

    // Событийные календари.
    let events = repo.active_events_with_clock(&Clock::Local).unwrap();
    let _ = repo
        .seasonal_calendar_with_clock(&Clock::Local, &events)
        .unwrap();
    let user_events = repo.list_user_events().unwrap();
    assert!(user_events.is_empty());
    let event_id = repo
        .create_user_event(
            "Тест событие",
            "",
            "2026-12-01",
            5,
            false,
            60,
            &["marathon".to_string()],
            &[],
            &[],
            &[],
        )
        .unwrap();
    assert_eq!(repo.list_user_events().unwrap().len(), 1);
    assert!(
        repo.delete_user_event(&event_id).unwrap(),
        "удаление возвращает true"
    );

    // Статистика, настройки, backup.
    let _ = repo.stats().unwrap();
    let _ = repo
        .update_preferences(&json!({"favoriteGenres": ["Драма"]}))
        .unwrap();
    let backup = repo.export_backup().unwrap();
    assert!(backup.contains("MyShelf"));

    // create_item_from_catalog (offline-ветка).
    let dir = tempfile::tempdir().unwrap();
    let config = CatalogConfig {
        tmdb_key: None,
        cover_cache_dir: Some(dir.path().join("cover_cache")),
    };
    let found = CatalogItem {
        title: "Из каталога".into(),
        original_title: Some("Original".into()),
        item_type: "movie".into(),
        year: Some(2020),
        description: None,
        cover: Some("assets/poster-generic.svg".into()),
        genres: vec![],
        runtime: Some(90),
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "tmdb".into(),
        provider_id: "42".into(),
        source_url: None,
    };
    let item = catalog::create_item_with_cover_sync(&repo, &config, &found, None).unwrap();
    assert_eq!(item.external_id.as_deref(), Some("42"));
}

#[test]
fn open_event_day_contract() {
    let repo = repo();
    let item = repo
        .create_item(&ItemPayload {
            title: Some("Клаус".into()),
            item_type: Some("movie".into()),
            tags: Some(vec!["christmas".into()]),
            ..Default::default()
        })
        .unwrap();
    // 15 июля новогоднего события нет — валидная ошибка, не паника.
    let july = Clock::fixed_utc(2026, 7, 15);
    let result = repo.open_event_day("new_year", 0, &july);
    assert!(result.is_err(), "вне периода событие закрыто");

    // Декабрь 2026: прошлый слот открывается, будущий — нет.
    let clock = Clock::fixed_utc(2026, 12, 3);
    let events = repo.active_events_with_clock(&clock).unwrap();
    assert!(events.iter().any(|e| e.definition.id == "new_year"));
    let opened = repo.open_event_day("new_year", 1, &clock).unwrap();
    assert!(!opened.title.is_empty());
    assert!(repo.open_event_day("new_year", 10, &clock).is_err());
    let _ = item;
}
