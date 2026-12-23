//! Слой доступа к данным: media_items, user_actions, preferences, catalog_cache.
//! Транзакционные пользовательские операции (оценка, статусы, прогресс,
//! действия) живут в `actions.rs`; здесь — базовый CRUD и чтение.

use crate::dto::*;
use crate::error::{MyShelfError, Result};
use chrono::Utc;
use rusqlite::{params, Connection, Row};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Repository {
    conn: Connection,
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Генератор ID действий/записей; публичен для actions.rs и событий.
pub fn new_id(prefix: &str) -> String {
    let nanos = Utc::now().timestamp_nanos_opt().unwrap_or_default() as u64;
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    format!("{prefix}_{:016x}", nanos ^ (seq << 32) ^ (pid << 48))
}

pub const SELECT_ITEM_COLUMNS: &str =
    "id, title, original_title, item_type, year, description, cover,
    genres, status, priority, rating, rating_note, runtime, pages, total_chapters,
    total_episodes, seasons, progress, source, external_provider, external_id,
    source_url, tags, added_at, updated_at, completed_at, snoozed_until,
    last_interaction_at, estimated_minutes";

fn row_to_collection(row: &rusqlite::Row) -> rusqlite::Result<Collection> {
    Ok(Collection {
        id: row.get("id")?,
        name: row.get("name")?,
        description: row.get("description")?,
        cover: row.get("cover")?,
        position: row.get("position")?,
        item_count: row.get("item_count")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn row_to_item(row: &Row) -> rusqlite::Result<MediaItem> {
    row_to_item_pub(row)
}

/// Публичная версия row_to_item — используется модулем collections.rs.
pub fn row_to_item_pub(row: &Row) -> rusqlite::Result<MediaItem> {
    let genres: String = row.get("genres")?;
    let tags: String = row.get("tags")?;
    let progress: Option<String> = row.get("progress")?;
    Ok(MediaItem {
        id: row.get("id")?,
        title: row.get("title")?,
        original_title: row.get("original_title")?,
        item_type: row.get("item_type")?,
        year: row.get("year")?,
        description: row.get("description")?,
        cover: row.get("cover")?,
        genres: serde_json::from_str(&genres).unwrap_or_default(),
        status: row.get("status")?,
        priority: row.get("priority")?,
        rating: row.get("rating")?,
        rating_note: row.get("rating_note")?,
        runtime: row.get("runtime")?,
        pages: row.get("pages")?,
        total_chapters: row.get("total_chapters")?,
        total_episodes: row.get("total_episodes")?,
        seasons: row.get("seasons")?,
        progress: progress.and_then(|p| serde_json::from_str(&p).ok()),
        source: row.get("source")?,
        external_provider: row.get("external_provider")?,
        external_id: row.get("external_id")?,
        source_url: row.get("source_url")?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        added_at: row.get("added_at")?,
        updated_at: row.get("updated_at")?,
        completed_at: row.get("completed_at")?,
        snoozed_until: row.get("snoozed_until")?,
        last_interaction_at: row.get("last_interaction_at")?,
        estimated_minutes: row.get("estimated_minutes")?,
        recommendation_score: None,
        reason: None,
    })
}

impl Repository {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        crate::migrations::run(&conn)?;
        Ok(Repository { conn })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    // ---- media_items ----

    pub fn create_item(&self, payload: &ItemPayload) -> Result<MediaItem> {
        let title = payload
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| MyShelfError::Validation("Название обязательно".into()))?;
        validate_title(title)?;
        let item_type = payload
            .item_type
            .as_deref()
            .ok_or_else(|| MyShelfError::Validation("Тип произведения обязателен".into()))?;
        if !is_valid_item_type(item_type) {
            return Err(MyShelfError::Validation(format!(
                "Неизвестный тип произведения: {item_type}"
            )));
        }
        let status = payload.status.as_deref().unwrap_or("want");
        validate_status(status)?;
        validate_priority(payload.priority)?;
        if let Some(Some(year)) = payload.year {
            validate_year(year)?;
        }
        if let Some(Some(runtime)) = payload.runtime {
            validate_runtime(runtime)?;
        }
        if let Some(progress) = &payload.progress {
            validate_progress(item_type, progress)?;
        }
        let tags = crate::tags::normalize_tags(payload.tags.as_deref().unwrap_or_default())?;
        let added_at = now();

        let item = MediaItem {
            id: new_id("item"),
            title: title.to_string(),
            original_title: flatten(&payload.original_title),
            item_type: item_type.to_string(),
            year: flatten(&payload.year),
            description: flatten(&payload.description),
            cover: Some(
                flatten(&payload.cover)
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or_else(|| "assets/poster-generic.svg".to_string()),
            ),
            genres: payload.genres.clone().unwrap_or_default(),
            status: status.to_string(),
            priority: payload.priority.unwrap_or(2),
            rating: None,
            rating_note: None,
            runtime: flatten(&payload.runtime),
            pages: flatten(&payload.pages),
            total_chapters: flatten(&payload.total_chapters),
            total_episodes: flatten(&payload.total_episodes),
            seasons: flatten(&payload.seasons),
            progress: payload.progress.clone(),
            source: flatten(&payload.source),
            external_provider: flatten(&payload.external_provider),
            external_id: flatten(&payload.external_id),
            source_url: flatten(&payload.source_url),
            tags,
            added_at: added_at.clone(),
            updated_at: None,
            completed_at: None,
            snoozed_until: flatten(&payload.snoozed_until),
            last_interaction_at: Some(added_at),
            estimated_minutes: flatten(&payload.estimated_minutes),
            recommendation_score: None,
            reason: None,
        };
        self.insert_item(&item)?;
        Ok(item)
    }

    fn insert_item(&self, item: &MediaItem) -> Result<()> {
        let genres = serde_json::to_string(&item.genres)?;
        let tags = serde_json::to_string(&item.tags)?;
        let progress = serialize_progress(&item.progress)?;
        let added_at = item.added_at.clone();
        self.conn.execute(
            "INSERT INTO media_items (id, title, original_title, item_type, year, description,
             cover, genres, status, priority, rating, rating_note, runtime, pages,
             total_chapters, total_episodes, seasons, progress, source, external_provider,
             external_id, source_url, tags, added_at, updated_at, completed_at, snoozed_until,
             last_interaction_at, estimated_minutes)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
            params![
                item.id,
                item.title,
                item.original_title,
                item.item_type,
                item.year,
                item.description,
                item.cover,
                genres,
                item.status,
                item.priority,
                item.rating,
                item.rating_note,
                item.runtime,
                item.pages,
                item.total_chapters,
                item.total_episodes,
                item.seasons,
                progress,
                item.source,
                item.external_provider,
                item.external_id,
                item.source_url,
                tags,
                item.added_at,
                item.updated_at,
                item.completed_at,
                item.snoozed_until,
                // Новая запись только создана: последнее взаимодействие = добавление.
                item.last_interaction_at.clone().or(Some(added_at)),
                item.estimated_minutes,
            ],
        )?;
        Ok(())
    }

    pub fn update_item(&self, id: &str, payload: &ItemPayload) -> Result<MediaItem> {
        let item = self.get_item(id)?;
        let mut updated = item.clone();

        if let Some(title) = payload.title.as_deref() {
            let title = title.trim();
            validate_title(title)?;
            updated.title = title.to_string();
        }
        if let Some(kind) = payload.item_type.as_deref() {
            if !is_valid_item_type(kind) {
                return Err(MyShelfError::Validation(format!(
                    "Неизвестный тип произведения: {kind}"
                )));
            }
            updated.item_type = kind.to_string();
        }
        if let Some(status) = payload.status.as_deref() {
            validate_status(status)?;
            updated.status = status.to_string();
        }
        validate_priority(payload.priority)?;
        if let Some(priority) = payload.priority {
            updated.priority = priority;
        }
        if let Some(Some(year)) = payload.year {
            validate_year(year)?;
        }
        if let Some(Some(runtime)) = payload.runtime {
            validate_runtime(runtime)?;
        }
        if let Some(genres) = &payload.genres {
            updated.genres = genres.clone();
        }
        if let Some(tags) = &payload.tags {
            updated.tags = crate::tags::normalize_tags(tags)?;
        }
        let type_changed = payload
            .item_type
            .as_deref()
            .map(|kind| kind != item.item_type)
            .unwrap_or(false);
        if let Some(progress) = &payload.progress {
            // Смена типа или частичная форма: чужие типу поля отбрасываются,
            // совместимые сохраняются — редактирование не теряет прогресс.
            // Полностью чужой типу прогресс — ошибка: данные не теряем молча.
            let filtered = filter_progress_for_type(updated.item_type.as_str(), progress);
            let filtered_empty = filtered.as_object().map(|o| o.is_empty()).unwrap_or(true);
            let raw_empty = progress.as_object().map(|o| o.is_empty()).unwrap_or(true);
            if !raw_empty && filtered_empty {
                return Err(MyShelfError::Validation(
                    "Прогресс не содержит полей, относящихся к этому типу произведения".into(),
                ));
            }
            validate_progress(&updated.item_type, &filtered)?;
            updated.progress = if filtered_empty { None } else { Some(filtered) };
        } else if type_changed {
            if let Some(existing) = &updated.progress {
                let filtered = filter_progress_for_type(updated.item_type.as_str(), existing);
                updated.progress = if filtered.as_object().map(|o| o.is_empty()).unwrap_or(true) {
                    None
                } else {
                    Some(filtered)
                };
            }
        }
        if payload.original_title.is_some() {
            updated.original_title = flatten(&payload.original_title);
        }
        if payload.year.is_some() {
            updated.year = flatten(&payload.year);
        }
        if payload.description.is_some() {
            updated.description = flatten(&payload.description);
        }
        if payload.cover.is_some() {
            updated.cover = Some(
                flatten(&payload.cover)
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or_else(|| "assets/poster-generic.svg".to_string()),
            );
        }
        if payload.runtime.is_some() {
            updated.runtime = flatten(&payload.runtime);
        }
        if payload.pages.is_some() {
            updated.pages = flatten(&payload.pages);
        }
        if payload.total_chapters.is_some() {
            updated.total_chapters = flatten(&payload.total_chapters);
        }
        if payload.total_episodes.is_some() {
            updated.total_episodes = flatten(&payload.total_episodes);
        }
        if payload.seasons.is_some() {
            updated.seasons = flatten(&payload.seasons);
        }
        if payload.source.is_some() {
            updated.source = flatten(&payload.source);
        }
        if payload.external_provider.is_some() {
            updated.external_provider = flatten(&payload.external_provider);
        }
        if payload.external_id.is_some() {
            updated.external_id = flatten(&payload.external_id);
        }
        if payload.source_url.is_some() {
            updated.source_url = flatten(&payload.source_url);
        }
        if payload.snoozed_until.is_some() {
            updated.snoozed_until = flatten(&payload.snoozed_until);
        }
        if payload.estimated_minutes.is_some() {
            if let Some(v) = flatten(&payload.estimated_minutes) {
                if !(0..=100_000).contains(&v) {
                    return Err(MyShelfError::Validation(
                        "Оценка длительности — от 0 до 100 000 минут".into(),
                    ));
                }
                updated.estimated_minutes = Some(v);
            } else {
                updated.estimated_minutes = None;
            }
        }

        updated.updated_at = Some(now());
        self.persist_item(&updated)?;
        Ok(updated)
    }

    fn persist_item(&self, item: &MediaItem) -> Result<()> {
        let genres = serde_json::to_string(&item.genres)?;
        let tags = serde_json::to_string(&item.tags)?;
        let progress = serialize_progress(&item.progress)?;
        self.conn.execute(
            "UPDATE media_items SET title=?2, original_title=?3, item_type=?4, year=?5,
             description=?6, cover=?7, genres=?8, status=?9, priority=?10, rating=?11,
             rating_note=?12, runtime=?13, pages=?14, total_chapters=?15, total_episodes=?16,
             seasons=?17, progress=?18, source=?19, external_provider=?20, external_id=?21,
             source_url=?22, tags=?23, updated_at=?24, completed_at=?25, snoozed_until=?26,
             last_interaction_at=?27, estimated_minutes=?28
             WHERE id=?1",
            params![
                item.id,
                item.title,
                item.original_title,
                item.item_type,
                item.year,
                item.description,
                item.cover,
                genres,
                item.status,
                item.priority,
                item.rating,
                item.rating_note,
                item.runtime,
                item.pages,
                item.total_chapters,
                item.total_episodes,
                item.seasons,
                progress,
                item.source,
                item.external_provider,
                item.external_id,
                item.source_url,
                tags,
                item.updated_at,
                item.completed_at,
                item.snoozed_until,
                item.last_interaction_at,
                item.estimated_minutes,
            ],
        )?;
        Ok(())
    }

    pub fn get_item(&self, id: &str) -> Result<MediaItem> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {SELECT_ITEM_COLUMNS} FROM media_items WHERE deleted = 0 AND id = ?1"
                ),
                params![id],
                row_to_item,
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })
    }

    /// Мягкое удаление: запись исчезает из выдачи и рекомендаций,
    /// но история действий остаётся целостной. Время удаления пишется в
    /// deleted_at (миграция 4) — по нему восстанавливают через undo.
    pub fn delete_item(&self, id: &str) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE media_items SET deleted = 1, deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
            params![id, now()],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        // Назначения адвента на удалённые записи больше не валидны.
        tx.execute("DELETE FROM advent_entries WHERE item_id = ?1", params![id])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn list_items(&self, filters: &ItemFilters) -> Result<Vec<MediaItem>> {
        // SQLite LOWER() сворачивает только ASCII, а названия в библиотеке
        // часто кириллические. Поэтому текстовый поиск выполняется в Rust
        // (правильный to_lowercase), а тип/статус фильтруются в SQL.
        let mut items = self.list_base(filters)?;
        if let Some(query) = filters
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
        {
            let needle = query.to_lowercase();
            items.retain(|item| {
                let haystacks = [
                    Some(item.title.to_lowercase()),
                    item.original_title.as_deref().map(|t| t.to_lowercase()),
                    Some(item.genres.join(" ").to_lowercase()),
                ];
                haystacks.iter().flatten().any(|hay| hay.contains(&needle))
            });
        }
        if let Some(limit) = filters.limit {
            if limit > 0 {
                items.truncate(limit as usize);
            }
        }
        Ok(items)
    }

    fn list_base(&self, filters: &ItemFilters) -> Result<Vec<MediaItem>> {
        let mut sql = format!("SELECT {SELECT_ITEM_COLUMNS} FROM media_items WHERE deleted = 0");
        let mut where_parts: Vec<String> = Vec::new();
        let mut bindings: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(kind) = filters.item_type.as_deref() {
            if kind != "all" {
                where_parts.push(format!("item_type = ?{}", bindings.len() + 1));
                bindings.push(Box::new(kind.to_string()));
            }
        }
        if let Some(status) = filters.status.as_deref() {
            if status != "all" {
                where_parts.push(format!("status = ?{}", bindings.len() + 1));
                bindings.push(Box::new(status.to_string()));
            }
        }
        if !where_parts.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&where_parts.join(" AND "));
        }
        sql.push_str(" ORDER BY added_at DESC");
        let mut stmt = self.conn.prepare(&sql)?;
        let binding_refs: Vec<&dyn rusqlite::ToSql> = bindings.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(binding_refs.as_slice(), row_to_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---- статусы ----

    /// Меняет статус без записи действия. Для внутренних нужд (миграции,
    /// импорт). Пользовательские операции с записью истории — в `actions.rs`:
    /// `choose_item`, `start_item`, `complete_item`, `snooze_item`.
    pub fn set_item_status(
        &self,
        id: &str,
        status: &str,
        extra: Option<&ItemPayload>,
    ) -> Result<MediaItem> {
        validate_status(status)?;
        let tx = self.conn.unchecked_transaction()?;
        if let Some(extra_payload) = extra {
            apply_payload_on(&tx, id, extra_payload)?;
        }
        let completed_at = if status == "completed" {
            Some(now())
        } else {
            None
        };
        tx.execute(
            "UPDATE media_items SET status = ?2,
                completed_at = CASE WHEN ?2 = 'completed' THEN COALESCE(?3, completed_at) ELSE NULL END,
                snoozed_until = CASE WHEN ?2 = 'deferred' THEN snoozed_until ELSE NULL END,
                updated_at = ?4, last_interaction_at = ?4
             WHERE id = ?1 AND deleted = 0",
            params![id, status, completed_at, now()],
        )?;
        tx.commit()?;
        self.get_item(id)
    }

    // ---- история действий: чтение (запись — actions.rs) ----

    pub fn list_actions(&self, limit: i64) -> Result<Vec<UserAction>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, item_id, action_type, value_json, created_at
             FROM user_actions ORDER BY created_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit], action_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_actions_for_item(&self, item_id: &str) -> Result<Vec<UserAction>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, item_id, action_type, value_json, created_at
             FROM user_actions WHERE item_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![item_id], action_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---- настройки ----

    pub fn get_preferences(&self) -> Result<Preferences> {
        let payload: Option<String> = self
            .conn
            .query_row("SELECT payload FROM preferences WHERE id = 1", [], |r| {
                r.get(0)
            })
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::PreferencesMissing,
                other => other.into(),
            })?;
        serde_json::from_str(&payload.unwrap_or_default())
            .map_err(|e| MyShelfError::Database(format!("настройки повреждены: {e}")))
    }

    pub fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        let payload = serde_json::to_string(prefs)?;
        self.conn.execute(
            "INSERT INTO preferences (id, payload) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![payload],
        )?;
        Ok(())
    }

    pub fn update_preferences(&self, patch: &serde_json::Value) -> Result<Preferences> {
        let mut prefs = self.get_preferences()?;
        if let Some(genres) = patch.get("favoriteGenres").and_then(|v| v.as_array()) {
            prefs.favorite_genres = genres
                .iter()
                .filter_map(|g| g.as_str())
                .map(str::to_string)
                .collect();
        }
        if let Some(types) = patch.get("favoriteTypes").and_then(|v| v.as_array()) {
            prefs.favorite_types = types
                .iter()
                .filter_map(|t| t.as_str())
                .map(str::to_string)
                .collect();
        }
        if let Some(intensity) = patch
            .get("recommendationIntensity")
            .and_then(|v| v.as_str())
        {
            if !["balanced", "explorer", "favorites"].contains(&intensity) {
                return Err(MyShelfError::Validation(
                    "Неизвестный режим рекомендаций".into(),
                ));
            }
            prefs.recommendation_intensity = intensity.to_string();
        }
        if let Some(value) = patch.get("useTimeOfDay").and_then(|v| v.as_bool()) {
            prefs.use_time_of_day = value;
        }
        if let Some(value) = patch.get("seasonalCalendar").and_then(|v| v.as_bool()) {
            prefs.seasonal_calendar = value;
        }
        if let Some(days) = patch.get("hideSnoozedDays").and_then(|v| v.as_i64()) {
            if !(1..=365).contains(&days) {
                return Err(MyShelfError::Validation(
                    "Срок откладывания должен быть от 1 до 365 дней".into(),
                ));
            }
            prefs.hide_snoozed_days = days;
        }
        if let Some(days) = patch
            .get("recommendationHistoryDays")
            .and_then(|v| v.as_i64())
        {
            if !(0..=3650).contains(&days) {
                return Err(MyShelfError::Validation(
                    "Срок хранения истории — от 0 (бессрочно) до 3650 дней".into(),
                ));
            }
            prefs.recommendation_history_days = days;
        }
        // Этап C: глобальные нежелательные жанры.
        if let Some(genres) = patch.get("dislikedGenres").and_then(|v| v.as_array()) {
            prefs.disliked_genres = genres
                .iter()
                .filter_map(|g| g.as_str())
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
                .collect();
        }
        // Этап C: предпочтения по типам медиа (liked/disliked перекрывают
        // глобальные для своего типа). Типы проверяются по словарю.
        if let Some(type_genres) = patch.get("typeGenres").and_then(|v| v.as_object()) {
            let mut parsed = std::collections::BTreeMap::new();
            for (media_type, value) in type_genres {
                if !is_valid_item_type(media_type) {
                    return Err(MyShelfError::Validation(format!(
                        "Неизвестный тип произведения: {media_type}"
                    )));
                }
                let prefs_value: crate::dto::TypeGenrePrefs = serde_json::from_value(value.clone())
                    .map_err(|e| {
                        MyShelfError::Validation(format!("Повреждены жанровые настройки: {e}"))
                    })?;
                parsed.insert(media_type.clone(), prefs_value);
            }
            prefs.type_genres = parsed;
        }
        // Этап C: множители веса факторов, clamp 0–2 (грубая настройка).
        if let Some(weights) = patch.get("recommendationWeights") {
            if weights.is_null() {
                prefs.recommendation_weights = None;
            } else {
                let mut parsed: crate::dto::RecommendationWeights =
                    serde_json::from_value(weights.clone()).map_err(|e| {
                        MyShelfError::Validation(format!("Повреждены веса рекомендаций: {e}"))
                    })?;
                let clamp = |v: &mut f64| {
                    if !v.is_finite() {
                        *v = 1.0;
                    }
                    *v = v.clamp(0.0, 2.0);
                };
                clamp(&mut parsed.genre);
                clamp(&mut parsed.history);
                clamp(&mut parsed.time);
                clamp(&mut parsed.favorite_type);
                clamp(&mut parsed.priority);
                clamp(&mut parsed.mood);
                prefs.recommendation_weights = Some(parsed);
            }
        }
        self.save_preferences(&prefs)?;
        Ok(prefs)
    }

    // ---- кеш каталога ----

    /// Чтение кеша одного провайдера. Ключ включает провайдера, поэтому
    /// результаты источников независимы: сбой TMDB не выбрасывает книги
    /// Open Library из выдачи (PROMPT §5).
    pub fn cache_get(
        &self,
        cache_key: &str,
        max_age_hours: i64,
    ) -> Result<Option<Vec<CatalogItem>>> {
        let cutoff = (Utc::now() - chrono::Duration::hours(max_age_hours)).to_rfc3339();
        let payload: Option<String> = self
            .conn
            .query_row(
                "SELECT payload FROM catalog_cache
                 WHERE cache_key = ?1 AND created_at >= ?2",
                params![cache_key, cutoff],
                |r| r.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        match payload {
            Some(json) => {
                let items: Vec<CatalogItem> = serde_json::from_str(&json)
                    .map_err(|e| MyShelfError::CatalogParse(e.to_string()))?;
                Ok(Some(items))
            }
            None => Ok(None),
        }
    }

    /// Запись кеша одного провайдера. Пустой результат записывается только
    /// для провайдера, который УСПЕШНО ответил «ничего не нашлось» —
    /// ошибки сети не кешируются, и повторный поиск имеет право на ретрай.
    pub fn cache_put(
        &self,
        cache_key: &str,
        query: &str,
        item_type: Option<&str>,
        provider: &str,
        items: &[CatalogItem],
    ) -> Result<()> {
        let payload = serde_json::to_string(items)?;
        self.conn.execute(
            "INSERT INTO catalog_cache (cache_key, query, item_type, provider, payload, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(cache_key) DO UPDATE SET
                payload = excluded.payload, created_at = excluded.created_at",
            params![cache_key, query, item_type, provider, payload, now()],
        )?;
        Ok(())
    }

    /// Число свежих записей кеша по точному префиксу запроса — чтобы
    /// Tauri-команда могла понять, все ли провайдеры уже покрыты кешем.
    pub fn cache_count_fresh(
        &self,
        query: &str,
        item_type: Option<&str>,
        max_age_hours: i64,
    ) -> Result<i64> {
        let cutoff = (Utc::now() - chrono::Duration::hours(max_age_hours)).to_rfc3339();
        let prefix = format!(
            "q:{}|t:{}|p:",
            query.trim().to_lowercase(),
            item_type.unwrap_or("all")
        );
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM catalog_cache
             WHERE cache_key LIKE ?1 AND created_at >= ?2",
            params![format!("{prefix}%"), cutoff],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    /// Удаляет просроченные записи кеша каталогов. При чтении кеш
    /// фильтруется по created_at, но сами строки не удалялись никогда —
    /// таблица росла с каждым уникальным запросом. Возвращает число
    /// удалённых строк. Вызывается при старте приложения.
    pub fn cleanup_catalog_cache(&self, max_age_hours: i64) -> Result<usize> {
        let cutoff = (Utc::now() - chrono::Duration::hours(max_age_hours)).to_rfc3339();
        let deleted = self.conn.execute(
            "DELETE FROM catalog_cache WHERE created_at < ?1",
            params![cutoff],
        )?;
        Ok(deleted)
    }

    // ---- статистика ----

    pub fn stats(&self) -> Result<Stats> {
        let mut stats = Stats::default();
        let counts: std::collections::BTreeMap<String, i64> = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM media_items WHERE deleted = 0 GROUP BY status")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        stats.total = counts.values().sum();
        stats.want = counts.get("want").copied().unwrap_or(0);
        stats.in_progress = counts.get("in_progress").copied().unwrap_or(0);
        stats.paused = counts.get("paused").copied().unwrap_or(0);
        stats.completed = counts.get("completed").copied().unwrap_or(0);
        stats.dropped = counts.get("dropped").copied().unwrap_or(0);
        stats.deferred = counts.get("deferred").copied().unwrap_or(0);
        stats.completion_percent = if stats.total > 0 {
            (stats.completed * 100 + stats.total / 2) / stats.total
        } else {
            0
        };

        let mut stmt = self.conn.prepare(
            "SELECT item_type, COUNT(*) FROM media_items WHERE deleted = 0 GROUP BY item_type",
        )?;
        stats.by_type = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<std::result::Result<_, _>>()?;

        let (rated, average) = self.conn.query_row(
            "SELECT COUNT(*), AVG(rating) FROM media_items WHERE deleted = 0 AND rating IS NOT NULL",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<f64>>(1)?)),
        )?;
        stats.rated = rated;
        stats.average_rating = average.map(|v| (v * 10.0).round() / 10.0);
        Ok(stats)
    }
    /// Список коллекций с количеством записей; sorted by position, then name.
    pub fn list_collections(&self) -> Result<Vec<Collection>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.name, c.description, c.cover, c.position,
                    c.created_at, c.updated_at,
                    (SELECT COUNT(*) FROM collection_items ci
                     WHERE ci.collection_id = c.id) AS item_count
             FROM collections c
             ORDER BY c.position, c.name",
        )?;
        let list = stmt
            .query_map([], row_to_collection)?
            .collect::<std::result::Result<_, _>>()?;
        Ok(list)
    }

    /// Одна коллекция со своими записями (в порядке добавления).
    pub fn get_collection(&self, id: &str) -> Result<CollectionWithItems> {
        let collection: Collection = self
            .conn
            .query_row(
                "SELECT c.id, c.name, c.description, c.cover, c.position,
                        c.created_at, c.updated_at,
                        (SELECT COUNT(*) FROM collection_items ci
                         WHERE ci.collection_id = c.id) AS item_count
                 FROM collections c WHERE c.id = ?1",
                params![id],
                row_to_collection,
            )
            .map_err(|err| match err {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })?;
        let items = self.collection_items(id)?;
        Ok(CollectionWithItems { collection, items })
    }

    fn collection_items(&self, collection_id: &str) -> Result<Vec<crate::dto::MediaItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.title, m.original_title, m.item_type, m.year, m.description, m.cover,
                    m.genres, m.status, m.priority, m.rating, m.rating_note, m.runtime, m.pages, m.total_chapters,
                    m.total_episodes, m.seasons, m.progress, m.source, m.external_provider, m.external_id,
                    m.source_url, m.tags, m.added_at, m.updated_at, m.completed_at, m.snoozed_until,
                    m.last_interaction_at, m.estimated_minutes FROM media_items m
             JOIN collection_items ci ON ci.item_id = m.id
             WHERE ci.collection_id = ?1 AND m.deleted = 0
             ORDER BY ci.position, ci.added_at",
        )?;
        let items = stmt
            .query_map(params![collection_id], crate::repository::row_to_item_pub)?
            .collect::<std::result::Result<_, _>>()?;
        Ok(items)
    }

    /// Создание коллекции; имя уникально (case-insensitive, как у тегов).
    pub fn create_collection(&self, input: &CollectionInput) -> Result<Collection> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(MyShelfError::Validation(
                "Название коллекции не может быть пустым".into(),
            ));
        }
        if name.len() > 80 {
            return Err(MyShelfError::Validation(
                "Название коллекции длиннее 80 символов".into(),
            ));
        }
        // SQLite LOWER() сворачивает только ASCII; кириллические названия
        // сравниваются в Rust (как текстовый поиск по библиотеке).
        let existing: Vec<String> = self
            .conn
            .prepare("SELECT name FROM collections")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?;
        if existing
            .iter()
            .any(|other| other.to_lowercase() == name.to_lowercase())
        {
            return Err(MyShelfError::Validation(format!(
                "Коллекция «{name}» уже существует"
            )));
        }
        let id = new_id("col");
        let created = now();
        let position: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM collections",
            [],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO collections (id, name, description, cover, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, name, input.description, input.cover, position, created],
        )?;
        self.get_collection_row(&id)
    }

    fn get_collection_row(&self, id: &str) -> Result<Collection> {
        self.conn
            .query_row(
                "SELECT c.id, c.name, c.description, c.cover, c.position,
                        c.created_at, c.updated_at,
                        (SELECT COUNT(*) FROM collection_items ci
                         WHERE ci.collection_id = c.id) AS item_count
                 FROM collections c WHERE c.id = ?1",
                params![id],
                row_to_collection,
            )
            .map_err(|err| match err {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })
    }

    /// Переименовать / сменить описание и обложку коллекции.
    pub fn update_collection(&self, id: &str, input: &CollectionInput) -> Result<()> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(MyShelfError::Validation(
                "Название коллекции не может быть пустым".into(),
            ));
        }
        let existing: Vec<String> = self
            .conn
            .prepare("SELECT name FROM collections WHERE id != ?1")?
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?;
        if existing
            .iter()
            .any(|other| other.to_lowercase() == name.to_lowercase())
        {
            return Err(MyShelfError::Validation(format!(
                "Коллекция «{name}» уже существует"
            )));
        }
        let changed = self.conn.execute(
            "UPDATE collections SET name = ?2, description = ?3, cover = ?4,
             updated_at = ?5 WHERE id = ?1",
            params![id, name, input.description, input.cover, now()],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        Ok(())
    }

    /// Удалить коллекцию (записи библиотеки не затрагиваются).
    pub fn delete_collection(&self, id: &str) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM collection_items WHERE collection_id = ?1",
            params![id],
        )?;
        let changed = tx.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Добавить произведение в коллекцию. Дубликат — ошибка валидации.
    pub fn add_item_to_collection(&self, collection_id: &str, item_id: &str) -> Result<()> {
        let item_exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE id = ?1 AND deleted = 0",
            params![item_id],
            |r| r.get(0),
        )?;
        if item_exists == 0 {
            return Err(MyShelfError::NotFound);
        }
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM collection_items WHERE collection_id = ?1 AND item_id = ?2",
            params![collection_id, item_id],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Err(MyShelfError::Validation(
                "Произведение уже в коллекции".into(),
            ));
        }
        let position: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM collection_items WHERE collection_id = ?1",
            params![collection_id],
            |r| r.get(0),
        )?;
        let changed = self.conn.execute(
            "INSERT INTO collection_items (collection_id, item_id, added_at, position)
             VALUES (?1, ?2, ?3, ?4)",
            params![collection_id, item_id, now(), position],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        self.conn.execute(
            "UPDATE collections SET updated_at = ?2 WHERE id = ?1",
            params![collection_id, now()],
        )?;
        Ok(())
    }

    /// Убрать произведение из коллекции.
    pub fn remove_item_from_collection(&self, collection_id: &str, item_id: &str) -> Result<()> {
        let changed = self.conn.execute(
            "DELETE FROM collection_items WHERE collection_id = ?1 AND item_id = ?2",
            params![collection_id, item_id],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        Ok(())
    }

    /// Undo удаления записи: мягко удалённая запись возвращается на полку.
    /// Назначения адвента не восстанавливаются — их строит заново генератор.
    pub fn restore_item(&self, id: &str) -> Result<crate::dto::MediaItem> {
        let tx = self.conn.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE media_items SET deleted = 0, deleted_at = NULL, updated_at = ?2
             WHERE id = ?1 AND deleted = 1",
            params![id, now()],
        )?;
        if changed == 0 {
            tx.commit().ok();
            return Err(MyShelfError::NotFound);
        }
        tx.commit()?;
        self.get_item(id)
    }
}

