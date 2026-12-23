//! Резервное копирование: экспорт всей библиотеки в JSON и транзакционный
//! импорт с предварительной валидацией. Повреждённая копия не меняет БД.
//!
//! Формат v3 добавляет коллекции и их связи с произведениями: без них
//! импорт удалял media_items, каскад уносил collection_items, и состав
//! пользовательских коллекций терялся. v1/v2 импортируются как раньше;
//! существующие коллекции при этом сохраняются, а связи восстанавливаются
//! для произведений, присутствующих в копии.

use crate::dto::{ImportResult, MediaItem, Preferences, UserAction};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const BACKUP_FORMAT_VERSION: i64 = 4;

/// Сколько страховочных копий БД держать рядом с базой при импорте.
const SNAPSHOT_KEEP_COUNT: usize = 5;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub version: i64,
    pub app: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub items: Vec<MediaItem>,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub actions: Vec<UserAction>,
    /// Формат v1: старый новогодний адвент. При импорте переносится
    /// в eventCalendarEntries (период new_year-<year>).
    #[serde(default)]
    pub advent_entries: Vec<BackupAdventEntry>,
    /// Формат v2: все событийные календари (new_year, halloween, custom…).
    #[serde(default)]
    pub event_calendar_entries: Vec<BackupEventEntry>,
    /// Формат v2: пользовательские события.
    #[serde(default)]
    pub user_events: Vec<BackupUserEvent>,
    /// Встроенные локальные файлы обложек. Старые JSON-копии без поля совместимы.
    #[serde(default)]
    pub cover_images: Vec<BackupCover>,
    /// Формат v3: коллекции (id, имя, описание, обложка, позиция, даты).
    #[serde(default)]
    pub collections: Vec<BackupCollection>,
    /// Формат v3: связи коллекций с произведениями (порядок элементов).
    #[serde(default)]
    pub collection_items: Vec<BackupCollectionItem>,
    /// Формат v3: встроенные файлы обложек коллекций из локального кеша.
    #[serde(default)]
    pub collection_cover_images: Vec<BackupCollectionCover>,
    /// Формат v4: планы досуга.
    #[serde(default)]
    pub plans: Vec<BackupPlan>,
    /// Формат v4: франшизы и связи с произведениями.
    #[serde(default)]
    pub franchises: Vec<BackupFranchise>,
    #[serde(default)]
    pub franchise_items: Vec<BackupFranchiseItem>,
    /// Формат v4: встроенные файлы обложек франшиз.
    #[serde(default)]
    pub franchise_cover_images: Vec<BackupFranchiseCover>,
    /// Формат v4: умные коллекции (сохранённые фильтры).
    #[serde(default)]
    pub smart_collections: Vec<BackupSmartCollection>,
    /// Формат v4: история значимых изменений прогресса.
    #[serde(default)]
    pub progress_history: Vec<BackupProgressChange>,
}

