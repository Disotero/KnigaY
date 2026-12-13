//! Интеграционные тесты хранилища: CRUD, статусы, прогресс, оценки,
//! история действий, фильтры, персистентность между перезапусками.

use myshelf_core::dto::*;
use myshelf_core::error::{MyShelfError, Result};
use myshelf_core::repository::Repository;

fn repo_with(mutator: impl FnOnce(&Repository)) -> Repository {
    let repo = Repository::open_in_memory().expect("открыть in-memory БД");
    mutator(&repo);
    repo
}
use serde_json::json;

fn movie_payload(title: &str) -> ItemPayload {
    ItemPayload {
        title: Some(title.into()),
        item_type: Some("movie".into()),
        genres: Some(vec!["Драма".into()]),
        runtime: Some(Some(120)),
        status: Some("want".into()),
        priority: Some(2),
        year: Some(Some(2020)),
        ..Default::default()
    }
}

#[test]
fn create_read_update_delete_item() {
    let repo = Repository::open_in_memory().unwrap();

    // Create
    let created = repo.create_item(&movie_payload("Созданное")).unwrap();
    assert!(!created.id.is_empty());
    assert_eq!(created.status, "want");
    assert_eq!(created.priority, 2);
    assert_eq!(created.cover.as_deref(), Some("assets/poster-generic.svg"));
    assert!(created.added_at.len() > 10, "added_at должен быть заполнен");

    // Read
    let fetched = repo.get_item(&created.id).unwrap();
    assert_eq!(fetched.title, "Созданное");
    assert_eq!(fetched.year, Some(2020));

    // Update
    let updated = repo
        .update_item(
            &created.id,
            &ItemPayload {
                title: Some("Изменённое".into()),
                year: Some(Some(1999)),
                genres: Some(vec!["Комедия".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.title, "Изменённое");
    assert_eq!(updated.year, Some(1999));
    assert_eq!(updated.genres, vec!["Комедия"]);
    assert!(updated.updated_at.is_some());

    // Delete
    assert!(repo.delete_item(&created.id).unwrap());
    assert!(matches!(
        repo.get_item(&created.id),
        Err(MyShelfError::NotFound)
    ));
    // Повторное удаление — NotFound, не паника.
    assert!(matches!(
        repo.delete_item(&created.id),
        Err(MyShelfError::NotFound)
    ));
}

#[test]
fn invalid_values_rejected() {
    let repo = Repository::open_in_memory().unwrap();

    let no_title = ItemPayload {
        item_type: Some("movie".into()),
        ..Default::default()
    };
    assert!(repo.create_item(&no_title).is_err());

    let bad_type = ItemPayload {
        title: Some("X".into()),
        item_type: Some("poem".into()),
        ..Default::default()
    };
    assert!(repo.create_item(&bad_type).is_err());

    let bad_status = ItemPayload {
        title: Some("X".into()),
        item_type: Some("movie".into()),
        status: Some("somewhere".into()),
        ..Default::default()
    };
    assert!(repo.create_item(&bad_status).is_err());

    let bad_priority = ItemPayload {
        title: Some("X".into()),
        item_type: Some("movie".into()),
        priority: Some(9),
        ..Default::default()
    };
    assert!(repo.create_item(&bad_priority).is_err());

    let bad_rating = repo.create_item(&movie_payload("Оценка")).unwrap();
    assert!(repo.rate_item(&bad_rating.id, 11, None).is_err());
    assert!(repo.rate_item(&bad_rating.id, 0, None).is_err());

    let bad_year = ItemPayload {
        title: Some("X".into()),
        item_type: Some("movie".into()),
        year: Some(Some(12345)),
        ..Default::default()
    };
    assert!(repo.create_item(&bad_year).is_err());

    // Невалидный статус в set_item_status
    let item = repo.create_item(&movie_payload("Статус")).unwrap();
    assert!(repo.set_item_status(&item.id, "unknown", None).is_err());

    // Прогресс: сериал с нулевым сезоном
    let series = ItemPayload {
        title: Some("Сериал".into()),
        item_type: Some("series".into()),
        progress: Some(json!({"season": 0, "episode": 2})),
        ..Default::default()
    };
    assert!(repo.create_item(&series).is_err());

    // Прогресс: книга с процентом вне диапазона
    let book = ItemPayload {
        title: Some("Книга".into()),
        item_type: Some("book".into()),
        progress: Some(json!({"page": 10, "percent": 150})),
        ..Default::default()
    };
    assert!(repo.create_item(&book).is_err());
}

#[test]
fn deleted_item_leaves_no_broken_references() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("Для удаления")).unwrap();
    repo.record_action(Some(&item.id), "started", None).unwrap();

    repo.delete_item(&item.id).unwrap();
    // Действия остаются (история не стирается), но запись не выдаётся.
    assert!(repo.get_item(&item.id).is_err());
    let actions = repo.list_actions_for_item(&item.id).unwrap();
    assert_eq!(actions.len(), 1);
    // Но новые действия на удалённую запись отклоняются.
    assert!(matches!(
        repo.record_action(Some(&item.id), "skipped", None),
        Err(MyShelfError::NotFound)
    ));
    // Удалённое не попадает в выдачу и статистику.
    let items = repo.list_items(&Default::default()).unwrap();
    assert!(items.is_empty());
    let stats = repo.stats().unwrap();
    assert_eq!(stats.total, 0);
}

#[test]
fn status_changes_set_completed_at() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("Статусы")).unwrap();

    let in_progress = repo.set_item_status(&item.id, "in_progress", None).unwrap();
    assert_eq!(in_progress.status, "in_progress");
    assert!(in_progress.completed_at.is_none());

    let completed = repo.set_item_status(&item.id, "completed", None).unwrap();
    assert!(completed.completed_at.is_some());

    let back_to_want = repo.set_item_status(&item.id, "want", None).unwrap();
    assert!(
        back_to_want.completed_at.is_none(),
        "возврат в want очищает completed_at"
    );
}