/// Валидированное применение payload поверх существующей записи внутри транзакции.
/// Используется из операций в `actions.rs` и `set_item_status`, чтобы extra
/// и статус применялись атомарно.
pub(crate) fn apply_payload_on(conn: &Connection, id: &str, payload: &ItemPayload) -> Result<()> {
    let repo_view = RepositoryView { conn };
    let item = repo_view.get_item(id)?;
    let mut updated = item;
    apply_fields(&mut updated, payload)?;
    let genres = serde_json::to_string(&updated.genres)?;
    let tags = serde_json::to_string(&updated.tags)?;
    let progress = serialize_progress(&updated.progress)?;
    conn.execute(
        "UPDATE media_items SET title=?2, original_title=?3, item_type=?4, year=?5,
         description=?6, cover=?7, genres=?8, priority=?9, runtime=?10, pages=?11,
         total_chapters=?12, total_episodes=?13, seasons=?14, progress=?15, source=?16,
         external_provider=?17, external_id=?18, source_url=?19, tags=?20,
         snoozed_until=?21, updated_at=?22, estimated_minutes=?23
         WHERE id=?1",
        params![
            id,
            updated.title,
            updated.original_title,
            updated.item_type,
            updated.year,
            updated.description,
            updated.cover,
            genres,
            updated.priority,
            updated.runtime,
            updated.pages,
            updated.total_chapters,
            updated.total_episodes,
            updated.seasons,
            progress,
            updated.source,
            updated.external_provider,
            updated.external_id,
            updated.source_url,
            tags,
            updated.snoozed_until,
            now(),
            updated.estimated_minutes,
        ],
    )?;
    Ok(())
}

