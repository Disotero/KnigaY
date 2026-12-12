//! Интеграционный тест API-контракта: сериализация аргументов команд
//! в том виде, в каком их присылает frontend `src/api.js` (camelCase JSON),
//! и десериализация ответов Rust в camelCase для UI.
//!
//! Это проверяет согласованность frontend ↔ myshelf-core без Tauri-рантайма
//! (Tauri передаёт аргументы инвоков как есть в serde).

use myshelf_core::advent::is_seasonal;
use myshelf_core::dto::*;
use myshelf_core::repository::Repository;
use serde_json::json;

fn repo() -> Repository {
    Repository::open_in_memory().expect("БД")
}

#[test]
fn command_contract_roundtrip() {
    let repo = repo();

    // create_item: payload в формате frontend-формы (PROMPT §4, §11).
    let payload: ItemPayload = serde_json::from_value(json!({
        "title": "Дюна: Часть вторая",
        "type": "movie",
        "year": 2024,
        "runtime": 166,
        "genres": ["Фантастика", "Приключения"],
        "description": "Продолжение экранизации романа Герберта.",
        "cover": "assets/poster-dune.svg",
        "sourceUrl": null,
        "priority": 3,
        "status": "want",
        "tags": []
    }))
    .expect("payload должен разбираться из camelCase JSON");
    let item = repo.create_item(&payload).expect("создание");
    assert_eq!(item.year, Some(2024));
    assert_eq!(item.priority, 3);

    // Ответ сериализуется в camelCase для UI.
    let response = serde_json::to_value(&item).expect("сериализация");
    assert!(response.get("originalTitle").is_some());
    assert!(response.get("addedAt").is_some());
    assert!(response.get("sourceUrl").is_some());
    assert_eq!(response["type"], "movie");

    // set_item_status: extra с прогрессом (кнопка «Начать» на сериале).
    let series: ItemPayload = serde_json::from_value(json!({
        "title": "Шерлок", "type": "series", "totalEpisodes": 13, "seasons": 4,
        "genres": ["Детектив"], "priority": 2, "status": "want", "tags": []
    }))
    .unwrap();
    let created = repo.create_item(&series).unwrap();
    let started = repo
        .set_item_status(
            &created.id,
            "in_progress",
            Some(
                &serde_json::from_value::<ItemPayload>(json!({
                    "progress": {"season": 1, "episode": 1}
                }))
                .unwrap(),
            ),
        )
        .expect("статус с прогрессом");
    assert_eq!(started.status, "in_progress");
    assert_eq!(started.progress.expect("progress")["season"], json!(1));

    // record_action: JS recordAction(item.id,'chosen') → {itemId, actionType, value}.
    repo.record_action(Some(&created.id), "chosen", None)
        .unwrap();
    let actions = repo.list_actions_for_item(&created.id).unwrap();
    assert_eq!(actions[0].action_type, "chosen");

    // rate_item: {id, rating, note}.
    let rated = repo.rate_item(&created.id, 9, Some("Великолепно")).unwrap();
    assert_eq!(rated.rating, Some(9));

    // update_item с частичным payload (сохранение прогресса из detail sheet):
    // только progress и status — остальные поля записи не затрагиваются.
    let partial: ItemPayload =
        serde_json::from_value(json!({"progress": {"season": 2, "episode": 3}})).unwrap();
    let updated = repo.update_item(&created.id, &partial).unwrap();
    assert_eq!(
        updated.title, "Шерлок",
        "частичное обновление не меняет title"
    );
    assert_eq!(updated.progress.unwrap()["episode"], json!(3));
    assert_eq!(
        updated.rating,
        Some(9),
        "частичное обновление не сбрасывает оценку"
    );

    // get_recommendations: context из currentContext() в app.js.
    let context: RecommendationContext = serde_json::from_value(json!({
        "timeMinutes": 60,
        "mood": "light",
        "localTime": "2026-12-11T21:00:00.000Z",
        "timeOfDay": "вечер"
    }))
    .expect("контекст должен разбираться");
    let recs = repo.recommendations(&context, 8).expect("рекомендации");
    assert!(!recs.is_empty());
    for rec in &recs {
        assert!(
            rec.recommendation_score.is_some(),
            "у каждой рекомендации есть score"
        );
        assert!(!rec.reason.as_deref().unwrap_or_default().is_empty());
        // camelCase в ответе.
        let value = serde_json::to_value(rec).unwrap();
        assert!(value.get("recommendationScore").is_some());
        assert!(value.get("reason").is_some());
    }

    // list_items: фильтр из api.js после правки — {itemType, status, query}.
    let filters: ItemFilters = serde_json::from_value(json!({
        "itemType": "series", "status": "all", "query": "шерлок"
    }))
    .expect("фильтр с itemType должен разбираться");
    let found = repo.list_items(&filters).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Шерлок");
}