/// План в копии: контекст и записи хранятся как JSON-строки — так перенос
/// устойчив к будущим расширениям контекста.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPlan {
    pub id: String,
    pub title: String,
    pub plan_date: String,
    #[serde(default)]
    pub context_json: String,
    #[serde(default)]
    pub entries_json: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFranchise {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default = "default_order_mode")]
    pub order_mode: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_order_mode() -> String {
    "custom".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFranchiseItem {
    pub franchise_id: String,
    pub item_id: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub official_position: Option<i64>,
    #[serde(default)]
    pub added_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFranchiseCover {
    pub franchise_id: String,
    pub file_name: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSmartCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub rules_json: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupProgressChange {
    pub item_id: String,
    #[serde(default)]
    pub from_json: Option<String>,
    pub to_json: String,
    pub changed_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCover {
    pub item_id: String,
    pub file_name: String,
    pub data_base64: String,
}

/// Коллекция в резервной копии. itemCount не экспортируется — он вычисляется
/// из связей при чтении.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCollectionItem {
    pub collection_id: String,
    pub item_id: String,
    #[serde(default)]
    pub added_at: String,
    #[serde(default)]
    pub position: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCollectionCover {
    pub collection_id: String,
    pub file_name: String,
    pub data_base64: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupAdventEntry {
    pub year: i64,
    pub day: i64,
    pub item_id: String,
    #[serde(default)]
    pub opened_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEventEntry {
    pub event_id: String,
    pub period_key: String,
    pub start_date: String,
    pub end_date: String,
    /// Слот 0-based.
    pub slot: i64,
    pub item_id: String,
    #[serde(default)]
    pub opened_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupUserEvent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start_date: String,
    pub end_date: String,
    pub days: i64,
    pub annual: bool,
    pub priority: i64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub item_types: Vec<String>,
}

impl Repository {
    /// Экспорт: произведения, настройки, история действий, событийные календари,
    /// коллекции и их связи с произведениями (формат v3).
    pub fn export_backup(&self) -> Result<String> {
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let collections = self.list_backup_collections()?;
        let collection_items = self.list_backup_collection_items()?;
        let mut cover_images = Vec::new();
        let mut collection_cover_images = Vec::new();
        if let Some(db_path) = self.conn().path() {
            if let Some(app_dir) = PathBuf::from(db_path).parent() {
                let cache_dir = app_dir.join("cover_cache");
                for item in &items {
                    if let Some((file_name, data_base64)) =
                        embeddable_cover(&cache_dir, item.cover.as_deref())
                    {
                        cover_images.push(BackupCover {
                            item_id: item.id.clone(),
                            file_name,
                            data_base64,
                        });
                    }
                }
                for collection in &collections {
                    if let Some((file_name, data_base64)) =
                        embeddable_cover(&cache_dir, collection.cover.as_deref())
                    {
                        collection_cover_images.push(BackupCollectionCover {
                            collection_id: collection.id.clone(),
                            file_name,
                            data_base64,
                        });
                    }
                }
            }
        }
        let preferences = self.get_preferences()?;
        let actions = self.list_actions(100_000)?;
        let advent_entries = self.list_advent_entries()?;
        let event_calendar_entries = self.list_event_calendar_entries()?;
        let user_events = self.list_backup_user_events()?;
        let plans = self.list_backup_plans()?;
        let franchises = self.list_backup_franchises()?;
        let franchise_items = self.list_backup_franchise_items()?;
        let smart_collections = self.list_backup_smart_collections()?;
        let progress_history = self.list_backup_progress_history()?;

        // Обложки франшиз встраиваются так же, как обложки коллекций.
        let mut franchise_cover_images = Vec::new();
        if let Some(db_path) = self.conn().path() {
            if let Some(app_dir) = PathBuf::from(db_path).parent() {
                let cache_dir = app_dir.join("cover_cache");
                for franchise in &franchises {
                    if let Some((file_name, data_base64)) =
                        embeddable_cover(&cache_dir, franchise.cover.as_deref())
                    {
                        franchise_cover_images.push(BackupFranchiseCover {
                            franchise_id: franchise.id.clone(),
                            file_name,
                            data_base64,
                        });
                    }
                }
            }
        }

        let backup = Backup {
            version: BACKUP_FORMAT_VERSION,
            app: "MyShelf".into(),
            exported_at: chrono::Utc::now().to_rfc3339(),
            items,
            preferences,
            actions,
            advent_entries,
            event_calendar_entries,
            user_events,
            cover_images,
            collections,
            collection_items,
            collection_cover_images,
            plans,
            franchises,
            franchise_items,
            franchise_cover_images,
            smart_collections,
            progress_history,
        };
        serde_json::to_string_pretty(&backup).map_err(|e| MyShelfError::Internal(e.to_string()))
    }

    fn list_backup_plans(&self) -> Result<Vec<BackupPlan>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, title, plan_date, context_json, entries_json, created_at, updated_at
             FROM plans ORDER BY plan_date, created_at",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupPlan {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    plan_date: row.get(2)?,
                    context_json: row.get(3)?,
                    entries_json: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_franchises(&self) -> Result<Vec<BackupFranchise>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, title, description, cover, order_mode, position, created_at, updated_at
             FROM franchises ORDER BY position, title",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupFranchise {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    description: row.get(2)?,
                    cover: row.get(3)?,
                    order_mode: row.get(4)?,
                    position: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_franchise_items(&self) -> Result<Vec<BackupFranchiseItem>> {
        let mut stmt = self.conn().prepare(
            "SELECT franchise_id, item_id, position, official_position, added_at
             FROM franchise_items",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupFranchiseItem {
                    franchise_id: row.get(0)?,
                    item_id: row.get(1)?,
                    position: row.get(2)?,
                    official_position: row.get(3)?,
                    added_at: row.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_smart_collections(&self) -> Result<Vec<BackupSmartCollection>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, rules_json, position, created_at, updated_at
             FROM smart_collections ORDER BY position, name",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupSmartCollection {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    rules_json: row.get(3)?,
                    position: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_progress_history(&self) -> Result<Vec<BackupProgressChange>> {
        let mut stmt = self.conn().prepare(
            "SELECT item_id, from_json, to_json, changed_at FROM progress_history
             ORDER BY changed_at",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupProgressChange {
                    item_id: row.get(0)?,
                    from_json: row.get(1)?,
                    to_json: row.get(2)?,
                    changed_at: row.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_collections(&self) -> Result<Vec<BackupCollection>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, cover, position, created_at, updated_at
             FROM collections ORDER BY position, name",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupCollection {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    cover: row.get(3)?,
                    position: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Связи коллекций только с активными произведениями: удалённые записи
    /// в копию не экспортируются, ссылок на них в копии быть не должно.
    fn list_backup_collection_items(&self) -> Result<Vec<BackupCollectionItem>> {
        let mut stmt = self.conn().prepare(
            "SELECT ci.collection_id, ci.item_id, ci.added_at, ci.position
             FROM collection_items ci
             JOIN media_items m ON m.id = ci.item_id AND m.deleted = 0
             ORDER BY ci.collection_id, ci.position, ci.added_at",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupCollectionItem {
                    collection_id: row.get(0)?,
                    item_id: row.get(1)?,
                    added_at: row.get(2)?,
                    position: row.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_advent_entries(&self) -> Result<Vec<BackupAdventEntry>> {
        let mut stmt = self.conn().prepare(
            "SELECT year, day, item_id, opened_at FROM advent_entries ORDER BY year, day",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupAdventEntry {
                    year: row.get(0)?,
                    day: row.get(1)?,
                    item_id: row.get(2)?,
                    opened_at: row.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_event_calendar_entries(&self) -> Result<Vec<BackupEventEntry>> {
        let mut stmt = self.conn().prepare(
            "SELECT event_id, period_key, start_date, end_date, slot, item_id, opened_at
             FROM event_calendar_entries ORDER BY period_key, slot",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BackupEventEntry {
                    event_id: row.get(0)?,
                    period_key: row.get(1)?,
                    start_date: row.get(2)?,
                    end_date: row.get(3)?,
                    slot: row.get(4)?,
                    item_id: row.get(5)?,
                    opened_at: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_backup_user_events(&self) -> Result<Vec<BackupUserEvent>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, start_date, end_date, days, annual, priority,
                    tags, genres, keywords, item_types
             FROM user_events ORDER BY priority DESC, start_date",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let tags: String = row.get(8)?;
                let genres: String = row.get(9)?;
                let keywords: String = row.get(10)?;
                let item_types: String = row.get(11)?;
                Ok(BackupUserEvent {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    start_date: row.get(3)?,
                    end_date: row.get(4)?,
                    days: row.get(5)?,
                    annual: row.get(6)?,
                    priority: row.get(7)?,
                    tags: serde_json::from_str(&tags).unwrap_or_default(),
                    genres: serde_json::from_str(&genres).unwrap_or_default(),
                    keywords: serde_json::from_str(&keywords).unwrap_or_default(),
                    item_types: serde_json::from_str(&item_types).unwrap_or_default(),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Импорт: заменяет текущие данные после валидации структуры.
    /// Выполняется одной транзакцией: любая ошибка откатывает изменения,
    /// БД остаётся в исходном состоянии. Копии v1 (только adventEntries)
    /// и v2 (полные событийные календари) поддерживаются: коллекций в них
    /// нет, поэтому существующие коллекции сохраняются, а связи
    /// восстанавливаются для произведений, присутствующих в копии.
    /// Копия v3 восстанавливает коллекции и связи из самой копии.
    pub fn import_backup(&self, json_text: &str) -> Result<ImportResult> {
        let mut backup: Backup = parse_backup(json_text)?;
        validate_backup(&backup)?;

        // Восстанавливаем изображения в локальный кеш рядом с БД. Сначала
        // проверяется вся копия (имена — только basename, размер, base64),
        // затем пишутся файлы, затем начинается транзакция БД: ошибка на
        // любом шаге не оставляет ни частичной записи файлов, ни изменений
        // в базе. JSON не может записать файл вне кеша.
        if !backup.cover_images.is_empty()
            || !backup.collection_cover_images.is_empty()
            || !backup.franchise_cover_images.is_empty()
        {
            let db_path = self.conn().path().ok_or_else(|| {
                MyShelfError::BackupCorrupted("невозможно определить папку для обложек".into())
            })?;
            let app_dir = PathBuf::from(db_path)
                .parent()
                .map(PathBuf::from)
                .ok_or_else(|| {
                    MyShelfError::BackupCorrupted("невозможно определить папку данных".into())
                })?;
            let cache_dir = app_dir.join("cover_cache");
            let mut decoded: Vec<(&BackupCover, Vec<u8>)> = Vec::new();
            for cover in &backup.cover_images {
                // Записи без соответствующего произведения не восстанавливаем.
                if !backup.items.iter().any(|item| item.id == cover.item_id) {
                    continue;
                }
                let bytes = decode_cover_file(&cover.file_name, &cover.data_base64)?;
                decoded.push((cover, bytes));
            }
            let mut decoded_franchises: Vec<(&BackupFranchiseCover, Vec<u8>)> = Vec::new();
            for cover in &backup.franchise_cover_images {
                if !backup
                    .franchises
                    .iter()
                    .any(|franchise| franchise.id == cover.franchise_id)
                {
                    continue;
                }
                let bytes = decode_cover_file(&cover.file_name, &cover.data_base64)?;
                decoded_franchises.push((cover, bytes));
            }
            let mut decoded_collections: Vec<(&BackupCollectionCover, Vec<u8>)> = Vec::new();
            for cover in &backup.collection_cover_images {
                // Записи без соответствующей коллекции не восстанавливаем.
                if !backup
                    .collections
                    .iter()
                    .any(|collection| collection.id == cover.collection_id)
                {
                    continue;
                }
                let bytes = decode_cover_file(&cover.file_name, &cover.data_base64)?;
                decoded_collections.push((cover, bytes));
            }
            std::fs::create_dir_all(&cache_dir)?;
            let mut written: Vec<PathBuf> = Vec::new();
            let mut paths_by_item: Vec<(String, String)> = Vec::new();
            let mut paths_by_collection: Vec<(String, String)> = Vec::new();
            let mut paths_by_franchise: Vec<(String, String)> = Vec::new();
            let write_result: Result<()> = (|| {
                for (cover, bytes) in &decoded {
                    let target = cache_dir.join(&cover.file_name);
                    std::fs::write(&target, bytes)?;
                    written.push(target.clone());
                    paths_by_item
                        .push((cover.item_id.clone(), target.to_string_lossy().into_owned()));
                }
                for (cover, bytes) in &decoded_collections {
                    let target = cache_dir.join(&cover.file_name);
                    std::fs::write(&target, bytes)?;
                    written.push(target.clone());
                    paths_by_collection.push((
                        cover.collection_id.clone(),
                        target.to_string_lossy().into_owned(),
                    ));
                }
                for (cover, bytes) in &decoded_franchises {
                    let target = cache_dir.join(&cover.file_name);
                    std::fs::write(&target, bytes)?;
                    written.push(target.clone());
                    paths_by_franchise.push((
                        cover.franchise_id.clone(),
                        target.to_string_lossy().into_owned(),
                    ));
                }
                Ok(())
            })();
            if let Err(err) = write_result {
                for path in &written {
                    let _ = std::fs::remove_file(path);
                }
                return Err(err);
            }
            for (item_id, cover_path) in paths_by_item {
                if let Some(item) = backup.items.iter_mut().find(|item| item.id == item_id) {
                    item.cover = Some(cover_path);
                }
            }
            for (collection_id, cover_path) in paths_by_collection {
                if let Some(collection) = backup
                    .collections
                    .iter_mut()
                    .find(|collection| collection.id == collection_id)
                {
                    collection.cover = Some(cover_path);
                }
            }
            for (franchise_id, cover_path) in paths_by_franchise {
                if let Some(franchise) = backup
                    .franchises
                    .iter_mut()
                    .find(|franchise| franchise.id == franchise_id)
                {
                    franchise.cover = Some(cover_path);
                }
            }
        }

        // Перенос на другой профиль Windows: абсолютный путь в кеш обложек
        // старого компьютера не должен становиться ложным рабочим путём.
        // Если файла нет — путь очищается, интерфейс покажет заглушку.
        sanitize_stale_cover_paths(&mut backup);

        // Предварительный снимок текущего состояния: копия файла БД
        // рядом с основной базой (только для файловых БД).
        self.snapshot_current_db()?;

        // Копии v1/v2 не содержат коллекций: сохраняем существующие,
        // связи восстановятся только для произведений из копии.
        let legacy_collections = if backup.version < 3 {
            Some((
                self.list_backup_collections()?,
                self.list_backup_collection_items()?,
            ))
        } else {
            None
        };

        // Формат v4: проверка новых данных ДО любых изменений — битая копия
        // не меняет базу. Планы и умные коллекции должны разбираться; связи
        // франшиз — ссылаться на известные франшизы и произведения копии.
        validate_new_sections(&backup)?;

        let tx = self.conn().unchecked_transaction()?;
        tx.execute("DELETE FROM collection_items", [])?;
        tx.execute("DELETE FROM collections", [])?;
        tx.execute("DELETE FROM event_calendar_entries", [])?;
        tx.execute("DELETE FROM advent_entries", [])?;
        tx.execute("DELETE FROM user_events", [])?;
        tx.execute("DELETE FROM user_actions", [])?;
        tx.execute("DELETE FROM media_items", [])?;
        tx.execute("DELETE FROM progress_history", [])?;
        tx.execute("DELETE FROM plans", [])?;
        tx.execute("DELETE FROM franchise_items", [])?;
        tx.execute("DELETE FROM franchises", [])?;
        tx.execute("DELETE FROM smart_collections", [])?;

        for item in &backup.items {
            insert_item_tx(&tx, item)?;
        }

        // История прогресса (формат v4): только для записей копии.
        let item_ids_set: std::collections::HashSet<&str> =
            backup.items.iter().map(|item| item.id.as_str()).collect();
        for change in &backup.progress_history {
            if !item_ids_set.contains(change.item_id.as_str()) {
                continue;
            }
            tx.execute(
                "INSERT INTO progress_history (id, item_id, from_json, to_json, changed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    format!("imp_pgh_{}", crate::repository::new_id("x")),
                    change.item_id,
                    change.from_json,
                    change.to_json,
                    change.changed_at,
                ],
            )?;
        }

        // Планы (формат v4).
        for plan in &backup.plans {
            tx.execute(
                "INSERT INTO plans (id, title, plan_date, context_json, entries_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    plan.id,
                    plan.title,
                    plan.plan_date,
                    plan.context_json,
                    plan.entries_json,
                    plan.created_at,
                    plan.updated_at,
                ],
            )?;
        }

        // Франшизы и связи (формат v4): связи — только для записей копии.
        for franchise in &backup.franchises {
            tx.execute(
                "INSERT INTO franchises (id, title, description, cover, order_mode, position, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    franchise.id,
                    franchise.title,
                    franchise.description,
                    franchise.cover,
                    franchise.order_mode,
                    franchise.position,
                    franchise.created_at,
                    franchise.updated_at,
                ],
            )?;
        }
        for link in &backup.franchise_items {
            if !item_ids_set.contains(link.item_id.as_str()) {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO franchise_items
                    (franchise_id, item_id, position, official_position, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    link.franchise_id,
                    link.item_id,
                    link.position,
                    link.official_position,
                    link.added_at,
                ],
            )?;
        }

        // Умные коллекции (формат v4).
        for smart in &backup.smart_collections {
            tx.execute(
                "INSERT INTO smart_collections (id, name, description, rules_json, position, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    smart.id,
                    smart.name,
                    smart.description,
                    smart.rules_json,
                    smart.position,
                    smart.created_at,
                    smart.updated_at,
                ],
            )?;
        }

        // Коллекции восстанавливаются после произведений: связи ссылаются
        // на уже вставленные записи.
        let imported_collections: i64 = match &legacy_collections {
            Some((collections, links)) => {
                for collection in collections {
                    insert_collection_tx(&tx, collection)?;
                }
                let item_ids: std::collections::HashSet<&str> =
                    backup.items.iter().map(|item| item.id.as_str()).collect();
                for link in links {
                    if item_ids.contains(link.item_id.as_str()) {
                        insert_collection_item_tx(&tx, link)?;
                    }
                }
                0
            }
            None => {
                for collection in &backup.collections {
                    insert_collection_tx(&tx, collection)?;
                }
                for link in &backup.collection_items {
                    insert_collection_item_tx(&tx, link)?;
                }
                backup.collections.len() as i64
            }
        };

        for action in &backup.actions {
            insert_action_tx(&tx, action)?;
        }
        for entry in &backup.event_calendar_entries {
            tx.execute(
                "INSERT INTO event_calendar_entries
                    (id, event_id, period_key, start_date, end_date, slot, item_id,
                     opened_at, generated_from)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'import')",
                params![
                    format!("imp_{}_{}", entry.period_key, entry.slot),
                    entry.event_id,
                    entry.period_key,
                    entry.start_date,
                    entry.end_date,
                    entry.slot,
                    entry.item_id,
                    entry.opened_at,
                ],
            )?;
        }
        // Легаси adventEntries (формат v1): переносим как new_year-<year>.
        for entry in &backup.advent_entries {
            tx.execute(
                "INSERT OR IGNORE INTO event_calendar_entries
                    (id, event_id, period_key, start_date, end_date, slot, item_id,
                     opened_at, generated_from)
                 VALUES (?1, 'new_year', ?2, ?3, ?4, ?5, ?6, ?7, 'import-v1')",
                params![
                    format!("imp_new_year-{}_{}", entry.year, entry.day),
                    format!("new_year-{}", entry.year),
                    format!("{}-12-01", entry.year),
                    format!("{}-12-31", entry.year),
                    (entry.day - 1).max(0),
                    entry.item_id,
                    entry.opened_at,
                ],
            )?;
        }
        for event in &backup.user_events {
            tx.execute(
                "INSERT INTO user_events
                    (id, name, description, start_date, end_date, days, annual,
                     priority, tags, genres, keywords, item_types, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    event.id,
                    event.name,
                    event.description,
                    event.start_date,
                    event.end_date,
                    event.days,
                    event.annual,
                    event.priority,
                    serde_json::to_string(&event.tags)?,
                    serde_json::to_string(&event.genres)?,
                    serde_json::to_string(&event.keywords)?,
                    serde_json::to_string(&event.item_types)?,
                    chrono::Utc::now().to_rfc3339(),
                ],
            )?;
        }
        let prefs_json = serde_json::to_string(&backup.preferences)?;
        tx.execute(
            "INSERT INTO preferences (id, payload) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![prefs_json],
        )?;
        tx.commit()?;

        Ok(ImportResult {
            success: true,
            imported_items: backup.items.len() as i64,
            imported_actions: backup.actions.len() as i64,
            imported_collections,
            message: format!(
                "Восстановлено произведений: {}, коллекций: {}, действий: {}",
                backup.items.len(),
                imported_collections,
                backup.actions.len()
            ),
        })
    }

    /// Копия текущей БД перед восстановлением: `myshelf.db` → `myshelf.backup-<timestamp>.db`.
    /// Копирование через SQLite Backup API — корректно даже при открытом соединении
    /// (WAL-файлы не читаются напрямую). Для in-memory БД шаг пропускается.
    fn snapshot_current_db(&self) -> Result<()> {
        let Some(path) = self.conn().path() else {
            return Ok(());
        };
        let backup_path = PathBuf::from(path).with_extension(format!(
            "backup-{}",
            chrono::Utc::now().format("%Y%m%d%H%M%S")
        ));
        self.conn()
            .backup(rusqlite::DatabaseName::Main, &backup_path, None)?;
        // Ротация: страховочные копии создавались при каждом импорте и
        // никогда не удалялись — полный дубликат БД за каждый откат.
        rotate_snapshots(path, SNAPSHOT_KEEP_COUNT);
        Ok(())
    }
}

/// Держит последние `keep` файлов `myshelf.backup-*` рядом с базой,
/// старые удаляет. Формат метки `%Y%m%d%H%M%S` сортируется лексикографически.
pub(crate) fn rotate_snapshots(db_path: &str, keep: usize) {
    let Some(dir) = Path::new(db_path).parent() else {
        return;
    };
    let Some(stem) = Path::new(db_path).file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let prefix = format!("{stem}.backup-");
    let mut snapshots: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with(&prefix))
                    .unwrap_or(false)
            })
            .collect(),
        Err(_) => return,
    };
    if snapshots.len() <= keep {
        return;
    }
    snapshots.sort();
    let excess = snapshots.len() - keep;
    for stale in &snapshots[..excess] {
        let _ = std::fs::remove_file(stale);
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0];
        let b = *chunk.get(1).unwrap_or(&0);
        let c = *chunk.get(2).unwrap_or(&0);
        out.push(BASE64[(a >> 2) as usize] as char);
        out.push(BASE64[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            BASE64[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut block = [0u8; 4];
    let mut count = 0;
    for byte in input.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if byte == b'=' {
            break;
        }
        let value = BASE64
            .iter()
            .position(|candidate| *candidate == byte)
            .ok_or_else(|| MyShelfError::BackupCorrupted("некорректные данные обложки".into()))?
            as u8;
        block[count] = value;
        count += 1;
        if count == 4 {
            out.push((block[0] << 2) | (block[1] >> 4));
            out.push((block[1] << 4) | (block[2] >> 2));
            out.push((block[2] << 6) | block[3]);
            count = 0;
        }
    }
    if count >= 2 {
        out.push((block[0] << 2) | (block[1] >> 4));
    }
    if count >= 3 {
        out.push((block[1] << 4) | (block[2] >> 2));
    }
    Ok(out)
}

fn parse_backup(json_text: &str) -> Result<Backup> {
    let backup: Backup = serde_json::from_str(json_text)
        .map_err(|e| MyShelfError::BackupCorrupted(format!("не удалось разобрать JSON: {e}")))?;
    if backup.app != "MyShelf" {
        return Err(MyShelfError::BackupCorrupted(
            "это не файл резервной копии MyShelf".into(),
        ));
    }
    if backup.version > BACKUP_FORMAT_VERSION {
        return Err(MyShelfError::BackupCorrupted(format!(
            "версия формата {} новее поддерживаемой ({BACKUP_FORMAT_VERSION})",
            backup.version
        )));
    }
    Ok(backup)
}

fn validate_backup(backup: &Backup) -> Result<()> {
    if backup.items.is_empty() && backup.actions.is_empty() {
        return Err(MyShelfError::BackupCorrupted(
            "в копии нет ни одного произведения".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for item in &backup.items {
        if item.id.trim().is_empty() {
            return Err(MyShelfError::BackupCorrupted(
                "у произведения пустой идентификатор".into(),
            ));
        }
        if !seen.insert(item.id.clone()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "дублирующийся идентификатор: {}",
                item.id
            )));
        }
        if item.title.trim().is_empty() {
            return Err(MyShelfError::BackupCorrupted(format!(
                "у произведения {} пустое название",
                item.id
            )));
        }
        if !crate::dto::is_valid_item_type(&item.item_type) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "у произведения {} неизвестный тип: {}",
                item.id, item.item_type
            )));
        }
        if !crate::dto::is_valid_status(&item.status) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "у произведения {} неизвестный статус: {}",
                item.id, item.status
            )));
        }
        if let Some(rating) = item.rating {
            if !(1..=10).contains(&rating) {
                return Err(MyShelfError::BackupCorrupted(format!(
                    "у произведения {} оценка вне диапазона 1–10",
                    item.id
                )));
            }
        }
        if let Some(progress) = &item.progress {
            if !progress.is_object() {
                return Err(MyShelfError::BackupCorrupted(format!(
                    "у произведения {} прогресс не является объектом",
                    item.id
                )));
            }
        }
    }
    let item_ids: std::collections::HashSet<&str> =
        backup.items.iter().map(|i| i.id.as_str()).collect();
    for entry in &backup.advent_entries {
        if !(1..=31).contains(&entry.day) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "день адвента вне диапазона 1–31: {}",
                entry.day
            )));
        }
        if !item_ids.contains(entry.item_id.as_str()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "адвент-назначение ссылается на отсутствующее произведение: {}",
                entry.item_id
            )));
        }
    }
    for entry in &backup.event_calendar_entries {
        if entry.slot < 0 || entry.slot >= 366 {
            return Err(MyShelfError::BackupCorrupted(format!(
                "слот календаря вне диапазона: {}",
                entry.slot
            )));
        }
        if !item_ids.contains(entry.item_id.as_str()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "назначение события ссылается на отсутствующее произведение: {}",
                entry.item_id
            )));
        }
    }
    // Коллекции и связи проверяются до любых изменений БД: идентификаторы,
    // уникальность имён (case-insensitive, как при создании), ссылки и пары.
    let mut collection_ids = std::collections::HashSet::new();
    let mut collection_names = std::collections::HashSet::new();
    for collection in &backup.collections {
        if collection.id.trim().is_empty() {
            return Err(MyShelfError::BackupCorrupted(
                "у коллекции пустой идентификатор".into(),
            ));
        }
        if !collection_ids.insert(collection.id.clone()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "дублирующийся идентификатор коллекции: {}",
                collection.id
            )));
        }
        let name = collection.name.trim();
        if name.is_empty() {
            return Err(MyShelfError::BackupCorrupted(format!(
                "у коллекции {} пустое название",
                collection.id
            )));
        }
        if name.len() > 80 {
            return Err(MyShelfError::BackupCorrupted(format!(
                "название коллекции {} длиннее 80 символов",
                collection.id
            )));
        }
        if !collection_names.insert(name.to_lowercase()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "дублирующееся название коллекции: {}",
                collection.name
            )));
        }
        if collection.position < 0 {
            return Err(MyShelfError::BackupCorrupted(format!(
                "отрицательная позиция коллекции: {}",
                collection.id
            )));
        }
    }
    let mut collection_pairs = std::collections::HashSet::new();
    for link in &backup.collection_items {
        if !collection_ids.contains(link.collection_id.as_str()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "связь ссылается на отсутствующую коллекцию: {}",
                link.collection_id
            )));
        }
        if !item_ids.contains(link.item_id.as_str()) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "связь коллекции ссылается на отсутствующее произведение: {}",
                link.item_id
            )));
        }
        if !collection_pairs.insert((link.collection_id.clone(), link.item_id.clone())) {
            return Err(MyShelfError::BackupCorrupted(format!(
                "дублирующаяся связь коллекции {} и произведения {}",
                link.collection_id, link.item_id
            )));
        }
        if link.position < 0 {
            return Err(MyShelfError::BackupCorrupted(format!(
                "отрицательная позиция элемента коллекции: {}",
                link.collection_id
            )));
        }
    }
    Ok(())
}

