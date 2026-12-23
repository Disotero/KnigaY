//! Умные коллекции (Этап G): сохранённые фильтры, автоматически обновляющиеся
//! вместе с библиотекой. Правила считаются в момент запроса, поэтому подборка
//! всегда актуальна. Ручные коллекции (миграция 4) продолжают работать как
//! раньше — их порядок и состав не затрагиваются.
//!
//! Правила (любая комбинация, внутри правила — «любое совпадение»):
//! - `tags` — теги произведений;
//! - `genres` — жанры;
//! - `types` — типы медиа;
//! - `statuses` — статусы (незавершённые, отложенные и т.д.);
//! - `minRating` — личная оценка не ниже;
//! - `unwatched` — ещё не просмотренные/не завершённые;
//! - `staleDays` — без взаимодействия дольше N дней (давно отложенные);
//! - `minPercent`/`maxPercent` — границы прогресса.

use crate::dto::{MediaItem, SmartCollection, SmartCollectionInput, SmartCollectionRules};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use chrono::{DateTime, Utc};
use rusqlite::params;

const MAX_NAME_LENGTH: usize = 80;

impl Repository {
    /// Все умные коллекции с актуальным числом совпадений.
    pub fn list_smart_collections(&self) -> Result<Vec<SmartCollection>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, rules_json, position, created_at, updated_at
             FROM smart_collections ORDER BY position, name",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>("id")?,
                    row.get::<_, String>("name")?,
                    row.get::<_, Option<String>>("description")?,
                    row.get::<_, String>("rules_json")?,
                    row.get::<_, i64>("position")?,
                    row.get::<_, String>("created_at")?,
                    row.get::<_, String>("updated_at")?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        Ok(rows
            .into_iter()
            .map(
                |(id, name, description, rules_json, position, created_at, updated_at)| {
                    let rules: SmartCollectionRules =
                        serde_json::from_str(&rules_json).unwrap_or_default();
                    let item_count =
                        items.iter().filter(|i| matches_rules(&rules, i)).count() as i64;
                    SmartCollection {
                        id,
                        name,
                        description,
                        rules,
                        position,
                        item_count,
                        created_at,
                        updated_at,
                    }
                },
            )
            .collect())
    }

    /// Совпадения умной коллекции на текущей библиотеке.
    pub fn get_smart_collection_items(&self, id: &str) -> Result<Vec<MediaItem>> {
        let rules = self.smart_collection_rules(id)?;
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        Ok(items
            .into_iter()
            .filter(|item| matches_rules(&rules, item))
            .collect())
    }

    /// Имя занято другой умной коллекцией? Сравнение без учёта регистра
    /// по правилам Unicode (SQL LOWER знает только ASCII).
    fn smart_collection_name_taken(&self, name: &str, except_id: Option<&str>) -> Result<bool> {
        let mut stmt = self
            .conn()
            .prepare("SELECT id, name FROM smart_collections")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (id, existing) in rows {
            if except_id.map(|e| e == id).unwrap_or(false) {
                continue;
            }
            if existing.to_lowercase() == name.to_lowercase() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn smart_collection_rules(&self, id: &str) -> Result<SmartCollectionRules> {
        let mut stmt = self
            .conn()
            .prepare("SELECT rules_json FROM smart_collections WHERE id = ?1")?;
        let rules_json: String =
            stmt.query_row(params![id], |row| row.get(0))
                .map_err(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                    other => other.into(),
                })?;
        serde_json::from_str(&rules_json)
            .map_err(|e| MyShelfError::Database(format!("правила коллекции повреждены: {e}")))
    }

    /// Создание умной коллекции; имя уникально среди умных (ручные —
    /// отдельное пространство имён).
    pub fn create_smart_collection(&self, input: &SmartCollectionInput) -> Result<SmartCollection> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(MyShelfError::Validation(
                "Название коллекции не может быть пустым".into(),
            ));
        }
        if name.chars().count() > MAX_NAME_LENGTH {
            return Err(MyShelfError::Validation(format!(
                "Название длиннее {MAX_NAME_LENGTH} символов"
            )));
        }
        validate_rules(&input.rules)?;
        if self.smart_collection_name_taken(name, None)? {
            return Err(MyShelfError::Validation(
                "Умная коллекция с таким именем уже есть".into(),
            ));
        }
        let now_ts = Utc::now().to_rfc3339();
        let id = crate::repository::new_id("smart");
        let position: i64 = self
            .conn()
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM smart_collections",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        self.conn().execute(
            "INSERT INTO smart_collections (id, name, description, rules_json, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                id,
                name,
                input.description,
                serde_json::to_string(&input.rules)?,
                position,
                now_ts
            ],
        )?;
        let rules = input.rules.clone();
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let item_count = items.iter().filter(|i| matches_rules(&rules, i)).count() as i64;
        Ok(SmartCollection {
            id,
            name: name.to_string(),
            description: input.description.clone(),
            rules,
            position,
            item_count,
            created_at: now_ts.clone(),
            updated_at: now_ts,
        })
    }

    pub fn update_smart_collection(&self, id: &str, input: &SmartCollectionInput) -> Result<()> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(MyShelfError::Validation(
                "Название коллекции не может быть пустым".into(),
            ));
        }
        validate_rules(&input.rules)?;
        if self.smart_collection_name_taken(name, Some(id))? {
            return Err(MyShelfError::Validation(
                "Умная коллекция с таким именем уже есть".into(),
            ));
        }
        let changed = self.conn().execute(
            "UPDATE smart_collections SET name = ?2, description = ?3, rules_json = ?4,
                updated_at = ?5 WHERE id = ?1",
            params![
                id,
                name,
                input.description,
                serde_json::to_string(&input.rules)?,
                Utc::now().to_rfc3339()
            ],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        Ok(())
    }

    pub fn delete_smart_collection(&self, id: &str) -> Result<bool> {
        let changed = self
            .conn()
            .execute("DELETE FROM smart_collections WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }
}

/// Валидация правил: диапазоны процентов, положительные дни, корректные
/// статусы и типы.
fn validate_rules(rules: &SmartCollectionRules) -> Result<()> {
    if let Some(min) = rules.min_percent {
        if !(0..=100).contains(&min) {
            return Err(MyShelfError::Validation("minPercent — от 0 до 100".into()));
        }
    }
    if let Some(max) = rules.max_percent {
        if !(0..=100).contains(&max) {
            return Err(MyShelfError::Validation("maxPercent — от 0 до 100".into()));
        }
    }
    if let (Some(min), Some(max)) = (rules.min_percent, rules.max_percent) {
        if min > max {
            return Err(MyShelfError::Validation(
                "minPercent не может быть больше maxPercent".into(),
            ));
        }
    }
    if let Some(days) = rules.stale_days {
        if days <= 0 {
            return Err(MyShelfError::Validation(
                "staleDays — положительное число дней".into(),
            ));
        }
    }
    if let Some(rating) = rules.min_rating {
        if !(1..=10).contains(&rating) {
            return Err(MyShelfError::Validation("minRating — от 1 до 10".into()));
        }
    }
    for status in &rules.statuses {
        if !crate::dto::is_valid_status(status) {
            return Err(MyShelfError::Validation(format!(
                "Неизвестный статус: {status}"
            )));
        }
    }
    for item_type in &rules.types {
        if !crate::dto::is_valid_item_type(item_type) {
            return Err(MyShelfError::Validation(format!(
                "Неизвестный тип произведения: {item_type}"
            )));
        }
    }
    Ok(())
}

/// Честный процент прогресса записи (как в разделе «Продолжить»).
fn progress_percent(item: &MediaItem) -> Option<i64> {
    let progress = item.progress.as_ref()?;
    match item.item_type.as_str() {
        "book" => progress
            .get("percent")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                let page = progress.get("page").and_then(|v| v.as_i64())?;
                let total = item.pages?;
                if total > 0 {
                    Some(((page * 100) / total).clamp(0, 100))
                } else {
                    None
                }
            }),
        "manga" => {
            let chapter = progress.get("chapter").and_then(|v| v.as_i64())?;
            let total = item.total_chapters?;
            if total > 0 {
                Some(((chapter * 100) / total).clamp(0, 100))
            } else {
                None
            }
        }
        "series" | "anime" => {
            let episode = progress.get("episode").and_then(|v| v.as_i64())?;
            let total = item.total_episodes?;
            if total > 0 {
                Some(((episode * 100) / total).clamp(0, 100))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_finished(item: &MediaItem) -> bool {
    if item.status == "completed" {
        return true;
    }
    item.progress
        .as_ref()
        .and_then(|p| p.get("watched"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Совпадение записи с правилами: каждое заданное правило должно выполниться;
/// внутри правила списков — любое совпадение.
fn matches_rules(rules: &SmartCollectionRules, item: &MediaItem) -> bool {
    if !rules.tags.is_empty()
        && !item
            .tags
            .iter()
            .any(|t| rules.tags.iter().any(|r| r.eq_ignore_ascii_case(t)))
    {
        return false;
    }
    if !rules.genres.is_empty()
        && !item
            .genres
            .iter()
            .any(|g| rules.genres.iter().any(|r| r.eq_ignore_ascii_case(g)))
    {
        return false;
    }
    if !rules.types.is_empty() && !rules.types.iter().any(|t| *t == item.item_type) {
        return false;
    }
    if !rules.statuses.is_empty() && !rules.statuses.iter().any(|s| *s == item.status) {
        return false;
    }
    if let Some(min_rating) = rules.min_rating {
        if item.rating.unwrap_or(0) < min_rating {
            return false;
        }
    }
    if rules.unwatched.unwrap_or(false) && is_finished(item) {
        return false;
    }
    if let Some(days) = rules.stale_days {
        let stale = item
            .last_interaction_at
            .as_deref()
            .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
            .map(|t| Utc::now().signed_duration_since(t) > chrono::Duration::days(days))
            .unwrap_or(false);
        if !stale {
            return false;
        }
    }
    let wants_percent = rules.min_percent.is_some() || rules.max_percent.is_some();
    if wants_percent {
        let Some(percent) = progress_percent(item) else {
            return false;
        };
        if let Some(min) = rules.min_percent {
            if percent < min {
                return false;
            }
        }
        if let Some(max) = rules.max_percent {
            if percent > max {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
pub mod tests {
    use crate::dto::{ItemPayload, SmartCollectionInput, SmartCollectionRules};
    use crate::repository::tests::repo_with;
    use serde_json::json;

    fn item(title: &str, kind: &str, genres: &[&str], tags: &[&str]) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some(kind.into()),
            genres: Some(genres.iter().map(|s| s.to_string()).collect()),
            tags: Some(tags.iter().map(|s| s.to_string()).collect()),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    /// Правила по тегам, жанрам и типам; коллекция автоматически обновляется
    /// при изменении библиотеки; ручные коллекции не затронуты.
    #[test]
    fn smart_collection_rules_and_auto_update() {
        let repo = repo_with(|repo| {
            let a = repo
                .create_item(&item("Зимний фильм", "movie", &["Комедия"], &["winter"]))
                .unwrap();
            let b = repo
                .create_item(&item("Летний фильм", "movie", &["Драма"], &["summer"]))
                .unwrap();
            repo.create_item(&item("Книга", "book", &["Комедия"], &["winter"]))
                .unwrap();

            let smart = repo
                .create_smart_collection(&SmartCollectionInput {
                    name: "Зимние фильмы".into(),
                    description: Some("Фильмы с тегом winter".into()),
                    rules: SmartCollectionRules {
                        tags: vec!["winter".into()],
                        types: vec!["movie".into()],
                        ..Default::default()
                    },
                })
                .unwrap();
            assert_eq!(smart.item_count, 1);

            let items = repo.get_smart_collection_items(&smart.id).unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].id, a.id);
            assert!(items.iter().all(|i| i.id != b.id), "чужой тег не входит");

            // Автообновление: новая запись с тегом попадает в подборку.
            let c = repo
                .create_item(&item("Ещё зимний", "movie", &["Драма"], &["Winter"]))
                .unwrap();
            let updated_items = repo.get_smart_collection_items(&smart.id).unwrap();
            assert_eq!(updated_items.len(), 2, "тег совпадает без учёта регистра");
            assert!(updated_items.iter().any(|i| i.id == c.id));

            // Ручные коллекции продолжают работать.
            let manual = repo
                .create_collection(&crate::dto::CollectionInput {
                    name: "Ручная".into(),
                    description: None,
                    cover: None,
                })
                .unwrap();
            repo.add_item_to_collection(&manual.id, &a.id).unwrap();
            assert_eq!(repo.get_collection(&manual.id).unwrap().items.len(), 1);
            assert_eq!(repo.list_collections().unwrap().len(), 1);
        });
    }

    /// Незавершённые, лучшие оценки, давно отложенные, прогресс-границы.
    #[test]
    fn smart_collection_status_rating_progress_rules() {
        let repo = repo_with(|repo| {
            let started = repo
                .create_item(&item("Начатое", "series", &[], &[]))
                .unwrap();
            repo.start_item(&started.id, None).unwrap();
            repo.update_progress(&started.id, json!({"season": 1, "episode": 5}))
                .unwrap();

            let toprated = repo.create_item(&item("Топ", "movie", &[], &[])).unwrap();
            repo.complete_item(&toprated.id).unwrap();
            repo.rate_item(&toprated.id, 9, None).unwrap();

            let half = repo
                .create_item(&ItemPayload {
                    title: Some("Половина книги".into()),
                    item_type: Some("book".into()),
                    genres: Some(vec![]),
                    tags: Some(vec![]),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    pages: Some(Some(200)),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(&half.id, json!({"page": 100}))
                .unwrap();
        });
        // Незавершённые.
        let unfinished = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Незавершённые".into(),
                description: None,
                rules: SmartCollectionRules {
                    statuses: vec!["in_progress".into(), "paused".into()],
                    ..Default::default()
                },
            })
            .unwrap();
        let unfinished_items = repo.get_smart_collection_items(&unfinished.id).unwrap();
        assert_eq!(unfinished_items.len(), 2);

        // Лучшие оценки.
        let best = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Лучшее".into(),
                description: None,
                rules: SmartCollectionRules {
                    min_rating: Some(8),
                    ..Default::default()
                },
            })
            .unwrap();
        let best_items = repo.get_smart_collection_items(&best.id).unwrap();
        assert_eq!(best_items.len(), 1);
        assert_eq!(best_items[0].title, "Топ");

        // Прогресс: 40–60%.
        let mid = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Середина".into(),
                description: None,
                rules: SmartCollectionRules {
                    min_percent: Some(40),
                    max_percent: Some(60),
                    ..Default::default()
                },
            })
            .unwrap();
        let mid_items = repo.get_smart_collection_items(&mid.id).unwrap();
        assert_eq!(mid_items.len(), 1);
        assert_eq!(mid_items[0].title, "Половина книги");

        // Ещё не просмотренные: завершённые не входят.
        let unwatched = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Не просмотрено".into(),
                description: None,
                rules: SmartCollectionRules {
                    unwatched: Some(true),
                    ..Default::default()
                },
            })
            .unwrap();
        let unwatched_items = repo.get_smart_collection_items(&unwatched.id).unwrap();
        assert!(unwatched_items.iter().all(|i| i.title != "Топ"));
    }

    /// Валидация: пустое имя, дубль имени, некорректные правила.
    #[test]
    fn smart_collection_validation() {
        let repo = repo_with(|_repo| {});
        assert!(repo
            .create_smart_collection(&SmartCollectionInput {
                name: "  ".into(),
                description: None,
                rules: SmartCollectionRules::default(),
            })
            .is_err());
        let good = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Х".into(),
                description: None,
                rules: SmartCollectionRules {
                    min_percent: Some(50),
                    max_percent: Some(30),
                    ..Default::default()
                },
            })
            .is_err();
        assert!(good, "minPercent > maxPercent отклоняется");
        let repo2 = repo_with(|_repo| {});
        repo2
            .create_smart_collection(&SmartCollectionInput {
                name: "Дубль".into(),
                description: None,
                rules: SmartCollectionRules::default(),
            })
            .unwrap();
        assert!(repo2
            .create_smart_collection(&SmartCollectionInput {
                name: "дубль".into(),
                description: None,
                rules: SmartCollectionRules::default(),
            })
            .is_err());
        assert!(repo2
            .create_smart_collection(&SmartCollectionInput {
                name: "Другое".into(),
                description: None,
                rules: SmartCollectionRules {
                    statuses: vec!["mystery".into()],
                    ..Default::default()
                },
            })
            .is_err());
    }

    /// Обновление и удаление умной коллекции.
    #[test]
    fn smart_collection_update_and_delete() {
        let repo = repo_with(|_repo| {});
        let smart = repo
            .create_smart_collection(&SmartCollectionInput {
                name: "Старое имя".into(),
                description: None,
                rules: SmartCollectionRules {
                    types: vec!["movie".into()],
                    ..Default::default()
                },
            })
            .unwrap();
        repo.update_smart_collection(
            &smart.id,
            &SmartCollectionInput {
                name: "Новое имя".into(),
                description: Some("Обновлено".into()),
                rules: SmartCollectionRules {
                    types: vec!["book".into()],
                    ..Default::default()
                },
            },
        )
        .unwrap();
        let listed = repo.list_smart_collections().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Новое имя");
        assert_eq!(listed[0].rules.types, vec!["book".to_string()]);
        assert!(repo.delete_smart_collection(&smart.id).unwrap());
        assert!(repo.list_smart_collections().unwrap().is_empty());
    }
}
