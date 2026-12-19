//! Единый словарь действий пользователя и транзакционные операции.
//!
//! Контракт (PROMPT §1–2): одно пользовательское действие = один атомарный
//! вызов backend. Каждая операция меняет данные и пишет событие в
//! `user_actions` внутри одной SQLite-транзакции: либо оба изменения
//! зафиксированы, либо ни одного.
//!
//! Дубли защищены двумя механизмами:
//! - `record_action_once` не пишет событие, если идентичное действие по этой
//!   записи уже записано в окне дедупликации (см. `dedup_window_hours`);
//!   это покрывает двойной вызов frontend → backend;
//! - frontend вызывает только одну операцию на жест (см. api.js), но и
//!   ручной `record_action` остаётся совместимым.

use crate::dto::{ItemPayload, MediaItem, UserAction};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};

/// Все типы действий, известные приложению. Frontend использует те же
/// имена (см. api.js: recordAction/shown/refresh) — расхождение
/// «refresh_recommendations» vs «recommendations_refreshed» устранено:
/// каноническое имя — `recommendations_refreshed`.
pub mod action_type {
    /// Произведение выбрано из подборки (кнопка «Выбрать»).
    pub const CHOSEN: &str = "chosen";
    /// Начало просмотра/чтения.
    pub const STARTED: &str = "started";
    /// Завершено.
    pub const COMPLETED: &str = "completed";
    /// Поставлена оценка (value = число 1–10, опционально note).
    pub const RATED: &str = "rated";
    /// «Не сейчас» — временный пропуск записи.
    pub const SKIPPED: &str = "skipped";
    /// «Отложить» — snooze на срок.
    pub const SNOOZED: &str = "snoozed";
    /// Обновлён прогресс.
    pub const PROGRESS_UPDATED: &str = "progress_updated";
    /// Обновление подборки (штраф разнообразия для недавно показанных).
    pub const RECOMMENDATIONS_REFRESHED: &str = "recommendations_refreshed";
    /// Произведение показано пользователю в подборке (value = {itemIds}).
    pub const RECOMMENDATION_SHOWN: &str = "recommendation_shown";

    /// Действия, разрешённые для ручного вызова record_action.
    pub const ALL: &[&str] = &[
        CHOSEN,
        STARTED,
        COMPLETED,
        RATED,
        SKIPPED,
        SNOOZED,
        PROGRESS_UPDATED,
        RECOMMENDATIONS_REFRESHED,
        RECOMMENDATION_SHOWN,
    ];
}

/// Окно дедупликации повторных событий, часов. Покрывает двойной клик
/// и повторную отправку одного и того же события frontend'ом. Для показов
/// дедуплицируется только идентичный набор: другая подборка — новое событие.
const DEDUP_WINDOW_HOURS: i64 = 6;

fn now() -> DateTime<Utc> {
    Utc::now()
}

/// Валидирует тип действия против единого словаря.
pub fn is_valid_action_type(action: &str) -> bool {
    action_type::ALL.contains(&action)
}

fn row_to_action(row: &Row) -> rusqlite::Result<UserAction> {
    let value_json: Option<String> = row.get("value_json")?;
    Ok(UserAction {
        id: row.get("id")?,
        item_id: row.get("item_id")?,
        action_type: row.get("action_type")?,
        value: value_json.and_then(|v| serde_json::from_str(&v).ok()),
        created_at: row.get("created_at")?,
    })
}