/// Транзакция — `&Connection` без владения; читает те же таблицы.
struct RepositoryView<'a> {
    conn: &'a Connection,
}

impl RepositoryView<'_> {
    fn get_item(&self, id: &str) -> Result<MediaItem> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {SELECT_ITEM_COLUMNS} FROM media_items WHERE deleted = 0 AND id = ?1"
                ),
                params![id],
                row_to_item,
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })
    }
}

fn apply_fields(item: &mut MediaItem, payload: &ItemPayload) -> Result<()> {
    if let Some(title) = payload.title.as_deref() {
        let title = title.trim();
        validate_title(title)?;
        item.title = title.to_string();
    }
    if let Some(kind) = payload.item_type.as_deref() {
        if !is_valid_item_type(kind) {
            return Err(MyShelfError::Validation(format!(
                "Неизвестный тип произведения: {kind}"
            )));
        }
        item.item_type = kind.to_string();
    }
    validate_priority(payload.priority)?;
    if let Some(priority) = payload.priority {
        item.priority = priority;
    }
    if let Some(Some(year)) = payload.year {
        validate_year(year)?;
    }
    if let Some(Some(runtime)) = payload.runtime {
        validate_runtime(runtime)?;
    }
    if let Some(genres) = &payload.genres {
        item.genres = genres.clone();
    }
    if let Some(tags) = &payload.tags {
        item.tags = crate::tags::normalize_tags(tags)?;
    }
    let type_changed = payload
        .item_type
        .as_deref()
        .map(|kind| kind != item.item_type)
        .unwrap_or(false);
    if let Some(progress) = &payload.progress {
        // Форма редактирования может прислать прогресс, собранный до смены
        // типа: чужие новому типу поля отбрасываются, совместимые сохраняются
        // — редактирование карточки не теряет прогресс (Этап A).
        // Полностью чужой типу прогресс — ошибка (atomicity: extra либо
        // применяется целиком, либо отклоняется).
        let filtered = filter_progress_for_type(item.item_type.as_str(), progress);
        let filtered_empty = filtered.as_object().map(|o| o.is_empty()).unwrap_or(true);
        let raw_empty = progress.as_object().map(|o| o.is_empty()).unwrap_or(true);
        if !raw_empty && filtered_empty {
            return Err(MyShelfError::Validation(
                "Прогресс не содержит полей, относящихся к этому типу произведения".into(),
            ));
        }
        validate_progress(&item.item_type, &filtered)?;
        item.progress = if filtered_empty { None } else { Some(filtered) };
    } else if type_changed {
        // Тип сменили без явного прогресса: оставляем только совместимую часть.
        if let Some(existing) = &item.progress {
            let filtered = filter_progress_for_type(item.item_type.as_str(), existing);
            item.progress = if filtered.as_object().map(|o| o.is_empty()).unwrap_or(true) {
                None
            } else {
                Some(filtered)
            };
        }
    }
    if payload.original_title.is_some() {
        item.original_title = flatten(&payload.original_title);
    }
    if payload.year.is_some() {
        item.year = flatten(&payload.year);
    }
    if payload.description.is_some() {
        item.description = flatten(&payload.description);
    }
    if payload.cover.is_some() {
        item.cover = Some(
            flatten(&payload.cover)
                .filter(|c| !c.trim().is_empty())
                .unwrap_or_else(|| "assets/poster-generic.svg".to_string()),
        );
    }
    if payload.runtime.is_some() {
        item.runtime = flatten(&payload.runtime);
    }
    if payload.pages.is_some() {
        item.pages = flatten(&payload.pages);
    }
    if payload.total_chapters.is_some() {
        item.total_chapters = flatten(&payload.total_chapters);
    }
    if payload.total_episodes.is_some() {
        item.total_episodes = flatten(&payload.total_episodes);
    }
    if payload.seasons.is_some() {
        item.seasons = flatten(&payload.seasons);
    }
    if payload.snoozed_until.is_some() {
        item.snoozed_until = flatten(&payload.snoozed_until);
    }
    if payload.estimated_minutes.is_some() {
        if let Some(v) = flatten(&payload.estimated_minutes) {
            if !(0..=100_000).contains(&v) {
                return Err(MyShelfError::Validation(
                    "Оценка длительности — от 0 до 100 000 минут".into(),
                ));
            }
            item.estimated_minutes = Some(v);
        } else {
            item.estimated_minutes = None;
        }
    }
    if payload.source.is_some() {
        item.source = flatten(&payload.source);
    }
    if payload.source_url.is_some() {
        item.source_url = flatten(&payload.source_url);
    }
    Ok(())
}