#[test]
fn seasonal_contract_and_advent() {
    let repo = repo();
    let seasonal_payload: ItemPayload = serde_json::from_value(json!({
        "title": "Клаус", "type": "movie", "year": 2019,
        "genres": ["Анимация", "Семейный", "Рождество"],
        "tags": ["christmas", "new-year", "winter"],
        "priority": 3, "status": "want"
    }))
    .unwrap();
    let klaus = repo.create_item(&seasonal_payload).unwrap();
    assert!(is_seasonal(&klaus), "тег christmas делает запись сезонной");

    // get_seasonal_calendar: camelCase-поля ответа (новый контракт v2).
    let clock = myshelf_core::clock::Clock::Local;
    let events = repo.active_events_with_clock(&clock).unwrap();
    let calendar = repo.seasonal_calendar_with_clock(&clock, &events).unwrap();
    let value = serde_json::to_value(&calendar).unwrap();
    for key in [
        "active",
        "eventId",
        "eventName",
        "startDate",
        "endDate",
        "todaySlot",
        "eligibleCount",
        "days",
    ] {
        assert!(
            value.get(key).is_some(),
            "в ответе календаря должно быть поле {key}"
        );
    }
    if calendar.active {
        // EventDay: slot/item/locked/opened/isToday.
        let day_value = serde_json::to_value(&calendar.days[0]).unwrap();
        for key in ["slot", "item", "locked", "opened", "isToday"] {
            assert!(
                day_value.get(key).is_some(),
                "в дне календаря должно быть {key}"
            );
        }
    }

    // Bootstrap отдаёт список активных событий и пользовательские события.
    let bootstrap = repo.bootstrap().unwrap();
    let boot = serde_json::to_value(&bootstrap).unwrap();
    assert!(
        boot.get("activeEvents").is_some(),
        "activeEvents в bootstrap"
    );
    assert!(boot.get("userEvents").is_some(), "userEvents в bootstrap");
}

#[test]
fn backup_contract_frontend_shape() {
    // import_backup_json принимает JSON-строку, которую frontend читает
    // из выбранного пользователем файла. Формат — camelCase (Backup DTO).
    let repo = repo();
    let source = Repository::open_in_memory().unwrap();
    let created = source
        .create_item(
            &serde_json::from_value::<ItemPayload>(json!({
                "title": "Раунд", "type": "book", "pages": 500,
                "genres": ["Фэнтези"], "priority": 1, "status": "want"
            }))
            .unwrap(),
        )
        .unwrap();
    source.rate_item(&created.id, 8, None).unwrap();
    let json_text = source.export_backup().unwrap();

    // Структура backup-файла: version/app/items/preferences/actions/adventEntries.
    let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed["app"], "MyShelf");
    assert!(parsed["items"].as_array().unwrap().len() == 1);
    assert!(
        parsed.get("adventEntries").is_some(),
        "camelCase adventEntries"
    );

    let result = repo.import_backup(&json_text).expect("импорт");
    assert!(result.success);
    let value = serde_json::to_value(&result).unwrap();
    assert!(value.get("importedItems").is_some());
    assert!(value.get("importedActions").is_some());
}

#[test]
fn preferences_contract_frontend_shape() {
    // update_preferences принимает patch из профиля:
    // {favoriteGenres: [...]} и {useTimeOfDay: bool}, {seasonalCalendar: bool}.
    let repo = repo();
    let updated = repo
        .update_preferences(&json!({"favoriteGenres": ["Фантастика", "Детектив"]}))
        .unwrap();
    assert_eq!(updated.favorite_genres.len(), 2);
    let value = serde_json::to_value(&updated).unwrap();
    for key in [
        "favoriteGenres",
        "favoriteTypes",
        "recommendationIntensity",
        "useTimeOfDay",
        "seasonalCalendar",
        "hideSnoozedDays",
    ] {
        assert!(value.get(key).is_some(), "в preferences должно быть {key}");
    }
}