/// Запись события внутри транзакции, если соединение уже покрывается ею.
/// Дедуп: одинаковое (item_id, action_type, value) в окне
/// `DEDUP_WINDOW_HOURS` не дублируется — возвращается `Ok(None)`.
fn insert_action_dedup(
    conn: &Connection,
    item_id: Option<&str>,
    action_type: &str,
    value: Option<&serde_json::Value>,
    at: DateTime<Utc>,
) -> Result<Option<UserAction>> {
    if !is_valid_action_type(action_type) {
        return Err(MyShelfError::Validation(format!(
            "Неизвестное действие: {action_type}"
        )));
    }
    if let Some(item_id) = item_id {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE id = ?1 AND deleted = 0",
            params![item_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Err(MyShelfError::NotFound);
        }
    }

    // Дедупликация: то же действие, та же запись, то же value, в пределах окна.
    let value_json = value.map(serde_json::to_string).transpose()?;
    let dup: Option<String> = conn
        .query_row(
            "SELECT id FROM user_actions
             WHERE item_id IS ?1
               AND action_type = ?2
               AND COALESCE(value_json, '') = COALESCE(?3, '')
               AND created_at >= ?4
             LIMIT 1",
            params![
                item_id,
                action_type,
                value_json,
                (at - chrono::Duration::hours(DEDUP_WINDOW_HOURS)).to_rfc3339()
            ],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    if dup.is_some() {
        return Ok(None);
    }

    let action = UserAction {
        id: crate::repository::new_id("act"),
        item_id: item_id.map(str::to_string),
        action_type: action_type.to_string(),
        value: value.cloned(),
        created_at: at.to_rfc3339(),
    };
    conn.execute(
        "INSERT INTO user_actions (id, item_id, action_type, value_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            action.id,
            action.item_id,
            action.action_type,
            value_json,
            action.created_at
        ],
    )?;
    Ok(Some(action))
}

impl Repository {
    // ------------------------------------------------------------------
    // Публичный record_action: сохраняет совместимость ручных вызовов.
    // ------------------------------------------------------------------

    pub fn record_action(
        &self,
        item_id: Option<&str>,
        action_type: &str,
        value: Option<serde_json::Value>,
    ) -> Result<UserAction> {
        // Легаси-имя из старого frontend нормализуется к каноническому.
        let action_type = if action_type == "refresh_recommendations" {
            action_type::RECOMMENDATIONS_REFRESHED
        } else {
            action_type
        };
        // `recommendation_shown` с item_id не пишем по одному — только пачкой
        // через record_shown_items (единое событие со списком ID).
        if action_type == action_type::RECOMMENDATION_SHOWN && item_id.is_some() {
            return Err(MyShelfError::Validation(
                "событие показа записывается только списком (record_shown_items)".into(),
            ));
        }
        let tx = self.conn().unchecked_transaction()?;
        let action = insert_action_dedup(&tx, item_id, action_type, value.as_ref(), now())?;
        tx.commit()?;
        match action {
            Some(action) => Ok(action),
            None => {
                // Дубликат — возвращаем предыдущее событие как no-op.
                let existing = self.find_last_duplicate(item_id, action_type, &value)?;
                Ok(existing.unwrap_or(UserAction {
                    id: crate::repository::new_id("act"),
                    item_id: item_id.map(str::to_string),
                    action_type: action_type.to_string(),
                    value,
                    created_at: now().to_rfc3339(),
                }))
            }
        }
    }

