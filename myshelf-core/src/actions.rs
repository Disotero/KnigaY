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

use crate::dto::{ItemPayload, MediaItem, ProgressChange, UserAction};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::json;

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
    /// Явное «понравилось» (обратная связь рекомендациям, Этап C).
    pub const LIKED: &str = "liked";
    /// Явное «не понравилось».
    pub const DISLIKED: &str = "disliked";
    /// «Хочу посмотреть позже» — мягкая отсрочка без смены статуса.
    pub const WANT_LATER: &str = "want_later";
    /// «Не показывать это произведение повторно».
    pub const HIDDEN: &str = "hidden";
    /// «Не предлагать подобное» — жанры записи попадают в нежелательные.
    pub const DISLIKE_SIMILAR: &str = "dislike_similar";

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
        LIKED,
        DISLIKED,
        WANT_LATER,
        HIDDEN,
        DISLIKE_SIMILAR,
    ];
}

/// Окно дедупликации повторных событий, часов. Покрывает двойной клик
/// и повторную отправку одного и того же события frontend'ом. Для показов
/// дедуплицируется только идентичный набор: другая подборка — новое событие.
const DEDUP_WINDOW_HOURS: i64 = 6;

/// Значимое ли изменение прогресса: значения действительно отличаются
/// (частичные объекты сравниваются по фактическим ключам, null = отсутствие).
pub(crate) fn significant_progress_change(
    before: &Option<serde_json::Value>,
    after: &serde_json::Value,
) -> bool {
    let empty = serde_json::Map::new();
    let before_map = before
        .as_ref()
        .and_then(|v| v.as_object())
        .unwrap_or(&empty);
    let after_map = after.as_object().unwrap_or(&empty);
    // Убираем null-ключи из обеих сторон: null эквивалентен отсутствию.
    let clean = |map: &serde_json::Map<String, serde_json::Value>| -> serde_json::Value {
        let mut out = serde_json::Map::new();
        for (k, v) in map {
            if !v.is_null() {
                out.insert(k.clone(), v.clone());
            }
        }
        serde_json::Value::Object(out)
    };
    clean(before_map) != clean(after_map)
}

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
            "UPDATE media_items SET rating = ?2, rating_note = ?3, updated_at = ?4,
                last_interaction_at = ?4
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
                completed_at = NULL, snoozed_until = NULL, updated_at = ?2,
                last_interaction_at = ?2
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

    /// Явная обратная связь по рекомендациям (Этап C): liked / disliked /
    /// want_later / hidden / dislike_similar. Каждое значение — атомарная
    /// транзакция с дедупликацией; жанровые последствия («не предлагать
    /// подобное») применяются серверно, а не доверяются frontend.
    pub fn set_item_feedback(&self, id: &str, feedback: &str) -> Result<MediaItem> {
        let item = self.get_item(id)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;
        match feedback {
            "liked" => {
                insert_action_dedup(&tx, Some(id), action_type::LIKED, None, at)?;
            }
            "disliked" => {
                insert_action_dedup(&tx, Some(id), action_type::DISLIKED, None, at)?;
            }
            "want_later" => {
                insert_action_dedup(&tx, Some(id), action_type::WANT_LATER, None, at)?;
            }
            "hidden" => {
                insert_action_dedup(&tx, Some(id), action_type::HIDDEN, None, at)?;
            }
            "dislike_similar" => {
                // Жанры записи попадают в глобальные нежелательные (Этап C).
                let mut prefs = self.get_preferences()?;
                for genre in &item.genres {
                    if !prefs
                        .disliked_genres
                        .iter()
                        .any(|g| g.eq_ignore_ascii_case(genre))
                    {
                        prefs.disliked_genres.push(genre.clone());
                    }
                }
                self.save_preferences_tx(&tx, &prefs)?;
                insert_action_dedup(&tx, Some(id), action_type::DISLIKE_SIMILAR, None, at)?;
            }
            _ => {
                return Err(MyShelfError::Validation(format!(
                    "Неизвестная обратная связь: {feedback}"
                )));
            }
        }
        tx.commit()?;
        self.get_item(id)
    }

    /// Список записей, скрытых из рекомендаций («не показывать повторно»).
    /// Источник — события hidden: развернуть можно тем же действием.
    pub fn hidden_item_ids(&self) -> Result<Vec<String>> {
        let actions = self.list_actions(5000)?;
        let mut hidden = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for action in actions {
            if action.action_type == action_type::HIDDEN {
                if let Some(id) = action.item_id {
                    if seen.insert(id.clone()) {
                        hidden.push(id);
                    }
                }
            }
        }
        Ok(hidden)
    }

    /// Вернуть скрытую запись в рекомендации (снятие «не показывать»).
    pub fn unhide_item(&self, id: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM user_actions WHERE item_id = ?1 AND action_type = ?2",
            params![id, action_type::HIDDEN],
        )?;
        Ok(())
    }

    /// Сохранение настроек внутри внешней транзакции (для set_item_feedback).
    fn save_preferences_tx(&self, tx: &Connection, prefs: &crate::dto::Preferences) -> Result<()> {
        let payload = serde_json::to_string(prefs)?;
        tx.execute(
            "INSERT INTO preferences (id, payload) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![payload],
        )?;
        Ok(())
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
                snoozed_until = ?2, updated_at = ?3, last_interaction_at = ?3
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

    /// Обновление прогресса (Этап A): нормализация по типу, запись события
    /// `progress_updated`, запись значимого изменения в `progress_history`
    /// (только при фактической разнице значений — повторные нажатия с тем же
    /// значением историю не засоряют) и обновление `last_interaction_at`.
    /// Возвращает запись до изменения — для точечного обновления UI.
    pub fn update_progress(&self, id: &str, progress: serde_json::Value) -> Result<MediaItem> {
        let before = self.get_item(id)?;
        // Частичное обновление — merge поверх существующего прогресса:
        // неуказанные поля сохраняются, null удаляет поле, чужие типу ключи
        // и null-значения отбрасываются до валидации.
        let mut merged = before.progress.clone().unwrap_or_else(|| json!({}));
        if let (Some(target), Some(incoming)) = (merged.as_object_mut(), progress.as_object()) {
            for (key, value) in incoming {
                if value.is_null() {
                    target.remove(key);
                } else {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        let normalized = crate::repository::filter_progress_for_type(&before.item_type, &merged);
        let raw_empty = progress.as_object().map(|o| o.is_empty()).unwrap_or(true);
        let normalized_empty = normalized.as_object().map(|o| o.is_empty()).unwrap_or(true);
        if !raw_empty && normalized_empty {
            return Err(MyShelfError::Validation(
                "Прогресс не содержит полей, относящихся к этому типу произведения".into(),
            ));
        }
        crate::repository::validate_progress(&before.item_type, &normalized)?;
        let at = now();
        let tx = self.conn().unchecked_transaction()?;

        let changed = significant_progress_change(&before.progress, &normalized);
        tx.execute(
            "UPDATE media_items SET progress = ?2, updated_at = ?3, last_interaction_at = ?3
             WHERE id = ?1 AND deleted = 0",
            params![id, normalized.to_string(), at.to_rfc3339()],
        )?;
        insert_action_dedup(
            &tx,
            Some(id),
            action_type::PROGRESS_UPDATED,
            Some(&normalized),
            at,
        )?;
        if changed {
            tx.execute(
                "INSERT INTO progress_history (id, item_id, from_json, to_json, changed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    crate::repository::new_id("pgh"),
                    id,
                    before.progress.as_ref().map(|p| p.to_string()),
                    normalized.to_string(),
                    at.to_rfc3339()
                ],
            )?;
        }
        tx.commit()?;
        self.get_item(id)
    }

    /// История значимых изменений прогресса записи, новые сверху.
    /// Возвращается как (когда, до, после) в JSON — frontend рисует список.
    pub fn progress_history(&self, id: &str) -> Result<Vec<ProgressChange>> {
        let mut stmt = self.conn().prepare(
            "SELECT from_json, to_json, changed_at FROM progress_history
             WHERE item_id = ?1 ORDER BY changed_at DESC, id DESC LIMIT 100",
        )?;
        let rows = stmt
            .query_map(params![id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(from, to, at)| ProgressChange {
                from: from.and_then(|f| serde_json::from_str(&f).ok()),
                to: serde_json::from_str(&to).ok(),
                changed_at: at,
            })
            .collect())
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
                updated_at = ?4, last_interaction_at = ?4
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

    /// Этап A: у каждого типа медиа своё подмножество прогресса;
    /// чужие типу ключи и несовместимые значения отклоняются.
    #[test]
    fn progress_by_type_accepts_and_rejects() {
        repo_with(|repo| {
            let created = repo.create_item(&movie("Кино", &["Драма"])).unwrap();
            // Фильм: просмотр, дата, повтор.
            let updated = repo
                .update_progress(
                    &created.id,
                    json!({"watched": true, "watchedAt": "2026-12-20T20:00:00Z", "replays": 1}),
                )
                .unwrap();
            let p = updated.progress.unwrap();
            assert_eq!(p["watched"], json!(true));
            assert_eq!(p["replays"], json!(1));

            let game = repo
                .create_item(&ItemPayload {
                    title: Some("Игра".into()),
                    item_type: Some("game".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(
                    &game.id,
                    json!({
                        "playStatus": "playing",
                        "startedAt": "2026-12-01T00:00:00Z",
                        "hoursPlayed": 12.5,
                        "note": "Второй акт"
                    }),
                )
                .unwrap();
            assert_eq!(updated.progress.unwrap()["playStatus"], json!("playing"));

            let manga = repo
                .create_item(&ItemPayload {
                    title: Some("Манга".into()),
                    item_type: Some("manga".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(&manga.id, json!({"chapter": 45, "volume": 5}))
                .unwrap();
            assert_eq!(updated.progress.unwrap()["volume"], json!(5));

            let series = repo
                .create_item(&ItemPayload {
                    title: Some("Сериал".into()),
                    item_type: Some("series".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(
                    &series.id,
                    json!({"season": 2, "episode": 7, "episodesWatched": 19}),
                )
                .unwrap();
            assert_eq!(updated.progress.unwrap()["episodesWatched"], json!(19));

            let anime = repo
                .create_item(&ItemPayload {
                    title: Some("Аниме".into()),
                    item_type: Some("anime".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(
                    &anime.id,
                    json!({"season": 1, "episode": 12, "seasonCompleted": true}),
                )
                .unwrap();
            assert_eq!(updated.progress.unwrap()["seasonCompleted"], json!(true));

            let video = repo
                .create_item(&ItemPayload {
                    title: Some("Видео".into()),
                    item_type: Some("video".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(
                    &video.id,
                    json!({"watched": true, "watchedAt": "2026-12-21T10:00:00Z", "note": "Пересмотр"}),
                )
                .unwrap();
            assert_eq!(updated.progress.unwrap()["note"], json!("Пересмотр"));

            let book = repo
                .create_item(&ItemPayload {
                    title: Some("Книга".into()),
                    item_type: Some("book".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            let updated = repo
                .update_progress(&book.id, json!({"page": 120, "percent": 34}))
                .unwrap();
            assert_eq!(updated.progress.unwrap()["percent"], json!(34));

            // Чужие типу ключи отбрасываются без порчи остальных полей;
            // значения валидируются на backend, а не только во frontend.
            let after = repo
                .update_progress(&created.id, json!({"chapter": 3}))
                .unwrap();
            let p = after.progress.unwrap();
            assert!(p.get("chapter").is_none(), "чужой типу ключ отброшен");
            assert_eq!(p["watched"], json!(true), "свои поля не тронуты");
            assert!(repo
                .update_progress(&game.id, json!({"playStatus": "unknown"}))
                .is_err());
            assert!(repo
                .update_progress(&game.id, json!({"hoursPlayed": -1.0}))
                .is_err());
            assert!(repo
                .update_progress(&manga.id, json!({"volume": -2}))
                .is_err());
            assert!(repo
                .update_progress(&book.id, json!({"percent": 101}))
                .is_err());
            assert!(repo
                .update_progress(&series.id, json!({"season": 0}))
                .is_err());
            assert!(repo
                .update_progress(&series.id, json!({"episodesWatched": -5}))
                .is_err());
            // Дата просмотра у непросмотренного фильма несовместима.
            assert!(repo
                .update_progress(
                    &created.id,
                    json!({"watched": false, "watchedAt": "2026-12-20T20:00:00Z"})
                )
                .is_err());
            // Битая дата отклоняется.
            assert!(repo
                .update_progress(
                    &created.id,
                    json!({"watched": true, "watchedAt": "не дата"})
                )
                .is_err());
        });
    }

    /// Этап A: история значимых изменений; повтор того же значения не пишет.
    #[test]
    fn progress_history_records_only_significant_changes() {
        repo_with(|repo| {
            let book = repo
                .create_item(&ItemPayload {
                    title: Some("Книга".into()),
                    item_type: Some("book".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(&book.id, json!({"page": 10})).unwrap();
            repo.update_progress(&book.id, json!({"page": 42, "percent": 12}))
                .unwrap();
            // Повторное сохранение того же значения — не значимое изменение
            // (дедуп событий тоже срабатывает: событий progress_updated меньше,
            // чем вызовов, а записей истории — ровно по значимым изменениям).
            repo.update_progress(&book.id, json!({"page": 42, "percent": 12}))
                .unwrap();
            let history = repo.progress_history(&book.id).unwrap();
            assert_eq!(history.len(), 2, "только реальные изменения");
            assert!(
                history[0].changed_at >= history[1].changed_at,
                "новые сверху"
            );
            assert_eq!(history[0].to.as_ref().unwrap()["page"], json!(42));
            assert_eq!(history[1].from, None, "первое изменение было с пустого");

            // Исправление ошибочного прогресса тоже попадает в историю.
            repo.update_progress(&book.id, json!({"page": 40})).unwrap();
            let history = repo.progress_history(&book.id).unwrap();
            assert_eq!(history.len(), 3);
            assert_eq!(history[0].from.as_ref().unwrap()["page"], json!(42));
            assert_eq!(history[0].to.as_ref().unwrap()["page"], json!(40));
        });
    }

    /// Этап A: частичное обновление не стирает остальные поля прогресса,
    /// null очищает конкретное поле.
    #[test]
    fn partial_progress_update_merges_and_null_clears() {
        repo_with(|repo| {
            let game = repo
                .create_item(&ItemPayload {
                    title: Some("Игра".into()),
                    item_type: Some("game".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(
                &game.id,
                json!({"playStatus": "playing", "hoursPlayed": 5.0, "note": "начало"}),
            )
            .unwrap();
            let updated = repo
                .update_progress(&game.id, json!({"hoursPlayed": 8.0}))
                .unwrap();
            let p = updated.progress.unwrap();
            assert_eq!(p["hoursPlayed"], json!(8.0));
            assert_eq!(
                p["playStatus"],
                json!("playing"),
                "частичное обновление сохраняет остальные поля"
            );
            assert_eq!(p["note"], json!("начало"));

            let cleared = repo
                .update_progress(&game.id, json!({"note": null}))
                .unwrap();
            let p = cleared.progress.unwrap();
            assert!(p.get("note").is_none(), "null очищает поле");
            assert_eq!(p["playStatus"], json!("playing"));
        });
    }

    /// Этап A: смена типа произведения не теряет совместимый прогресс
    /// и не падает при редактировании карточки.
    #[test]
    fn type_change_keeps_compatible_progress() {
        repo_with(|repo| {
            let series = repo
                .create_item(&ItemPayload {
                    title: Some("Сериал".into()),
                    item_type: Some("series".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(&series.id, json!({"season": 1, "episode": 4}))
                .unwrap();
            // Смена типа без явного прогресса: чужие поля отбрасываются.
            let as_anime = repo
                .update_item(
                    &series.id,
                    &ItemPayload {
                        item_type: Some("anime".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let p = as_anime.progress.unwrap();
            assert_eq!(p["season"], json!(1), "совместимый сезон сохранён");
            assert_eq!(p["episode"], json!(4));

            // Смена на фильм: совместимых полей нет — прогресс очищается
            // без ошибки валидации, карточка сохраняется.
            let as_movie = repo
                .update_item(
                    &series.id,
                    &ItemPayload {
                        item_type: Some("movie".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert!(as_movie.progress.is_none());
        });
    }

    /// Этап A: last_interaction_at обновляется прогрессом, статусом и оценкой.
    #[test]
    fn last_interaction_tracks_progress_status_rating() {
        repo_with(|repo| {
            let item = repo.create_item(&movie("Кино", &["Драма"])).unwrap();
            assert!(item.last_interaction_at.is_some(), "ставится при создании");
            let before = repo
                .get_item(&item.id)
                .unwrap()
                .last_interaction_at
                .unwrap();
            repo.update_progress(&item.id, json!({"watched": true}))
                .unwrap();
            let after_progress = repo
                .get_item(&item.id)
                .unwrap()
                .last_interaction_at
                .unwrap();
            assert!(after_progress >= before);
            repo.complete_item(&item.id).unwrap();
            let after_status = repo
                .get_item(&item.id)
                .unwrap()
                .last_interaction_at
                .unwrap();
            assert!(after_status >= after_progress);
            repo.rate_item(&item.id, 8, None).unwrap();
            let after_rating = repo
                .get_item(&item.id)
                .unwrap()
                .last_interaction_at
                .unwrap();
            assert!(after_rating >= after_status);
        });
    }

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