#[test]
fn stats_contract_frontend_shape() {
    let repo = repo();
    repo.create_item(
        &serde_json::from_value::<ItemPayload>(json!({
            "title": "Статистика", "type": "video", "priority": 2, "status": "want"
        }))
        .unwrap(),
    )
    .unwrap();
    let stats = repo.stats().unwrap();
    let value = serde_json::to_value(&stats).unwrap();
    for key in [
        "total",
        "want",
        "inProgress",
        "completed",
        "completionPercent",
    ] {
        assert!(value.get(key).is_some(), "в stats должно быть {key}");
    }
}

#[test]
fn event_payload_and_tag_commands_contract() {
    // create_user_event/update_user_event принимают EventPayload из app.js:
    // camelCase-поля формы события, включая критерии отбора и itemTypes.
    let payload: EventPayload = serde_json::from_value(json!({
        "name": "Марафон ужасов",
        "description": "Неделя хорроров",
        "startDate": "2026-10-24",
        "days": 8,
        "annual": true,
        "priority": 70,
        "tags": ["halloween", "horror"],
        "genres": ["Ужасы"],
        "keywords": [],
        "itemTypes": ["movie", "series"]
    }))
    .expect("EventPayload должен разбираться из camelCase JSON");
    assert_eq!(payload.start_date, "2026-10-24");
    assert_eq!(payload.item_types, vec!["movie", "series"]);

    let repo = repo();
    let id = repo
        .create_user_event(
            &payload.name,
            &payload.description,
            &payload.start_date,
            payload.days,
            payload.annual,
            payload.priority,
            &payload.tags,
            &payload.genres,
            &payload.keywords,
            &payload.item_types,
        )
        .unwrap();
    let events = repo.list_user_events().unwrap();
    let created = events.iter().find(|event| event.id == id).unwrap();
    assert_eq!(created.tags, vec!["halloween", "horror"]);
    assert_eq!(created.item_types, vec!["movie", "series"]);
    let event_value = serde_json::to_value(created).unwrap();
    assert!(event_value.get("startDate").is_some());
    assert!(event_value.get("itemTypes").is_some());

    // Теги: список/переименование/удаление меняют все произведения сразу.
    let item = repo
        .create_item(
            &serde_json::from_value::<ItemPayload>(json!({
                "title": "Хэллоуин", "type": "movie",
                "tags": ["halloween", "cozy"], "status": "want"
            }))
            .unwrap(),
        )
        .unwrap();
    let tags = repo.list_tags().unwrap();
    assert!(tags
        .iter()
        .any(|tag| tag.name == "halloween" && tag.count == 1));
    let tag_value = serde_json::to_value(&tags[0]).unwrap();
    assert!(tag_value.get("count").is_some());
    assert_eq!(repo.rename_tag("halloween", "хэллоуин").unwrap(), 1);
    assert!(repo
        .list_items(&ItemFilters::default())
        .unwrap()
        .iter()
        .find(|entry| entry.id == item.id)
        .unwrap()
        .tags
        .contains(&"хэллоуин".to_string()));
    assert_eq!(repo.delete_tag("cozy").unwrap(), 1);
}

#[test]
fn demo_disabled_payload_shares_camel_case() {
    // Frontend в demo-режиме шлёт те же имена полей, что и в Tauri:
    // проверяем, что Payload и MediaItem сериализуются одинаково по ключам
    // (консистентность обоих режимов одного адаптера api.js).
    let payload = ItemPayload {
        title: Some("Проверка".into()),
        item_type: Some("movie".into()),
        ..Default::default()
    };
    let p = serde_json::to_value(&payload).unwrap();
    assert!(
        p.get("type").is_some(),
        "payload использует type, не item_type"
    );
    assert!(p.get("totalChapters").is_some());
    assert!(p.get("externalProvider").is_some());
}