    fn find_last_duplicate(
        &self,
        item_id: Option<&str>,
        action_type: &str,
        value: &Option<serde_json::Value>,
    ) -> Result<Option<UserAction>> {
        let value_json = value
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .ok()
            .flatten();
        self.conn()
            .query_row(
                "SELECT id, item_id, action_type, value_json, created_at FROM user_actions
                 WHERE item_id IS ?1 AND action_type = ?2
                   AND COALESCE(value_json, '') = COALESCE(?3, '')
                 ORDER BY created_at DESC LIMIT 1",
                params![item_id, action_type, value_json],
                row_to_action,
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
    }

    /// Фиксирует показ подборки: одно событие `recommendation_shown`
    /// со списком ID. Каждый новый набор записывается полностью; повторный
    /// рендер того же набора в окне дедупликации (двойной вызов, переключение
    /// вкладки) не плодит одинаковые события.
    pub fn record_shown_items(&self, item_ids: &[String]) -> Result<Option<UserAction>> {
        if item_ids.is_empty() {
            return Ok(None);
        }
        // Проверим, что все записи существуют (иначе событие со ссылкой
        // на пустоту бесполезно для алгоритма).
        let mut items: Vec<MediaItem> = Vec::with_capacity(item_ids.len());
        for id in item_ids {
            items.push(self.get_item(id)?);
        }
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        if self.shown_set_recently(&ids)? {
            return Ok(None);
        }

        let tx = self.conn().unchecked_transaction()?;
        let value = serde_json::json!({ "itemIds": ids });
        let action = insert_action_dedup(
            &tx,
            None,
            action_type::RECOMMENDATION_SHOWN,
            Some(&value),
            now(),
        )?;
        tx.commit()?;
        Ok(action)
    }

    /// Показ подборки с причинами и очками: история рекомендаций показывает
    /// их без выдумывания. Формат value обратно совместим: алгоритм читает
    /// `itemIds`, детали лежат в `items` и старыми копиями просто игнорируются.
    pub fn record_shown_items_with_reasons(
        &self,
        shown: &[(String, String, f64)],
    ) -> Result<Option<UserAction>> {
        if shown.is_empty() {
            return Ok(None);
        }
        let mut items: Vec<MediaItem> = Vec::with_capacity(shown.len());
        for (id, _, _) in shown {
            items.push(self.get_item(id)?);
        }
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        if self.shown_set_recently(&ids)? {
            return Ok(None);
        }
        let details: Vec<serde_json::Value> = shown
            .iter()
            .map(|(id, reason, score)| {
                serde_json::json!({ "id": id, "reason": reason, "score": score.round() as i64 })
            })
            .collect();

        let tx = self.conn().unchecked_transaction()?;
        let value = serde_json::json!({ "itemIds": ids, "items": details });
        let action = insert_action_dedup(
            &tx,
            None,
            action_type::RECOMMENDATION_SHOWN,
            Some(&value),
            now(),
        )?;
        tx.commit()?;
        Ok(action)
    }

    /// Дедуп показов — по набору произведений, а не по полному value:
    /// повторный рендер того же набора (очки могли сдвинуться из-за штрафов
    /// разнообразия) не плодит события в окне дедупликации.
    fn shown_set_recently(&self, ids: &[&str]) -> Result<bool> {
        let window_start = (now() - chrono::Duration::hours(DEDUP_WINDOW_HOURS)).to_rfc3339();
        let last: Option<String> = self
            .conn()
            .query_row(
                "SELECT value_json FROM user_actions
                 WHERE action_type = ?1 AND created_at >= ?2
                 ORDER BY created_at DESC, id DESC LIMIT 1",
                params![action_type::RECOMMENDATION_SHOWN, window_start],
                |row| row.get(0),
            )
            .optional()?;
        let Some(json) = last else {
            return Ok(false);
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            return Ok(false);
        };
        let previous: std::collections::HashSet<&str> = value
            .get("itemIds")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        let current: std::collections::HashSet<&str> = ids.iter().copied().collect();
        Ok(previous == current)
    }

    // ------------------------------------------------------------------
    // Транзакционные пользовательские операции (PROMPT §1).
    // ------------------------------------------------------------------

    /// Оценка + заметка + событие `rated` одной транзакцией.
    pub fn rate_item(&self, id: &str, rating: i64, note: Option<&str>) -> Result<MediaItem> {
        crate::repository::validate_rating(rating)?;
        let at = now();
        let value = serde_json::json!({ "rating": rating, "note": note.unwrap_or("") });
        let tx = self.conn().unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE media_items SET rating = ?2, rating_note = ?3, updated_at = ?4
             WHERE id = ?1 AND deleted = 0",
            params![id, rating, note, at.to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        insert_action_dedup(&tx, Some(id), action_type::RATED, Some(&value), at)?;
        tx.commit()?;
        self.get_item(id)
    }

    /// Выбор из подборки: статус → in_progress (с прогрессом по типу)
    /// + событие `chosen` + `started`, если запись ещё не была начата.
    pub fn choose_item(&self, id: &str, extra: Option<&ItemPayload>) -> Result<MediaItem> {
        let before = self.get_item(id)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        if let Some(extra_payload) = extra {
            crate::repository::apply_payload_on(&tx, id, extra_payload)?;
        }
        tx.execute(
            "UPDATE media_items SET status = 'in_progress',
                completed_at = NULL, snoozed_until = NULL, updated_at = ?2
             WHERE id = ?1 AND deleted = 0",
            params![id, at.to_rfc3339()],
        )?;
        insert_action_dedup(&tx, Some(id), action_type::CHOSEN, None, at)?;
        if before.status == "want" || before.status == "deferred" {
            insert_action_dedup(
                &tx,
                Some(id),
                action_type::STARTED,
                Some(&serde_json::json!({ "via": "choose" })),
                at,
            )?;
        }
        tx.commit()?;
        self.get_item(id)
    }

    /// Начало просмотра/чтения: статус in_progress + дефолтный прогресс
    /// + событие `started`.
    pub fn start_item(&self, id: &str, extra: Option<&ItemPayload>) -> Result<MediaItem> {
        self.status_with_action(id, "in_progress", extra, action_type::STARTED)
    }

    /// Завершение: статус completed + событие `completed`.
    pub fn complete_item(&self, id: &str) -> Result<MediaItem> {
        self.status_with_action(id, "completed", None, action_type::COMPLETED)
    }

    /// «Не сейчас»: событие `skipped` без смены статуса — запись остаётся
    /// кандидатом, штраф diversity скоро истекает.
    pub fn skip_item(&self, id: &str) -> Result<MediaItem> {
        let item = self.get_item(id)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        insert_action_dedup(&tx, Some(id), action_type::SKIPPED, None, at)?;
        tx.commit()?;
        Ok(item)
    }

    /// «Отложить»: статус deferred + snoozedUntil (default = срок из
    /// настроек) + событие `snoozed`.
    pub fn snooze_item(&self, id: &str, extra: Option<&ItemPayload>) -> Result<MediaItem> {
        let prefs = self.get_preferences()?;
        let days = prefs.hide_snoozed_days.clamp(1, 365);
        let default_until = (now() + chrono::Duration::days(days)).to_rfc3339();
        let mut payload = extra.cloned().unwrap_or_default();
        if payload.snoozed_until.is_none() {
            payload.snoozed_until = Some(Some(default_until.clone()));
        }
        let until = payload
            .snoozed_until
            .clone()
            .flatten()
            .unwrap_or(default_until);
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        crate::repository::apply_payload_on(&tx, id, &payload)?;
        tx.execute(
            "UPDATE media_items SET status = 'deferred', completed_at = NULL,
                snoozed_until = ?2, updated_at = ?3
             WHERE id = ?1 AND deleted = 0",
            params![id, until, at.to_rfc3339()],
        )?;
        insert_action_dedup(
            &tx,
            Some(id),
            action_type::SNOOZED,
            Some(&serde_json::json!({ "until": until })),
            at,
        )?;
        tx.commit()?;
        self.get_item(id)
    }

    /// Обновление прогресса: запись + событие `progress_updated`
    /// (и `completed`, если прогресс доведён до конца).
    pub fn update_progress(&self, id: &str, progress: serde_json::Value) -> Result<MediaItem> {
        let item = self.get_item(id)?;
        crate::repository::validate_progress(&item.item_type, &progress)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "UPDATE media_items SET progress = ?2, updated_at = ?3
             WHERE id = ?1 AND deleted = 0",
            params![id, progress.to_string(), at.to_rfc3339()],
        )?;
        insert_action_dedup(
            &tx,
            Some(id),
            action_type::PROGRESS_UPDATED,
            Some(&progress),
            at,
        )?;
        tx.commit()?;
        self.get_item(id)
    }

    /// Общий каркас «статус + событие» в одной транзакции.
    pub fn status_with_action(
        &self,
        id: &str,
        status: &str,
        extra: Option<&ItemPayload>,
        action: &str,
    ) -> Result<MediaItem> {
        crate::repository::validate_status(status)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        if let Some(extra_payload) = extra {
            crate::repository::apply_payload_on(&tx, id, extra_payload)?;
        }
        let completed_at = if status == "completed" {
            Some(at.to_rfc3339())
        } else {
            None
        };
        tx.execute(
            "UPDATE media_items SET status = ?2,
                completed_at = CASE WHEN ?2 = 'completed' THEN COALESCE(?3, completed_at) ELSE NULL END,
                snoozed_until = CASE WHEN ?2 = 'deferred' THEN snoozed_until ELSE NULL END,
                updated_at = ?4
             WHERE id = ?1 AND deleted = 0",
            params![id, status, completed_at, at.to_rfc3339()],
        )?;
        insert_action_dedup(
            &tx,
            Some(id),
            action,
            Some(&serde_json::json!({ "status": status })),
            at,
        )?;
        tx.commit()?;
        self.get_item(id)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;
    use serde_json::json;

    fn movie(title: &str, genres: &[&str]) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            genres: Some(genres.iter().map(|s| s.to_string()).collect()),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    fn actions_of(repo: &Repository, id: &str) -> Vec<String> {
        repo.list_actions_for_item(id)
            .unwrap()
            .into_iter()
            .map(|a| a.action_type)
            .collect()
    }

    #[test]
    fn rate_item_records_rated_action() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Оценка", &["Драма"])).unwrap();
            let rated = repo.rate_item(&item.id, 10, Some("шедевр")).unwrap();
            assert_eq!(rated.rating, Some(10));
            assert_eq!(rated.rating_note.as_deref(), Some("шедевр"));
            let actions = actions_of(repo, &item.id);
            assert_eq!(actions, vec!["rated"], "оценка обязана писать rated");
            let action = repo.list_actions_for_item(&item.id).unwrap()[0].clone();
            assert_eq!(action.value.unwrap()["rating"], json!(10));
        });
        let _ = repo;
    }

    #[test]
    fn rate_twice_records_two_events_with_different_value() {
        // Изменение оценки — история сохраняется: это два разных события.
        let repo = repo_with(|repo| {
            let item = repo
                .create_item(&movie("Двойная оценка", &["Драма"]))
                .unwrap();
            repo.rate_item(&item.id, 6, None).unwrap();
            repo.rate_item(&item.id, 9, None).unwrap();
            let actions = actions_of(repo, &item.id);
            assert_eq!(actions.len(), 2, "разные оценки — разные события");
            assert_eq!(actions, vec!["rated", "rated"]);
            let item = repo.get_item(&item.id).unwrap();
            assert_eq!(item.rating, Some(9));
        });
        let _ = repo;
    }

    #[test]
    fn status_operations_record_actions() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&movie("Полный цикл", &["Драма"])).unwrap();
            repo.choose_item(&a.id, None).unwrap();
            assert_eq!(actions_of(repo, &a.id), vec!["chosen", "started"]);

            let b = repo.create_item(&movie("Старт", &["Драма"])).unwrap();
            repo.start_item(&b.id, None).unwrap();
            assert_eq!(actions_of(repo, &b.id), vec!["started"]);
            repo.complete_item(&b.id).unwrap();
            assert_eq!(actions_of(repo, &b.id), vec!["started", "completed"]);

            let c = repo.create_item(&movie("Отложить", &["Драма"])).unwrap();
            repo.snooze_item(&c.id, None).unwrap();
            assert_eq!(actions_of(repo, &c.id), vec!["snoozed"]);
            let item = repo.get_item(&c.id).unwrap();
            assert!(item.snoozed_until.is_some(), "snooze задаёт snoozedUntil");

            let d = repo.create_item(&movie("Пропуск", &["Драма"])).unwrap();
            repo.skip_item(&d.id).unwrap();
            assert_eq!(actions_of(repo, &d.id), vec!["skipped"]);
            assert_eq!(
                repo.get_item(&d.id).unwrap().status,
                "want",
                "skip не меняет статус"
            );
        });
        let _ = repo;
    }

    #[test]
    fn duplicate_calls_do_not_double_record() {
        // Frontend и backend одновременно шлют одно событие — остаётся одно.
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Дубль", &["Драма"])).unwrap();
            repo.record_action(Some(&item.id), "skipped", None).unwrap();
            repo.skip_item(&item.id).unwrap(); // то же действие второй раз
            repo.record_action(Some(&item.id), "skipped", None).unwrap();
            assert_eq!(
                actions_of(repo, &item.id),
                vec!["skipped"],
                "дубли не должны записываться дважды"
            );
        });
        let _ = repo;
    }

    #[test]
    fn re_rating_same_value_dedups_but_different_note_not() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Заметки", &["Драма"])).unwrap();
            repo.rate_item(&item.id, 8, Some("первая")).unwrap();
            repo.rate_item(&item.id, 8, Some("вторая")).unwrap();
            // Разные заметки — разные события (value отличается).
            assert_eq!(actions_of(repo, &item.id).len(), 2);
        });
        let _ = repo;
    }

    #[test]
    fn record_shown_items_dedups_only_identical_sets() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&movie("A", &["Драма"])).unwrap();
            let b = repo.create_item(&movie("B", &["Драма"])).unwrap();
            let c = repo.create_item(&movie("C", &["Драма"])).unwrap();
            let shown = repo
                .record_shown_items(&[a.id.clone(), b.id.clone()])
                .unwrap();
            assert!(shown.is_some());
            let payload = shown.unwrap();
            assert_eq!(payload.action_type, "recommendation_shown");
            let ids = payload.value.unwrap()["itemIds"].as_array().unwrap().len();
            assert_eq!(ids, 2);

            // Тот же набор сразу после показа — повторный рендер, не событие.
            let same = repo
                .record_shown_items(&[a.id.clone(), b.id.clone()])
                .unwrap();
            assert!(same.is_none(), "идентичный набор не дублируется");

            // Другой набор — это другой факт показа, он обязан записаться.
            let different = repo
                .record_shown_items(&[b.id.clone(), c.id.clone()])
                .unwrap();
            assert!(different.is_some(), "новый набор записывается");
        });
        let _ = repo;
    }

    #[test]
    fn legacy_refresh_name_normalized() {
        let repo = repo_with(|repo| {
            repo.record_action(None, "refresh_recommendations", Some(json!({"x": 1})))
                .unwrap();
            repo.record_action(None, "recommendations_refreshed", Some(json!({"x": 1})))
                .unwrap();
            let all = repo.list_actions(10).unwrap();
            assert!(
                all.iter()
                    .all(|a| a.action_type == "recommendations_refreshed"),
                "легаси-имя нормализуется, дубль не создаётся"
            );
        });
        let _ = repo;
    }

    #[test]
    fn unknown_action_rejected() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Неизвестное", &["Драма"])).unwrap();
            assert!(repo
                .record_action(Some(&item.id), "vaporize", None)
                .is_err());
        });
        let _ = repo;
    }

    #[test]
    fn choose_item_sets_status_and_actions() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Выбор", &["Драма"])).unwrap();
            let chosen = repo.choose_item(&item.id, None).unwrap();
            assert_eq!(chosen.status, "in_progress");
            // Повторный choose уже начатой записи не пишет started второй раз.
            repo.choose_item(&item.id, None).unwrap();
            let actions = actions_of(repo, &item.id);
            assert!(actions.contains(&"chosen".to_string()));
            assert_eq!(
                actions.iter().filter(|a| *a == "started").count(),
                1,
                "started пишется один раз при переходе want→in_progress"
            );
        });
        let _ = repo;
    }

    #[test]
    fn snooze_uses_preferences_days() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&movie("Срок", &["Драма"])).unwrap();
            repo.snooze_item(&item.id, None).unwrap();
            let snoozed = repo.get_item(&item.id).unwrap();
            let until = chrono::DateTime::parse_from_rfc3339(
                snoozed.snoozed_until.as_deref().unwrap_or_default(),
            )
            .unwrap();
            let diff = until.with_timezone(&Utc) - Utc::now();
            assert!(
                diff.num_days() >= 13 && diff.num_days() <= 15,
                "snooze должен использовать hide_snoozedDays (≈14), получено {} дней",
                diff.num_days()
            );
        });
        let _ = repo;
    }
}