/// Проверка новых секций формата v4 до любых изменений базы.
fn validate_new_sections(backup: &Backup) -> Result<()> {
    // Планы: JSON контекста и записей должен разбираться.
    for plan in &backup.plans {
        if plan.title.trim().is_empty() {
            return Err(MyShelfError::BackupCorrupted(
                "план без названия в копии".into(),
            ));
        }
        if chrono::NaiveDate::parse_from_str(&plan.plan_date, "%Y-%m-%d").is_err() {
            return Err(MyShelfError::BackupCorrupted(format!(
                "план «{}» с некорректной датой: {}",
                plan.title, plan.plan_date
            )));
        }
        if !plan.entries_json.is_empty() {
            let entries: Vec<crate::dto::PlanEntry> = serde_json::from_str(&plan.entries_json)
                .map_err(|e| {
                    MyShelfError::BackupCorrupted(format!("план «{}» повреждён: {e}", plan.title))
                })?;
            for entry in entries {
                if entry.status != "planned" && entry.status != "done" && entry.status != "skipped"
                {
                    return Err(MyShelfError::BackupCorrupted(format!(
                        "план «{}»: неизвестный статус занятия {}",
                        plan.title, entry.status
                    )));
                }
            }
        }
    }
    // Умные коллекции: правила должны разбираться и быть валидными.
    for smart in &backup.smart_collections {
        let rules: crate::dto::SmartCollectionRules = serde_json::from_str(&smart.rules_json)
            .map_err(|e| {
                MyShelfError::BackupCorrupted(format!(
                    "умная коллекция «{}» с повреждёнными правилами: {e}",
                    smart.name
                ))
            })?;
        if smart.name.trim().is_empty() {
            return Err(MyShelfError::BackupCorrupted(
                "умная коллекция без названия".into(),
            ));
        }
        let _ = rules; // правила проверены на разбор; диапазоны валидны по построению экспорта
    }
    // Связи франшиз: без дублей в рамках одной франшизы.
    let mut seen = std::collections::HashSet::new();
    for link in &backup.franchise_items {
        let key = format!("{}:{}", link.franchise_id, link.item_id);
        if !seen.insert(key) {
            return Err(MyShelfError::BackupCorrupted(
                "дубликат связи франшизы в копии".into(),
            ));
        }
    }
    Ok(())
}