fn flatten<T>(value: &Option<Option<T>>) -> Option<T>
where
    T: Clone,
{
    value.clone().flatten()
}

fn serialize_progress(progress: &Option<serde_json::Value>) -> Result<Option<String>> {
    progress
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(Into::into)
}

fn action_from_row(row: &Row) -> rusqlite::Result<UserAction> {
    let value_json: Option<String> = row.get("value_json")?;
    Ok(UserAction {
        id: row.get("id")?,
        item_id: row.get("item_id")?,
        action_type: row.get("action_type")?,
        value: value_json.and_then(|v| serde_json::from_str(&v).ok()),
        created_at: row.get("created_at")?,
    })
}

fn validate_title(title: &str) -> Result<()> {
    if title.is_empty() {
        return Err(MyShelfError::Validation("Название обязательно".into()));
    }
    if title.chars().count() > 180 {
        return Err(MyShelfError::Validation(
            "Название длиннее 180 символов".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_status(status: &str) -> Result<()> {
    if !is_valid_status(status) {
        return Err(MyShelfError::Validation(format!(
            "Неизвестный статус: {status}"
        )));
    }
    Ok(())
}

fn validate_priority(priority: Option<i64>) -> Result<()> {
    if let Some(priority) = priority {
        if !(1..=3).contains(&priority) {
            return Err(MyShelfError::Validation(
                "Приоритет должен быть от 1 до 3".into(),
            ));
        }
    }
    Ok(())
}

fn validate_year(year: i64) -> Result<()> {
    if !(1000..=3000).contains(&year) {
        return Err(MyShelfError::Validation(
            "Год вне допустимого диапазона".into(),
        ));
    }
    Ok(())
}

fn validate_runtime(runtime: i64) -> Result<()> {
    if runtime < 0 {
        return Err(MyShelfError::Validation(
            "Продолжительность не может быть отрицательной".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_rating(rating: i64) -> Result<()> {
    if !(1..=10).contains(&rating) {
        return Err(MyShelfError::Validation(
            "Оценка должна быть от 1 до 10".into(),
        ));
    }
    Ok(())
}

/// Прогресс проверяется по типу (Этап A): у каждого типа своё подмножество
/// полей и диапазонов; ключи чужого типа — ошибка валидации.
pub(crate) fn validate_progress(item_type: &str, progress: &serde_json::Value) -> Result<()> {
    let parsed: Progress = serde_json::from_value(progress.clone())
        .map_err(|e| MyShelfError::Validation(format!("Прогресс повреждён: {e}")))?;
    let bad = |field: &str| {
        Err(MyShelfError::Validation(format!(
            "Некорректное значение прогресса: {field}"
        )))
    };
    let bad_date = |field: &str| {
        Err(MyShelfError::Validation(format!(
            "Некорректная дата в прогрессе: {field}"
        )))
    };

    // 1. Только ключи, разрешённые для этого типа медиа (Этап A).
    let allowed = crate::dto::allowed_progress_keys(item_type).ok_or_else(|| {
        MyShelfError::Validation(format!("Неизвестный тип произведения: {item_type}"))
    })?;
    if let Some(obj) = progress.as_object() {
        for key in obj.keys() {
            // serde-поле `watchedAt` в JSON называется watchedAt и т.д.
            if !allowed.contains(&key.as_str()) {
                return Err(MyShelfError::Validation(format!(
                    "Поле прогресса «{key}» не относится к типу «{item_type}»"
                )));
            }
            if obj
                .get(key)
                .map(serde_json::Value::is_null)
                .unwrap_or(false)
            {
                // null = очистить поле: допустимо, значение проигнорируется.
            }
        }
    }

    let has_any = parsed.season.is_some()
        || parsed.episode.is_some()
        || parsed.chapter.is_some()
        || parsed.volume.is_some()
        || parsed.page.is_some()
        || parsed.percent.is_some()
        || parsed.watched.is_some()
        || parsed.watched_at.is_some()
        || parsed.replays.is_some()
        || parsed.episodes_watched.is_some()
        || parsed.season_completed.is_some()
        || parsed.play_status.is_some()
        || parsed.started_at.is_some()
        || parsed.game_completed_at.is_some()
        || parsed.hours_played.is_some()
        || parsed.note.is_some();
    let _ = has_any;

    // 2. Даты: только валидный RFC 3339.
    for (label, value) in [
        ("watchedAt", &parsed.watched_at),
        ("startedAt", &parsed.started_at),
        ("completedAt", &parsed.game_completed_at),
    ] {
        if let Some(ts) = value {
            if crate::recommendations::parse_ts(ts).is_none() {
                return bad_date(label);
            }
        }
    }

    match item_type {
        "series" => {
            if parsed.season.unwrap_or(1) < 1 || parsed.episode.unwrap_or(1) < 1 {
                return bad("сезон и серия должны быть не меньше 1");
            }
            if parsed.episodes_watched.unwrap_or(0) < 0 {
                return bad("число просмотренных серий не может быть отрицательным");
            }
        }
        "anime" => {
            if parsed.season.unwrap_or(1) < 1 || parsed.episode.unwrap_or(1) < 1 {
                return bad("сезон и серия должны быть не меньше 1");
            }
        }
        "manga" => {
            if parsed.chapter.unwrap_or(0) < 0 {
                return bad("глава не может быть отрицательной");
            }
            if parsed.volume.unwrap_or(0) < 0 {
                return bad("том не может быть отрицательным");
            }
        }
        "book" => {
            if parsed.page.unwrap_or(0) < 0 {
                return bad("страница не может быть отрицательной");
            }
            if let Some(percent) = parsed.percent {
                if !(0..=100).contains(&percent) {
                    return bad("процент должен быть от 0 до 100");
                }
            }
        }
        "movie" => {
            if parsed.replays.unwrap_or(0) < 0 {
                return bad("число повторных просмотров не может быть отрицательным");
            }
            if let Some(false) = parsed.watched {
                if parsed.watched_at.is_some() {
                    return bad("дата просмотра несовместима с непросмотренным фильмом");
                }
            }
        }
        "video" => {}
        "game" => {
            if let Some(status) = &parsed.play_status {
                if !crate::dto::is_valid_play_status(status) {
                    return bad(format!("неизвестный статус прохождения: {status}").as_str());
                }
            }
            if let Some(hours) = parsed.hours_played {
                if !(0.0..=100_000.0).contains(&hours) {
                    return bad("часы должны быть от 0 до 100 000");
                }
            }
        }
        _ => {
            let _ = has_any;
        }
    }
    Ok(())
}

/// Оставляет только ключи, допустимые для типа `item_type`, и нормализует
/// значения (в частности, null → отсутствие поля). Используется при смене
/// типа произведения: чужие типу поля прогресса отбрасываются вместо ошибки,
/// чтобы редактирование карточки не теряло совместимую часть прогресса.
pub(crate) fn filter_progress_for_type(
    item_type: &str,
    progress: &serde_json::Value,
) -> serde_json::Value {
    let allowed = match crate::dto::allowed_progress_keys(item_type) {
        Some(keys) => keys,
        None => return serde_json::json!({}),
    };
    let Some(obj) = progress.as_object() else {
        return serde_json::json!({});
    };
    let mut out = serde_json::Map::new();
    for (key, value) in obj {
        if allowed.contains(&key.as_str()) && !value.is_null() {
            out.insert(key.clone(), value.clone());
        }
    }
    serde_json::Value::Object(out)
}

/// Общий тестовый хелпер: in-memory БД с применёнными мутациями.
#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn repo_with(mutator: impl FnOnce(&Repository)) -> Repository {
        let repo = Repository::open_in_memory().expect("открыть in-memory БД");
        mutator(&repo);
        repo
    }
}

#[cfg(test)]
mod collection_tests {
    use super::*;
    use crate::dto::CollectionInput;
    use crate::test_support::temp_repo;

    fn sample_payload(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            ..Default::default()
        }
    }

    fn sample_input(name: &str) -> CollectionInput {
        CollectionInput {
            name: name.into(),
            description: None,
            cover: None,
        }
    }

    #[test]
    fn collections_crud_roundtrip() {
        let (repo, _dir) = temp_repo();
        let item = repo.create_item(&sample_payload("Дюна")).unwrap();
        let col = repo
            .create_collection(&sample_input("Зимние вечера"))
            .unwrap();
        assert_eq!(col.item_count, 0);

        repo.add_item_to_collection(&col.id, &item.id).unwrap();
        let with_items = repo.get_collection(&col.id).unwrap();
        assert_eq!(with_items.collection.item_count, 1);
        assert_eq!(with_items.items.len(), 1);
        assert_eq!(with_items.items[0].title, "Дюна");

        // Дубликат отклоняется.
        assert!(repo.add_item_to_collection(&col.id, &item.id).is_err());

        repo.remove_item_from_collection(&col.id, &item.id).unwrap();
        assert_eq!(
            repo.get_collection(&col.id).unwrap().collection.item_count,
            0
        );

        assert!(repo.delete_collection(&col.id).unwrap());
        assert!(repo.get_collection(&col.id).is_err());
        // Произведение остаётся на полке.
        assert!(repo.get_item(&item.id).is_ok());
    }

    #[test]
    fn collections_reject_duplicate_name_and_empty() {
        let (repo, _dir) = temp_repo();
        repo.create_collection(&sample_input("Марафон")).unwrap();
        assert!(repo.create_collection(&sample_input("мАраФон")).is_err());
        assert!(repo.create_collection(&sample_input("   ")).is_err());
    }

    #[test]
    fn collections_update_and_missing_item() {
        let (repo, _dir) = temp_repo();
        let col = repo.create_collection(&sample_input("Классика")).unwrap();
        repo.update_collection(
            &col.id,
            &CollectionInput {
                name: "Классика 20 века".into(),
                description: Some("Проверенный список".into()),
                cover: None,
            },
        )
        .unwrap();
        assert_eq!(repo.list_collections().unwrap()[0].name, "Классика 20 века");

        // Несуществующее произведение в коллекцию не добавляется.
        assert!(repo
            .add_item_to_collection(&col.id, "item_missing")
            .is_err());
    }

    #[test]
    fn restore_deleted_item() {
        let (repo, _dir) = temp_repo();
        let item = repo.create_item(&sample_payload("Интерстеллар")).unwrap();
        repo.delete_item(&item.id).unwrap();
        assert!(repo.get_item(&item.id).is_err());

        let restored = repo.restore_item(&item.id).unwrap();
        assert_eq!(restored.title, "Интерстеллар");
        assert!(repo.get_item(&item.id).is_ok());

        // Повторный restore уже живой записи — NotFound, без ошибок состояния.
        assert!(repo.restore_item(&item.id).is_err());
    }
}
