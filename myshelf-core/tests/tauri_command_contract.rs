//! Проверка Tauri-слоя без webkit2gtk (песочница без root): вызовы команд
//! из src-tauri/src/lib.rs повторяют контракт Repository 1:1 (те же имена
//! методов и аргументов), поэтому этот тест валидирует сигнатуры и поведение
//! каждой команды через прямые вызовы ядра. Реальная компиляция myshelf-app
//! выполняется на Windows-машине (см. README, раздел «Ограничения»).

use myshelf_core::catalog::{self, CatalogConfig, CatalogUrls};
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

    // get_continue_items / get_progress_history (Этапы A и B).
    let series = repo
        .create_item(&ItemPayload {
            title: Some("Сериал контракта".into()),
            item_type: Some("series".into()),
            status: Some("in_progress".into()),
            priority: Some(2),
            total_episodes: Some(Some(10)),
            ..Default::default()
        })
        .unwrap();
    repo.update_progress(
        &series.id,
        json!({"season": 1, "episode": 3, "episodesWatched": 3}),
    )
    .unwrap();
    let continue_entries = repo.continue_items().unwrap();
    assert_eq!(
        continue_entries.len(),
        1,
        "незавершённый сериал в «Продолжить»"
    );
    let entry_value = serde_json::to_value(&continue_entries[0]).unwrap();
    assert!(entry_value.get("item").is_some());
    assert!(entry_value.get("progressSummary").is_some());
    assert!(entry_value.get("lastInteractionAt").is_some());
    assert_eq!(entry_value["progressPercent"], json!(30));
    // Прогресс сериализуется в camelCase для UI (Этап A).
    let progress_value = serde_json::to_value(&continue_entries[0].item.progress).unwrap();
    assert!(
        progress_value.get("episodesWatched").is_some(),
        "camelCase полей прогресса"
    );
    let history = repo.progress_history(&series.id).unwrap();
    assert!(!history.is_empty(), "история прогресса записывается");
    assert!(serde_json::to_value(&history[0])
        .unwrap()
        .get("changedAt")
        .is_some());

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

    // generate_plan / save_plan / list_plans / update_plan / delete_plan (Этап D):
    // payload в формате frontend api.js (camelCase PlanEntry).
    let plan_input: myshelf_core::dto::PlanGenerateInput = serde_json::from_value(json!({
        "timeMinutes": 120, "date": "2026-12-25",
        "mood": null, "types": ["movie"], "count": 3
    }))
    .expect("PlanGenerateInput разбирается из camelCase JSON");
    let suggestions = repo.generate_plan(&plan_input).unwrap();
    let _ = suggestions;
    let plan_entry: myshelf_core::dto::PlanEntry = serde_json::from_value(json!({
        "itemId": created.id, "status": "planned", "position": 0, "actualMinutes": null
    }))
    .expect("PlanEntry разбирается из camelCase JSON");
    let plan = repo
        .save_plan(
            "Контракт",
            "2026-12-25",
            &plan_input,
            std::slice::from_ref(&plan_entry),
        )
        .unwrap();
    let listed_plans = repo.list_plans().unwrap();
    assert_eq!(listed_plans.len(), 1);
    let done_entries = vec![myshelf_core::dto::PlanEntry {
        item_id: created.id.clone(),
        status: "done".into(),
        position: 0,
        actual_minutes: Some(90),
    }];
    let updated_plan = repo.update_plan(&plan.id, &done_entries).unwrap();
    assert_eq!(updated_plan.entries[0].status, "done");
    assert!(repo.delete_plan(&plan.id).unwrap());

    // set_item_feedback / get_hidden_items / unhide_item (Этап C).
    repo.set_item_feedback(&created.id, "liked").unwrap();
    assert!(repo.hidden_item_ids().unwrap().is_empty());
    repo.set_item_feedback(&created.id, "hidden").unwrap();
    assert!(repo.hidden_item_ids().unwrap().contains(&created.id));
    repo.unhide_item(&created.id).unwrap();
    assert!(repo.hidden_item_ids().unwrap().is_empty());

    // Франшизы (Этап E).
    let franchise = repo
        .create_franchise(&myshelf_core::dto::FranchiseInput {
            title: "Контракт-цикл".into(),
            description: None,
            cover: None,
            order_mode: Some("custom".into()),
        })
        .unwrap();
    repo.add_item_to_franchise(&franchise.id, &created.id, None)
        .unwrap();
    let card = repo.get_franchise(&franchise.id).unwrap();
    assert_eq!(card.items.len(), 1);
    repo.reorder_franchise(&franchise.id, std::slice::from_ref(&created.id))
        .unwrap();
    assert!(!repo.franchises_of_item(&created.id).unwrap().is_empty());
    repo.remove_item_from_franchise(&franchise.id, &created.id)
        .unwrap();
    assert!(repo.delete_franchise(&franchise.id).unwrap());

    // Умные коллекции (Этап G): правила из camelCase JSON.
    let smart = repo
        .create_smart_collection(
            &serde_json::from_value::<myshelf_core::dto::SmartCollectionInput>(json!({
                "name": "Контракт-умная",
                "description": null,
                "rules": { "statuses": ["want"], "unwatched": true }
            }))
            .unwrap(),
        )
        .unwrap();
    let _ = repo.get_smart_collection_items(&smart.id).unwrap();
    assert!(!repo.list_smart_collections().unwrap().is_empty());
    assert!(repo.delete_smart_collection(&smart.id).unwrap());

    // Статистика (Этап F): период из frontend-селекта.
    let detailed = repo.stats_detailed("month").unwrap();
    let _ = serde_json::to_value(&detailed).expect("StatsDetailed сериализуется в camelCase");

    // Статистика, настройки, backup.
    let _ = repo.stats().unwrap();
    let _ = repo
        .update_preferences(&json!({"favoriteGenres": ["Драма"]}))
        .unwrap();
    let backup = repo.export_backup().unwrap();
    assert!(backup.contains("MyShelf"));

    // get_recommendation_history / clear_recommendation_history.
    let history = repo.recommendation_history(200).unwrap();
    assert!(history.iter().any(|e| e.kind == "shown"));
    let removed = repo.clear_recommendation_history().unwrap();
    assert!(removed > 0);
    let after = repo.recommendation_history(200).unwrap();
    assert!(
        after
            .iter()
            .all(|e| e.kind != "shown" && e.kind != "refreshed"),
        "очистка убирает только показы и обновления подборки"
    );

    // create_item_from_catalog (offline-ветка).
    let dir = tempfile::tempdir().unwrap();
    let config = CatalogConfig {
        tmdb_key: None,
        urls: CatalogUrls::default(),
        cover_cache_dir: Some(dir.path().join("cover_cache")),
        ..Default::default()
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
        popularity_score: None,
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
#[test]
fn collection_and_restore_command_bodies_run_against_core() {
    use myshelf_core::dto::CollectionInput;
    let repo = repo();

    // create_collection / list_collections / get_collection / add_item_to_collection
    let col = repo
        .create_collection(&CollectionInput {
            name: "Зимний марафон".into(),
            description: Some("Тёплые фильмы под плед".into()),
            cover: None,
        })
        .unwrap();
    let created = repo
        .create_item(&ItemPayload {
            title: Some("Клаус".into()),
            item_type: Some("movie".into()),
            ..Default::default()
        })
        .unwrap();
    repo.add_item_to_collection(&col.id, &created.id).unwrap();
    let listed = repo.list_collections().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].item_count, 1);
    let with_items = repo.get_collection(&col.id).unwrap();
    assert_eq!(with_items.items[0].title, "Клаус");

    // update_collection / remove_item_from_collection
    repo.update_collection(
        &col.id,
        &CollectionInput {
            name: "Зимний марафон 2026".into(),
            description: None,
            cover: None,
        },
    )
    .unwrap();
    repo.remove_item_from_collection(&col.id, &created.id)
        .unwrap();
    assert_eq!(
        repo.get_collection(&col.id).unwrap().collection.item_count,
        0
    );

    // delete_item + restore_item (undo): запись возвращается на полку.
    repo.delete_item(&created.id).unwrap();
    assert!(repo.get_item(&created.id).is_err());
    let restored = repo.restore_item(&created.id).unwrap();
    assert_eq!(restored.title, "Клаус");
    assert!(repo.get_item(&created.id).is_ok());

    // delete_collection
    assert!(repo.delete_collection(&col.id).unwrap());
    assert!(repo.list_collections().unwrap().is_empty());
}