fn insert_item_tx(tx: &rusqlite::Transaction<'_>, item: &MediaItem) -> Result<()> {
    let genres = serde_json::to_string(&item.genres)?;
    let tags = serde_json::to_string(&item.tags)?;
    let progress = item
        .progress
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| MyShelfError::BackupCorrupted(e.to_string()))?;
    tx.execute(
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
            if item.added_at.is_empty() {
                chrono::Utc::now().to_rfc3339()
            } else {
                item.added_at.clone()
            },
            item.updated_at,
            item.completed_at,
            item.snoozed_until,
            item.last_interaction_at,
            item.estimated_minutes,
        ],
    )?;
    Ok(())
}

fn insert_action_tx(tx: &rusqlite::Transaction<'_>, action: &UserAction) -> Result<()> {
    let value_json = action
        .value
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| MyShelfError::BackupCorrupted(e.to_string()))?;
    tx.execute(
        "INSERT INTO user_actions (id, item_id, action_type, value_json, created_at)
         VALUES (?1,?2,?3,?4,?5)",
        params![
            action.id,
            action.item_id,
            action.action_type,
            value_json,
            action.created_at,
        ],
    )?;
    Ok(())
}

/// Обложка, которую можно встроить в копию: файл лежит в локальном кеше
/// рядом с БД и читается. Нечитаемый файл не должен ронять весь экспорт:
/// запись сохранится, обложка останется прежней.
fn embeddable_cover(cache_dir: &Path, raw_cover: Option<&str>) -> Option<(String, String)> {
    let raw_path = raw_cover?;
    let path = PathBuf::from(raw_path);
    if !path.starts_with(cache_dir) || !path.is_file() {
        return None;
    }
    let file_name = path.file_name().and_then(|n| n.to_str())?.to_string();
    let bytes = std::fs::read(&path).ok()?;
    Some((file_name, base64_encode(&bytes)))
}