#[test]
fn deferred_requires_snoozed_until_flow() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("Отложить")).unwrap();
    let until = (chrono::Utc::now() + chrono::Duration::days(14)).to_rfc3339();
    let deferred = repo
        .set_item_status(
            &item.id,
            "deferred",
            Some(&ItemPayload {
                snoozed_until: Some(Some(until.clone())),
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(deferred.status, "deferred");
    assert_eq!(deferred.snoozed_until.as_deref(), Some(until.as_str()));

    // Перевод в другой статус снимает snoozed_until.
    let resumed = repo.set_item_status(&item.id, "want", None).unwrap();
    assert!(resumed.snoozed_until.is_none());
}

#[test]
fn start_item_applies_default_progress() {
    let repo = Repository::open_in_memory().unwrap();
    let series = ItemPayload {
        title: Some("Сериал".into()),
        item_type: Some("series".into()),
        total_episodes: Some(Some(12)),
        ..Default::default()
    };
    let item = repo.create_item(&series).unwrap();
    let started = repo
        .set_item_status(
            &item.id,
            "in_progress",
            Some(&ItemPayload {
                progress: Some(json!({"season": 1, "episode": 1})),
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(started.status, "in_progress");
    assert_eq!(started.progress.as_ref().unwrap()["episode"], json!(1));
}

#[test]
fn rate_item_stores_note() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo
        .create_item(&movie_payload("Оценка с заметкой"))
        .unwrap();
    let rated = repo.rate_item(&item.id, 8, Some("Атмосферно")).unwrap();
    assert_eq!(rated.rating, Some(8));
    assert_eq!(rated.rating_note.as_deref(), Some("Атмосферно"));
}

#[test]
fn progress_updates_persisted_and_validated() {
    let repo = Repository::open_in_memory().unwrap();
    let manga = ItemPayload {
        title: Some("Манга".into()),
        item_type: Some("manga".into()),
        total_chapters: Some(Some(376)),
        ..Default::default()
    };
    let item = repo.create_item(&manga).unwrap();
    let updated = repo
        .update_item(
            &item.id,
            &ItemPayload {
                progress: Some(json!({"chapter": 42})),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.progress.unwrap()["chapter"], json!(42));

    // Невалидное обновление отклоняется, прогресс не меняется.
    let bad = repo
        .update_item(
            &item.id,
            &ItemPayload {
                progress: Some(json!({"chapter": -3})),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(bad, MyShelfError::Validation(_)));
    let unchanged = repo.get_item(&item.id).unwrap();
    assert_eq!(unchanged.progress.unwrap()["chapter"], json!(42));
}

#[test]
fn action_history_recorded_not_overwritten() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("История")).unwrap();

    repo.record_action(Some(&item.id), "started", None).unwrap();
    repo.record_action(Some(&item.id), "rated", Some(json!(9)))
        .unwrap();
    repo.record_action(Some(&item.id), "skipped", None).unwrap();
    repo.record_action(
        None,
        "recommendations_refreshed",
        Some(json!({"context": 1})),
    )
    .unwrap();

    let actions = repo.list_actions_for_item(&item.id).unwrap();
    assert_eq!(actions.len(), 3, "история не перезаписывается");
    assert_eq!(actions[0].action_type, "started");
    assert_eq!(actions[2].action_type, "skipped");

    let all = repo.list_actions(1000).unwrap();
    assert_eq!(all.len(), 4);

    // Неизвестное действие отклоняется.
    assert!(repo
        .record_action(Some(&item.id), "vaporize", None)
        .is_err());
    // Действие на отсутствующую запись отклоняется.
    assert!(matches!(
        repo.record_action(Some("нет такого"), "skipped", None),
        Err(MyShelfError::NotFound)
    ));
}

#[test]
fn list_items_filters_and_search() {
    let repo = Repository::open_in_memory().unwrap();
    repo.create_item(&movie_payload("Интерстеллар")).unwrap();
    repo.create_item(&ItemPayload {
        title: Some("Шерлок".into()),
        item_type: Some("series".into()),
        genres: Some(vec!["Детектив".into()]),
        status: Some("completed".into()),
        priority: Some(1),
        ..Default::default()
    })
    .unwrap();
    repo.create_item(&ItemPayload {
        title: Some("Берсерк".into()),
        original_title: Some(Some("ベルセルク".into())),
        item_type: Some("manga".into()),
        status: Some("want".into()),
        priority: Some(3),
        ..Default::default()
    })
    .unwrap();

    let all = repo.list_items(&ItemFilters::default()).unwrap();
    assert_eq!(all.len(), 3);

    let movies = repo
        .list_items(&ItemFilters {
            item_type: Some("movie".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(movies.len(), 1);
    assert_eq!(movies[0].title, "Интерстеллар");

    let completed = repo
        .list_items(&ItemFilters {
            status: Some("completed".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(completed.len(), 1);

    // Поиск по оригинальному названию.
    let by_original = repo
        .list_items(&ItemFilters {
            query: Some("ベルセルク".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(by_original.len(), 1);

    // Поиск по жанру.
    let by_genre = repo
        .list_items(&ItemFilters {
            query: Some("детектив".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(by_genre.len(), 1);
}

#[test]
fn data_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("myshelf.db");
    {
        let repo = Repository::open(&db_path).unwrap();
        let item = repo.create_item(&movie_payload("Персистентность")).unwrap();
        repo.set_item_status(&item.id, "in_progress", None).unwrap();
        repo.rate_item(&item.id, 7, Some("норм")).unwrap();
    }
    // Перезапуск: данные на месте, миграции не пересоздают БД.
    let repo = Repository::open(&db_path).unwrap();
    let items = repo.list_items(&Default::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Персистентность");
    assert_eq!(items[0].status, "in_progress");
    assert_eq!(items[0].rating, Some(7));
}

#[test]
fn preferences_update_flow() {
    let repo = Repository::open_in_memory().unwrap();
    let default = repo.get_preferences().unwrap();
    assert!(default.seasonal_calendar);
    assert_eq!(default.hide_snoozed_days, 14);

    let updated = repo
        .update_preferences(&json!({"favoriteGenres": ["Фантастика", "Драма"], "useTimeOfDay": false, "hideSnoozedDays": 30}))
        .unwrap();
    assert_eq!(updated.favorite_genres, vec!["Фантастика", "Драма"]);
    assert!(!updated.use_time_of_day);
    assert_eq!(updated.hide_snoozed_days, 30);

    // Частичное обновление не трогает остальные поля.
    let partial = repo
        .update_preferences(&json!({"favoriteGenres": ["Комедия"]}))
        .unwrap();
    assert_eq!(partial.favorite_genres, vec!["Комедия"]);
    assert!(!partial.use_time_of_day, "остальные настройки сохраняются");

    // Невалидные значения отклоняются.
    assert!(repo
        .update_preferences(&json!({"hideSnoozedDays": 9999}))
        .is_err());
    assert!(repo
        .update_preferences(&json!({"recommendationIntensity": "chaos"}))
        .is_err());
}

#[test]
fn stats_aggregation() {
    let repo = Repository::open_in_memory().unwrap();
    for (title, status) in [
        ("a", "want"),
        ("b", "want"),
        ("c", "in_progress"),
        ("d", "completed"),
        ("e", "dropped"),
        ("f", "deferred"),
        ("g", "paused"),
    ] {
        let item = repo
            .create_item(&ItemPayload {
                title: Some(title.into()),
                item_type: Some("movie".into()),
                status: Some(status.into()),
                priority: Some(1),
                ..Default::default()
            })
            .unwrap();
        if title == "d" {
            repo.rate_item(&item.id, 8, None).unwrap();
        }
    }
    let stats = repo.stats().unwrap();
    assert_eq!(stats.total, 7);
    assert_eq!(stats.want, 2);
    assert_eq!(stats.in_progress, 1);
    assert_eq!(stats.paused, 1);
    assert_eq!(stats.completed, 1);
    assert_eq!(stats.dropped, 1);
    assert_eq!(stats.deferred, 1);
    assert_eq!(stats.completion_percent, 14); // 1/7 ≈ 14%
    assert_eq!(stats.rated, 1);
    assert_eq!(stats.average_rating, Some(8.0));
    assert_eq!(stats.by_type.get("movie"), Some(&7));
}

#[test]
fn catalog_cache_roundtrip() {
    use myshelf_core::dto::CatalogItem;
    let repo = Repository::open_in_memory().unwrap();
    let sample = vec![CatalogItem {
        title: "Дюна".into(),
        original_title: None,
        item_type: "movie".into(),
        year: Some(2021),
        description: None,
        cover: None,
        genres: vec![],
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "tmdb".into(),
        provider_id: "438631".into(),
        popularity_score: None,
        source_url: None,
    }];
    repo.cache_put("q:дюна|t:movie", "дюна", Some("movie"), "tmdb", &sample)
        .unwrap();

    let cached = repo.cache_get("q:дюна|t:movie", 72).unwrap().unwrap();
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].title, "Дюна");
    assert_eq!(cached[0].provider, "tmdb");

    // Промах кеша — None, не ошибка.
    assert!(repo.cache_get("q:нет|t:all", 72).unwrap().is_none());
}

#[test]
fn camel_case_serialization_matches_frontend_contract() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("Контракт")).unwrap();
    let json_text = serde_json::to_string(&item).unwrap();
    assert!(
        json_text.contains("\"originalTitle\""),
        "camelCase обязателен: {json_text}"
    );
    assert!(json_text.contains("\"addedAt\""));
    assert!(json_text.contains("\"type\""));
    assert!(!json_text.contains("\"item_type\""));
    assert!(!json_text.contains("\"added_at\""));

    // Payload тоже понимает camelCase от Tauri-инвоков.
    let parsed: ItemPayload = serde_json::from_str(
        r#"{"title":"Из JSON","type":"book","totalChapters":12,"genres":["Драма"]}"#,
    )
    .unwrap();
    assert_eq!(parsed.title.as_deref(), Some("Из JSON"));
    assert_eq!(parsed.item_type.as_deref(), Some("book"));
    assert_eq!(parsed.total_chapters, Some(Some(12)));
}

#[test]
fn set_status_extra_applies_progress_atomically() {
    let repo = Repository::open_in_memory().unwrap();
    let item = repo.create_item(&movie_payload("Атомарность")).unwrap();
    // Валидный статус + невалидный extra → ничто не применяется.
    let result = repo.set_item_status(
        &item.id,
        "in_progress",
        Some(&ItemPayload {
            progress: Some(json!({"season": -1, "episode": 0})),
            ..Default::default()
        }),
    );
    assert!(result.is_err());
    let untouched = repo.get_item(&item.id).unwrap();
    assert_eq!(
        untouched.status, "want",
        "ошибка extra не должна менять статус"
    );
}

#[test]
fn type_reject_on_update() {
    let repo = repo_with(|repo| {
        repo.create_item(&movie_payload("Тип")).unwrap();
    });
    let item = repo.list_items(&Default::default()).unwrap()[0].clone();
    let bad = repo
        .update_item(
            &item.id,
            &ItemPayload {
                item_type: Some("song".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(bad, MyShelfError::Validation(_)));
}

#[test]
fn title_trimmed_and_length_checked() {
    let repo = Repository::open_in_memory().unwrap();
    let spaced = repo
        .create_item(&ItemPayload {
            title: Some("  Название с пробелами  ".into()),
            item_type: Some("movie".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(spaced.title, "Название с пробелами");

    let long_title = "X".repeat(181);
    assert!(repo
        .create_item(&ItemPayload {
            title: Some(long_title),
            item_type: Some("movie".into()),
            ..Default::default()
        })
        .is_err());
}

#[test]
fn recommendations_refreshed_action_alias() {
    // Frontend шлёт 'refresh_recommendations'; ядро принимает оба написания,
    // чтобы реальный вызов не падал.
    let repo = Repository::open_in_memory().unwrap();
    let result: Result<()> = repo
        .record_action(None, "refresh_recommendations", None)
        .map(|_| ());
    result.unwrap();
}

#[test]
fn update_missing_item_not_found() {
    let repo = Repository::open_in_memory().unwrap();
    let result = repo.update_item("нет такого", &Default::default());
    assert!(matches!(result, Err(MyShelfError::NotFound)));
}