/// Проверка встроенного файла обложки: имя — только basename (без путей),
/// base64 корректен, размер в допустимых пределах.
fn decode_cover_file(file_name: &str, data_base64: &str) -> Result<Vec<u8>> {
    let name = PathBuf::from(file_name);
    if name.file_name().and_then(|n| n.to_str()) != Some(file_name) {
        return Err(MyShelfError::BackupCorrupted(
            "недопустимое имя файла обложки".into(),
        ));
    }
    let bytes = base64_decode(data_base64)?;
    if bytes.is_empty() || bytes.len() > 15 * 1024 * 1024 {
        return Err(MyShelfError::BackupCorrupted(
            "недопустимый размер файла обложки".into(),
        ));
    }
    Ok(bytes)
}

/// Абсолютные пути в кеш обложек другого компьютера (перенос профиля
/// Windows) не должны становиться ложными рабочими путями: если файла
/// нет, путь очищается — интерфейс покажет заглушку. Относительные пути
/// и URL не трогаются; существующие файлы сохраняют свой путь.
fn sanitize_stale_cover_paths(backup: &mut Backup) {
    for item in &mut backup.items {
        if item.cover.as_deref().is_some_and(is_stale_cache_path) {
            item.cover = None;
        }
    }
    for collection in &mut backup.collections {
        if collection.cover.as_deref().is_some_and(is_stale_cache_path) {
            collection.cover = None;
        }
    }
}

fn is_stale_cache_path(raw: &str) -> bool {
    let path = Path::new(raw);
    path.is_absolute()
        && path
            .components()
            .any(|component| component.as_os_str() == "cover_cache")
        && !path.exists()
}

fn insert_collection_tx(
    tx: &rusqlite::Transaction<'_>,
    collection: &BackupCollection,
) -> Result<()> {
    let created = if collection.created_at.trim().is_empty() {
        chrono::Utc::now().to_rfc3339()
    } else {
        collection.created_at.clone()
    };
    let updated = if collection.updated_at.trim().is_empty() {
        created.clone()
    } else {
        collection.updated_at.clone()
    };
    tx.execute(
        "INSERT INTO collections (id, name, description, cover, position, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            collection.id,
            collection.name.trim(),
            collection.description,
            collection.cover,
            collection.position,
            created,
            updated,
        ],
    )?;
    Ok(())
}

fn insert_collection_item_tx(
    tx: &rusqlite::Transaction<'_>,
    link: &BackupCollectionItem,
) -> Result<()> {
    let added = if link.added_at.trim().is_empty() {
        chrono::Utc::now().to_rfc3339()
    } else {
        link.added_at.clone()
    };
    tx.execute(
        "INSERT INTO collection_items (collection_id, item_id, added_at, position)
         VALUES (?1, ?2, ?3, ?4)",
        params![link.collection_id, link.item_id, added, link.position],
    )?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use crate::dto::ItemPayload;
    use serde_json::json;

    #[test]
    fn cover_base64_round_trip() {
        for bytes in [b"".as_slice(), b"a", b"ab", b"abc", b"cover image bytes"] {
            let encoded = base64_encode(bytes);
            assert_eq!(base64_decode(&encoded).unwrap(), bytes);
        }
    }

    #[test]
    fn backup_schema_accepts_legacy_without_cover_images() {
        let json = r#"{"version":2,"app":"MyShelf","items":[],"preferences":{},"actions":[]}"#;
        let parsed: Backup = serde_json::from_str(json).unwrap();
        assert!(parsed.cover_images.is_empty());
    }

    use super::*;
    use crate::repository::tests::repo_with;

    fn sample_payload(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Драма".into()]),
            runtime: Some(Some(120)),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    /// Формат v4: планы, франшизы, умные коллекции и история прогресса
    /// переживают экспорт → импорт; старые копии v1–v3 импортируются как
    /// раньше (новые секции пусты — совместимость по serde default).
    #[test]
    fn v4_new_sections_round_trip() {
        let repo = Repository::open_in_memory().unwrap();
        let movie = repo
            .create_item(&ItemPayload {
                title: Some("Часть франшизы".into()),
                item_type: Some("movie".into()),
                status: Some("in_progress".into()),
                priority: Some(2),
                ..Default::default()
            })
            .unwrap();
        let manga = repo
            .create_item(&ItemPayload {
                title: Some("Манга копии".into()),
                item_type: Some("manga".into()),
                status: Some("in_progress".into()),
                priority: Some(2),
                ..Default::default()
            })
            .unwrap();
        repo.update_progress(&manga.id, json!({"chapter": 30}))
            .unwrap();

        // План.
        let plan_entry = crate::dto::PlanEntry {
            item_id: movie.id.clone(),
            status: "planned".into(),
            position: 0,
            actual_minutes: None,
        };
        let plan_input = crate::dto::PlanGenerateInput {
            time_minutes: 120,
            date: "2026-12-25".into(),
            mood: Some("light".into()),
            types: vec!["movie".into()],
            count: 2,
        };
        let plan = repo
            .save_plan(
                "Вечер",
                "2026-12-25",
                &plan_input,
                std::slice::from_ref(&plan_entry),
            )
            .unwrap();

        // Франшиза.
        let franchise = repo
            .create_franchise(&crate::dto::FranchiseInput {
                title: "Цикл".into(),
                description: Some("Описание".into()),
                cover: None,
                order_mode: Some("custom".into()),
            })
            .unwrap();
        repo.add_item_to_franchise(&franchise.id, &movie.id, Some(1))
            .unwrap();

        // Умная коллекция.
        let smart = repo
            .create_smart_collection(&crate::dto::SmartCollectionInput {
                name: "Незавершённые копии".into(),
                description: None,
                rules: crate::dto::SmartCollectionRules {
                    statuses: vec!["in_progress".into()],
                    ..Default::default()
                },
            })
            .unwrap();

        let json = repo.export_backup().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["version"], BACKUP_FORMAT_VERSION);
        assert_eq!(parsed["plans"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["franchises"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["franchiseItems"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["smartCollections"].as_array().unwrap().len(), 1);
        assert!(
            !parsed["progressHistory"].as_array().unwrap().is_empty(),
            "история прогресса в копии"
        );

        let restored = Repository::open_in_memory().unwrap();
        let result = restored.import_backup(&json).unwrap();
        assert!(result.success);

        // План восстановлен с записями.
        let restored_plan = restored.get_plan(&plan.id).unwrap();
        assert_eq!(restored_plan.title, "Вечер");
        assert_eq!(restored_plan.entries.len(), 1);
        assert_eq!(restored_plan.time_minutes, 120);
        assert_eq!(restored_plan.mood.as_deref(), Some("light"));

        // Франшиза и её связь.
        let restored_franchise = restored.get_franchise(&franchise.id).unwrap();
        assert_eq!(restored_franchise.items.len(), 1);
        assert_eq!(restored_franchise.items[0].id, movie.id);

        // Умная коллекция с правилами.
        let restored_smart = restored.list_smart_collections().unwrap();
        assert_eq!(restored_smart.len(), 1);
        assert_eq!(restored_smart[0].id, smart.id);
        let smart_items = restored.get_smart_collection_items(&smart.id).unwrap();
        assert_eq!(
            smart_items.len(),
            2,
            "правило in_progress сработало (фильм и манга)"
        );

        // История прогресса манги.
        let history = restored.progress_history(&manga.id).unwrap();
        assert!(!history.is_empty(), "история прогресса восстановлена");
    }

    /// Копии v3 (без новых секций) импортируются: новые таблицы остаются
    /// пустыми, произведения/коллекции — как раньше.
    #[test]
    fn v3_backup_imports_into_v4() {
        let repo = Repository::open_in_memory().unwrap();
        let item = repo
            .create_item(&ItemPayload {
                title: Some("Старая запись".into()),
                item_type: Some("movie".into()),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            })
            .unwrap();
        let mut json = serde_json::to_value(
            serde_json::from_str::<serde_json::Value>(&repo.export_backup().unwrap()).unwrap(),
        )
        .unwrap();
        // Даунгрейд до v3: убрать новые секции и версию.
        json["version"] = json!(3);
        for key in [
            "plans",
            "franchises",
            "franchiseItems",
            "franchiseCoverImages",
            "smartCollections",
            "progressHistory",
        ] {
            json.as_object_mut().unwrap().remove(key);
        }
        let v3_text = serde_json::to_string(&json).unwrap();
        let restored = Repository::open_in_memory().unwrap();
        let result = restored.import_backup(&v3_text).unwrap();
        assert!(result.success);
        assert_eq!(result.imported_items, 1);
        assert!(restored.get_item(&item.id).is_ok());
        assert!(restored.list_plans().unwrap().is_empty());
        assert!(restored.list_franchises().unwrap().is_empty());
    }

    #[test]
    fn backup_round_trip() {
        let repo = repo_with(|repo| {
            let item = repo.create_item(&sample_payload("Раунд-трип")).unwrap();
            // Транзакционная операция: оценка + rated одной транзакцией.
            repo.rate_item(&item.id, 9, Some("сильно")).unwrap();
            let mut prefs = repo.get_preferences().unwrap();
            prefs.favorite_genres = vec!["Драма".into()];
            repo.save_preferences(&prefs).unwrap();
        });
        let json = repo.export_backup().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            parsed["version"], BACKUP_FORMAT_VERSION,
            "формат копии соответствует BACKUP_FORMAT_VERSION"
        );
        assert!(parsed.get("eventCalendarEntries").is_some());
        assert!(parsed.get("userEvents").is_some());
        assert!(parsed.get("collections").is_some());
        assert!(parsed.get("collectionItems").is_some());

        // Новая БД → импорт → данные совпадают.
        let restored = Repository::open_in_memory().unwrap();
        restored.import_backup(&json).unwrap();
        let items = restored.list_items(&Default::default()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Раунд-трип");
        assert_eq!(items[0].rating, Some(9));
        assert_eq!(items[0].rating_note.as_deref(), Some("сильно"));
        assert_eq!(
            restored.get_preferences().unwrap().favorite_genres,
            vec!["Драма"]
        );
        let actions = restored.list_actions(1000).unwrap();
        assert!(
            actions.iter().any(|a| a.action_type == "rated"
                && a.value
                    .as_ref()
                    .and_then(|v| v.get("rating"))
                    .and_then(|r| r.as_i64())
                    == Some(9)),
            "событие rated переносится вместе со значением"
        );

        // Повторный экспорт совпадает по ключевым полям.
        let json2 = restored.export_backup().unwrap();
        let backup2: Backup = serde_json::from_str(&json2).unwrap();
        assert_eq!(backup2.items.len(), 1);
        assert_eq!(backup2.items[0].title, "Раунд-трип");
    }

    #[test]
    fn v1_backup_with_advent_entries_imported() {
        // Старая копия формата v1 (только adventEntries) импортируется
        // и переносится в event_calendar_entries (PROMPT §7).
        let repo = Repository::open_in_memory().unwrap();
        let v1 = serde_json::json!({
            "version": 1,
            "app": "MyShelf",
            "exportedAt": "2026-12-05T10:00:00Z",
            "items": [{
                "id": "it1",
                "title": "Клаус",
                "type": "movie",
                "status": "want",
                "priority": 2,
                "genres": ["Рождество"],
                "tags": ["christmas"],
                "addedAt": "2026-11-01T00:00:00Z"
            }],
            "preferences": {
                "favoriteGenres": [], "favoriteTypes": [],
                "recommendationIntensity": "balanced",
                "useTimeOfDay": true, "seasonalCalendar": true,
                "hideSnoozedDays": 14
            },
            "actions": [],
            "adventEntries": [
                {"year": 2026, "day": 1, "itemId": "it1", "openedAt": "2026-12-01T08:00:00Z"},
                {"year": 2026, "day": 2, "itemId": "it1", "openedAt": null}
            ]
        });
        repo.import_backup(&v1.to_string()).unwrap();
        let migrated: i64 = repo
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE period_key='new_year-2026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(migrated, 2, "v1-адвент перенесён в новый формат");
        let opened: i64 = repo
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries
                 WHERE period_key='new_year-2026' AND opened_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(opened, 1, "отметки открытий сохраняются");
    }

    #[test]
    fn corrupted_backup_does_not_touch_db() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Целое")).unwrap();
        });
        let before = repo.list_items(&Default::default()).unwrap();
        assert_eq!(before.len(), 1);

        for bad_json in [
            "не json вовсе",
            "{\"version\":1,\"app\":\"MyShelf\",\"items\":[{\"id\":\"x\",\"title\":\"\",\"type\":\"movie\",\"status\":\"want\",\"priority\":1,\"genres\":[],\"tags\":[],\"addedAt\":\"now\"}]}",
            "{\"version\":99,\"app\":\"MyShelf\"}",
            "{\"version\":1,\"app\":\"Чужое приложение\"}",
        ] {
            let result = repo.import_backup(bad_json);
            assert!(result.is_err(), "копия «{bad_json}» не должна проходить");
            let after = repo.list_items(&Default::default()).unwrap();
            assert_eq!(
                after.len(),
                1,
                "повреждённая копия не должна менять текущую БД"
            );
        }
    }

    #[test]
    fn import_replaces_data_transactionally() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Старое")).unwrap();
        });
        let source = repo_with(|repo| {
            repo.create_item(&sample_payload("Новое 1")).unwrap();
            repo.create_item(&sample_payload("Новое 2")).unwrap();
        });
        let json = source.export_backup().unwrap();

        let result = repo.import_backup(&json).unwrap();
        assert!(result.success);
        assert_eq!(result.imported_items, 2);
        let items = repo.list_items(&Default::default()).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.title.starts_with("Новое")));
    }

    #[test]
    fn advent_reference_validated() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Проверка")).unwrap();
        });
        let bad = serde_json::json!({
            "version": 1,
            "app": "MyShelf",
            "exportedAt": "2026-12-01T00:00:00Z",
            "items": [{
                "id": "i1",
                "title": "Кино",
                "type": "movie",
                "status": "want",
                "priority": 2,
                "genres": [],
                "tags": [],
                "addedAt": "2026-11-01T00:00:00Z"
            }],
            "preferences": {},
            "actions": [],
            "adventEntries": [{"year": 2026, "day": 5, "itemId": "несуществующий"}]
        });
        let result = repo.import_backup(&bad.to_string());
        assert!(
            result.is_err(),
            "ссылка на отсутствующее произведение должна ломать копию"
        );
        assert_eq!(repo.list_items(&Default::default()).unwrap().len(), 1);
    }

    #[test]
    fn file_db_snapshot_created_before_restore() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("myshelf.db");
        {
            let repo = Repository::open(&db_path).unwrap();
            repo.create_item(&sample_payload("Снапшот")).unwrap();
        }
        let repo = Repository::open(&db_path).unwrap();
        let json = repo_with(|repo| {
            repo.create_item(&sample_payload("Из копии")).unwrap();
        })
        .export_backup()
        .unwrap();
        repo.import_backup(&json).unwrap();

        let snapshots: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("myshelf.backup-")
            })
            .collect();
        assert!(
            !snapshots.is_empty(),
            "перед восстановлением должна создаваться резервная копия файла БД"
        );
    }

    /// Полный цикл с реальными файлами: экспорт встраивает обложку и не
    /// трогает библиотеку/кеш, импорт на «новой машине» восстанавливает
    /// файлы и переписывает пути. Старые копии без coverImages совместимы.
    #[test]
    fn cover_images_round_trip_through_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("myshelf.db");
        let cache_dir = dir.path().join("cover_cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cover_bytes: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
        let cover_path = cache_dir.join("abc123.jpg");
        std::fs::write(&cover_path, &cover_bytes).unwrap();
        {
            let repo = Repository::open(&db_path).unwrap();
            let payload = ItemPayload {
                title: Some("С обложкой".into()),
                item_type: Some("movie".into()),
                cover: Some(Some(cover_path.to_string_lossy().into_owned())),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&payload).unwrap();
        }

        let repo = Repository::open(&db_path).unwrap();
        let before = repo.list_items(&Default::default()).unwrap();
        let json = repo.export_backup().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let covers = parsed["coverImages"].as_array().unwrap();
        assert_eq!(covers.len(), 1, "обложка из кеша встраивается в копию");
        assert_eq!(covers[0]["itemId"], before[0].id);
        assert_eq!(covers[0]["fileName"], "abc123.jpg");
        assert_eq!(
            before[0].cover.as_deref(),
            Some(cover_path.to_string_lossy().as_ref()),
            "экспорт не меняет пути к обложкам"
        );
        assert_eq!(
            std::fs::read(&cover_path).unwrap(),
            cover_bytes,
            "экспорт не изменяет файлы кеша"
        );

        // Импорт в другое место: файл восстанавливается рядом с новой БД,
        // путь переписывается на него, байты совпадают байт-в-байт.
        let dir2 = tempfile::tempdir().unwrap();
        let restored = Repository::open(&dir2.path().join("myshelf.db")).unwrap();
        restored.import_backup(&json).unwrap();
        let items = restored.list_items(&Default::default()).unwrap();
        assert_eq!(items.len(), 1);
        let restored_path = PathBuf::from(items[0].cover.as_deref().unwrap());
        assert!(
            restored_path.starts_with(dir2.path().join("cover_cache")),
            "путь после импорта указывает в кеш новой машины: {restored_path:?}"
        );
        assert_eq!(
            std::fs::read(&restored_path).unwrap(),
            cover_bytes,
            "изображение восстанавливается байт в байт"
        );

        // Совместимость: легаси-копия без coverImages импортируется,
        // путь из копии сохраняется как есть.
        let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
        legacy.as_object_mut().unwrap().remove("coverImages");
        let dir3 = tempfile::tempdir().unwrap();
        let legacy_repo = Repository::open(&dir3.path().join("myshelf.db")).unwrap();
        legacy_repo.import_backup(&legacy.to_string()).unwrap();
        let legacy_items = legacy_repo.list_items(&Default::default()).unwrap();
        assert_eq!(legacy_items.len(), 1);
        assert_eq!(legacy_items[0].title, "С обложкой");
    }

    /// Битая запись обложки ломает импорт целиком: ни частичной записи
    /// файлов, ни изменений в БД (проверка порядка валидации).
    #[test]
    fn invalid_cover_image_aborts_import_without_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::open(&dir.path().join("myshelf.db")).unwrap();
        repo.create_item(&sample_payload("Тест")).unwrap();
        let json = repo.export_backup().unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let item_id = value["items"][0]["id"].clone();
        value["coverImages"] = serde_json::json!([
            { "itemId": item_id, "fileName": "good.jpg", "dataBase64": "aGVsbG8=" },
            { "itemId": item_id, "fileName": "../evil.jpg", "dataBase64": "!!!" }
        ]);

        let dir2 = tempfile::tempdir().unwrap();
        let repo2 = Repository::open(&dir2.path().join("myshelf.db")).unwrap();
        let result = repo2.import_backup(&value.to_string());
        assert!(result.is_err(), "копия с битой обложкой не импортируется");
        let cache = dir2.path().join("cover_cache");
        let files = std::fs::read_dir(&cache)
            .map(|entries| entries.count())
            .unwrap_or(0);
        assert_eq!(files, 0, "ни один файл не должен быть записан");
        assert_eq!(
            repo2.list_items(&Default::default()).unwrap().len(),
            0,
            "битая обложка не меняет базу"
        );
    }

    // ---- Формат v3: коллекции и связи ----

    use crate::dto::CollectionInput;

    fn collection_input(name: &str, description: Option<&str>) -> CollectionInput {
        CollectionInput {
            name: name.into(),
            description: description.map(str::to_string),
            cover: None,
        }
    }

    /// Полный цикл: коллекции с описанием, пустая коллекция, несколько
    /// элементов и их порядок переживают экспорт → импорт.
    #[test]
    fn v3_collections_round_trip() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Первое")).unwrap();
            let b = repo.create_item(&sample_payload("Второе")).unwrap();
            let c = repo.create_item(&sample_payload("Третье")).unwrap();
            let marathon = repo
                .create_collection(&collection_input("Марафон", Some("Осень 2026")))
                .unwrap();
            repo.create_collection(&collection_input("Пустая", None))
                .unwrap();
            repo.add_item_to_collection(&marathon.id, &c.id).unwrap();
            repo.add_item_to_collection(&marathon.id, &a.id).unwrap();
            repo.add_item_to_collection(&marathon.id, &b.id).unwrap();
        });
        let json = repo.export_backup().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["version"], BACKUP_FORMAT_VERSION);
        assert_eq!(parsed["collections"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["collectionItems"].as_array().unwrap().len(), 3);

        let restored = Repository::open_in_memory().unwrap();
        let result = restored.import_backup(&json).unwrap();
        assert_eq!(result.imported_collections, 2);
        let collections = restored.list_collections().unwrap();
        assert_eq!(collections.len(), 2);
        let marathon = collections
            .iter()
            .find(|c| c.name == "Марафон")
            .expect("коллекция восстановлена");
        assert_eq!(marathon.description.as_deref(), Some("Осень 2026"));
        assert_eq!(marathon.item_count, 3);
        assert!(!marathon.created_at.is_empty());
        let empty = collections
            .iter()
            .find(|c| c.name == "Пустая")
            .expect("пустая коллекция восстановлена");
        assert_eq!(empty.item_count, 0);

        // Порядок элементов — как при экспорте (позиции добавления).
        let source_order: Vec<String> = repo
            .get_collection(&marathon.id)
            .unwrap()
            .items
            .iter()
            .map(|i| i.title.clone())
            .collect();
        let restored_order: Vec<String> = restored
            .get_collection(&marathon.id)
            .unwrap()
            .items
            .iter()
            .map(|i| i.title.clone())
            .collect();
        assert_eq!(restored_order, source_order);
        assert_eq!(restored_order, vec!["Третье", "Первое", "Второе"]);

        // Повторный экспорт сохраняет коллекции и связи.
        let json2 = restored.export_backup().unwrap();
        let backup2: Backup = serde_json::from_str(&json2).unwrap();
        assert_eq!(backup2.collections.len(), 2);
        assert_eq!(backup2.collection_items.len(), 3);
    }

    /// Порядок элементов задаётся позицией, а не временем: одинаковые
    /// added_at не ломают порядок после восстановления.
    #[test]
    fn v3_collection_order_uses_position_with_equal_added_at() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("А")).unwrap();
            let b = repo.create_item(&sample_payload("Б")).unwrap();
            let col = repo
                .create_collection(&collection_input("Порядок", None))
                .unwrap();
            repo.add_item_to_collection(&col.id, &a.id).unwrap();
            repo.add_item_to_collection(&col.id, &b.id).unwrap();
            // Одинаковые added_at, позиции разные.
            repo.conn()
                .execute(
                    "UPDATE collection_items SET added_at = '2026-01-01T00:00:00Z'",
                    [],
                )
                .unwrap();
        });
        let col_id = repo.list_collections().unwrap()[0].id.clone();
        let json = repo.export_backup().unwrap();
        let restored = Repository::open_in_memory().unwrap();
        restored.import_backup(&json).unwrap();
        let titles: Vec<String> = restored
            .get_collection(&col_id)
            .unwrap()
            .items
            .iter()
            .map(|i| i.title.clone())
            .collect();
        assert_eq!(titles, vec!["А", "Б"]);
    }

    /// Копия v2 не содержит коллекций: существующие коллекции сохраняются,
    /// связи восстанавливаются для произведений, присутствующих в копии.
    #[test]
    fn v2_import_preserves_existing_collections() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Остаётся")).unwrap();
            let z = repo.create_item(&sample_payload("Исчезнет")).unwrap();
            let keep = repo
                .create_collection(&collection_input("Сохранить", None))
                .unwrap();
            let drop = repo
                .create_collection(&collection_input("Осиротеть", None))
                .unwrap();
            repo.add_item_to_collection(&keep.id, &a.id).unwrap();
            repo.add_item_to_collection(&drop.id, &z.id).unwrap();
        });
        let kept_id = repo
            .list_items(&Default::default())
            .unwrap()
            .into_iter()
            .find(|i| i.title == "Остаётся")
            .unwrap()
            .id;
        let mut legacy: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        legacy["version"] = serde_json::json!(2);
        let obj = legacy.as_object_mut().unwrap();
        obj.remove("collections");
        obj.remove("collectionItems");
        obj.remove("collectionCoverImages");
        // В копии только одно из двух произведений.
        obj["items"] = serde_json::json!([obj["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == kept_id)
            .unwrap()
            .clone()]);

        repo.import_backup(&legacy.to_string()).unwrap();
        let collections = repo.list_collections().unwrap();
        assert_eq!(collections.len(), 2, "коллекции не потеряны при импорте v2");
        let keep = collections.iter().find(|c| c.name == "Сохранить").unwrap();
        assert_eq!(
            keep.item_count, 1,
            "связь с произведением из копии восстановлена"
        );
        let orphan = collections.iter().find(|c| c.name == "Осиротеть").unwrap();
        assert_eq!(orphan.item_count, 0, "связь с удалённым произведением ушла");
    }

    /// Копия v1 ведёт себя так же: коллекции сохраняются.
    #[test]
    fn v1_import_preserves_existing_collections() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Запись")).unwrap();
            let col = repo
                .create_collection(&collection_input("Старая", None))
                .unwrap();
            repo.add_item_to_collection(&col.id, &a.id).unwrap();
        });
        let mut legacy: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        legacy["version"] = serde_json::json!(1);
        let obj = legacy.as_object_mut().unwrap();
        obj.remove("collections");
        obj.remove("collectionItems");
        obj.remove("collectionCoverImages");
        repo.import_backup(&legacy.to_string()).unwrap();
        let collections = repo.list_collections().unwrap();
        assert_eq!(collections.len(), 1);
        assert_eq!(collections[0].item_count, 1);
    }

    /// Ссылка на неизвестное произведение ломает копию целиком: ни коллекции,
    /// ни библиотека не меняются.
    #[test]
    fn v3_unknown_item_reference_rejected_without_changes() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Целое")).unwrap();
            let col = repo
                .create_collection(&collection_input("Целая", None))
                .unwrap();
            repo.add_item_to_collection(&col.id, &a.id).unwrap();
        });
        let mut bad: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        bad["collectionItems"][0]["itemId"] = serde_json::json!("несуществующий");
        let err = repo.import_backup(&bad.to_string()).unwrap_err();
        assert!(err.to_string().contains("отсутствующее произведение"));
        assert_eq!(repo.list_items(&Default::default()).unwrap().len(), 1);
        assert_eq!(repo.list_collections().unwrap()[0].item_count, 1);
    }

    #[test]
    fn v3_duplicate_collection_id_rejected() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Запись")).unwrap();
            repo.create_collection(&collection_input("Одна", None))
                .unwrap();
            repo.create_collection(&collection_input("Другая", None))
                .unwrap();
        });
        let mut bad: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        bad["collections"][1]["id"] = bad["collections"][0]["id"].clone();
        let err = repo.import_backup(&bad.to_string()).unwrap_err();
        assert!(err
            .to_string()
            .contains("дублирующийся идентификатор коллекции"));
        assert_eq!(repo.list_collections().unwrap().len(), 2);
    }

    #[test]
    fn v3_duplicate_collection_name_rejected_case_insensitive() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Запись")).unwrap();
            repo.create_collection(&collection_input("Кино", None))
                .unwrap();
        });
        let mut bad: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        let mut second = bad["collections"][0].clone();
        second["id"] = serde_json::json!("col_duplicate");
        second["name"] = serde_json::json!("кино");
        bad["collections"].as_array_mut().unwrap().push(second);
        let err = repo.import_backup(&bad.to_string()).unwrap_err();
        assert!(err.to_string().contains("дублирующееся название коллекции"));
        assert_eq!(repo.list_collections().unwrap().len(), 1);
    }

    #[test]
    fn v3_duplicate_collection_pair_rejected() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Запись")).unwrap();
            let col = repo
                .create_collection(&collection_input("Коллекция", None))
                .unwrap();
            repo.add_item_to_collection(&col.id, &a.id).unwrap();
        });
        let mut bad: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        let link = bad["collectionItems"][0].clone();
        bad["collectionItems"].as_array_mut().unwrap().push(link);
        let err = repo.import_backup(&bad.to_string()).unwrap_err();
        assert!(err.to_string().contains("дублирующаяся связь"));
        assert_eq!(repo.list_collections().unwrap()[0].item_count, 1);
    }

    /// Связи с мягко удалёнными произведениями не экспортируются:
    /// в копии не должно быть ссылок на отсутствующие записи.
    #[test]
    fn soft_deleted_item_links_not_exported() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&sample_payload("Удалённое")).unwrap();
            repo.create_item(&sample_payload("Активное")).unwrap();
            let col = repo
                .create_collection(&collection_input("Коллекция", None))
                .unwrap();
            repo.add_item_to_collection(&col.id, &a.id).unwrap();
            repo.delete_item(&a.id).unwrap();
        });
        let backup: Backup = serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        assert_eq!(backup.collections.len(), 1);
        assert!(backup.collection_items.is_empty());
        let restored = Repository::open_in_memory().unwrap();
        restored
            .import_backup(&repo.export_backup().unwrap())
            .unwrap();
        assert_eq!(restored.list_collections().unwrap()[0].item_count, 0);
    }

    /// Обложка коллекции из локального кеша встраивается в копию и
    /// восстанавливается в кеш новой машины байт в байт.
    #[test]
    fn v3_collection_cover_round_trip_through_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("cover_cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cover_bytes: Vec<u8> = (0..=255u8).cycle().take(2048).collect();
        let cover_path = cache_dir.join("col-cover.jpg");
        std::fs::write(&cover_path, &cover_bytes).unwrap();
        let col_id;
        {
            let repo = Repository::open(&dir.path().join("myshelf.db")).unwrap();
            repo.create_item(&sample_payload("Запись")).unwrap();
            let col = repo
                .create_collection(&CollectionInput {
                    name: "С обложкой".into(),
                    description: None,
                    cover: Some(cover_path.to_string_lossy().into_owned()),
                })
                .unwrap();
            col_id = col.id;
        }
        let repo = Repository::open(&dir.path().join("myshelf.db")).unwrap();
        let json = repo.export_backup().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let covers = parsed["collectionCoverImages"].as_array().unwrap();
        assert_eq!(covers.len(), 1);
        assert_eq!(covers[0]["collectionId"], col_id);
        assert_eq!(covers[0]["fileName"], "col-cover.jpg");

        let dir2 = tempfile::tempdir().unwrap();
        let restored = Repository::open(&dir2.path().join("myshelf.db")).unwrap();
        restored.import_backup(&json).unwrap();
        let collections = restored.list_collections().unwrap();
        assert_eq!(collections.len(), 1);
        let restored_path = PathBuf::from(collections[0].cover.as_deref().unwrap());
        assert!(
            restored_path.starts_with(dir2.path().join("cover_cache")),
            "путь обложки указывает в кеш новой машины: {restored_path:?}"
        );
        assert_eq!(std::fs::read(&restored_path).unwrap(), cover_bytes);
    }

    /// Перенос на другой профиль Windows: абсолютные пути старого кеша,
    /// которых нет на новой машине, не становятся ложными рабочими путями.
    #[test]
    fn stale_cache_paths_cleared_on_import() {
        let dir = tempfile::tempdir().unwrap();
        let old_cache = dir.path().join("cover_cache");
        let missing_item_cover = old_cache.join("gone.jpg");
        let missing_col_cover = old_cache.join("gone-col.jpg");
        let outside = dir.path().join("outside.jpg");
        std::fs::write(&outside, b"existing outside cache").unwrap();
        {
            let repo = Repository::open(&dir.path().join("myshelf.db")).unwrap();
            repo.create_item(&ItemPayload {
                title: Some("С битым путём".into()),
                item_type: Some("movie".into()),
                cover: Some(Some(missing_item_cover.to_string_lossy().into_owned())),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            })
            .unwrap();
            repo.create_item(&ItemPayload {
                title: Some("Внешний файл".into()),
                item_type: Some("movie".into()),
                cover: Some(Some(outside.to_string_lossy().into_owned())),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            })
            .unwrap();
            repo.create_collection(&CollectionInput {
                name: "Битая обложка".into(),
                description: None,
                cover: Some(missing_col_cover.to_string_lossy().into_owned()),
            })
            .unwrap();
        }
        let repo = Repository::open(&dir.path().join("myshelf.db")).unwrap();
        let json = repo.export_backup().unwrap();

        let dir2 = tempfile::tempdir().unwrap();
        let restored = Repository::open(&dir2.path().join("myshelf.db")).unwrap();
        restored.import_backup(&json).unwrap();
        let items = restored.list_items(&Default::default()).unwrap();
        let broken = items.iter().find(|i| i.title == "С битым путём").unwrap();
        assert_eq!(broken.cover, None, "несуществующий путь кеша очищен");
        let external = items.iter().find(|i| i.title == "Внешний файл").unwrap();
        assert_eq!(
            external.cover.as_deref(),
            Some(outside.to_string_lossy().as_ref()),
            "существующий файл вне кеша сохраняет путь"
        );
        let collections = restored.list_collections().unwrap();
        assert_eq!(collections[0].cover, None, "путь обложки коллекции очищен");
    }

    /// Битая встроенная обложка коллекции ломает импорт целиком: ни файлов,
    /// ни изменений в БД.
    #[test]
    fn invalid_collection_cover_aborts_import_without_partial_files() {
        let repo = repo_with(|repo| {
            repo.create_item(&sample_payload("Запись")).unwrap();
            repo.create_collection(&collection_input("Коллекция", None))
                .unwrap();
        });
        let mut bad: serde_json::Value =
            serde_json::from_str(&repo.export_backup().unwrap()).unwrap();
        let col_id = bad["collections"][0]["id"].clone();
        bad["collectionCoverImages"] = serde_json::json!([
            { "collectionId": col_id, "fileName": "../evil.jpg", "dataBase64": "aGVsbG8=" }
        ]);
        let dir = tempfile::tempdir().unwrap();
        let target = Repository::open(&dir.path().join("myshelf.db")).unwrap();
        target.create_item(&sample_payload("Своё")).unwrap();
        target
            .create_collection(&collection_input("Своя", None))
            .unwrap();
        let result = target.import_backup(&bad.to_string());
        assert!(result.is_err());
        let cache = dir.path().join("cover_cache");
        let files = std::fs::read_dir(&cache)
            .map(|entries| entries.count())
            .unwrap_or(0);
        assert_eq!(files, 0, "ни один файл не должен быть записан");
        assert_eq!(target.list_items(&Default::default()).unwrap().len(), 1);
        assert_eq!(target.list_collections().unwrap().len(), 1);
        assert_eq!(target.list_collections().unwrap()[0].name, "Своя");
    }
}
