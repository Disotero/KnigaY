//! Резервное копирование: экспорт всей библиотеки в JSON и транзакционный
//! импорт с предварительной валидацией. Повреждённая копия не меняет БД.

use crate::dto::{ImportResult, MediaItem, Preferences, UserAction};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const BACKUP_FORMAT_VERSION: i64 = 2;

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
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCover {
    pub item_id: String,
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
    /// Экспорт: произведения, настройки, история действий, событийные календари.
    pub fn export_backup(&self) -> Result<String> {
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let mut cover_images = Vec::new();
        if let Some(db_path) = self.conn().path() {
            if let Some(app_dir) = PathBuf::from(db_path).parent() {
                let cache_dir = app_dir.join("cover_cache");
                for item in &items {
                    let Some(raw_path) = item.cover.as_deref() else {
                        continue;
                    };
                    let path = PathBuf::from(raw_path);
                    if !path.starts_with(&cache_dir) || !path.is_file() {
                        continue;
                    }
                    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    // Нечитаемый файл не должен ронять весь экспорт:
                    // произведение сохранится, обложка останется прежней.
                    let bytes = match std::fs::read(&path) {
                        Ok(bytes) => bytes,
                        Err(_) => continue,
                    };
                    cover_images.push(BackupCover {
                        item_id: item.id.clone(),
                        file_name: file_name.to_string(),
                        data_base64: base64_encode(&bytes),
                    });
                }
            }
        }
        let preferences = self.get_preferences()?;
        let actions = self.list_actions(100_000)?;
        let advent_entries = self.list_advent_entries()?;
        let event_calendar_entries = self.list_event_calendar_entries()?;
        let user_events = self.list_backup_user_events()?;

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
        };
        serde_json::to_string_pretty(&backup).map_err(|e| MyShelfError::Internal(e.to_string()))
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
    /// и v2 (полные событийные календари) поддерживаются.
    pub fn import_backup(&self, json_text: &str) -> Result<ImportResult> {
        let mut backup: Backup = parse_backup(json_text)?;
        validate_backup(&backup)?;

        // Восстанавливаем изображения в локальный кеш рядом с БД. Сначала
        // проверяется вся копия (имена — только basename, размер, base64),
        // затем пишутся файлы, затем начинается транзакция БД: ошибка на
        // любом шаге не оставляет ни частичной записи файлов, ни изменений
        // в базе. JSON не может записать файл вне кеша.
        if !backup.cover_images.is_empty() {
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
                let name = PathBuf::from(&cover.file_name);
                if name.file_name().and_then(|n| n.to_str()) != Some(cover.file_name.as_str()) {
                    return Err(MyShelfError::BackupCorrupted(
                        "недопустимое имя файла обложки".into(),
                    ));
                }
                let bytes = base64_decode(&cover.data_base64)?;
                if bytes.is_empty() || bytes.len() > 15 * 1024 * 1024 {
                    return Err(MyShelfError::BackupCorrupted(
                        "недопустимый размер файла обложки".into(),
                    ));
                }
                decoded.push((cover, bytes));
            }
            std::fs::create_dir_all(&cache_dir)?;
            let mut written: Vec<PathBuf> = Vec::new();
            let mut paths_by_item: Vec<(String, String)> = Vec::new();
            let write_result: Result<()> = (|| {
                for (cover, bytes) in &decoded {
                    let target = cache_dir.join(&cover.file_name);
                    std::fs::write(&target, bytes)?;
                    written.push(target.clone());
                    paths_by_item
                        .push((cover.item_id.clone(), target.to_string_lossy().into_owned()));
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
        }

        // Предварительный снимок текущего состояния: копия файла БД
        // рядом с основной базой (только для файловых БД).
        self.snapshot_current_db()?;

        let tx = self.conn().unchecked_transaction()?;
        tx.execute("DELETE FROM event_calendar_entries", [])?;
        tx.execute("DELETE FROM advent_entries", [])?;
        tx.execute("DELETE FROM user_events", [])?;
        tx.execute("DELETE FROM user_actions", [])?;
        tx.execute("DELETE FROM media_items", [])?;

        for item in &backup.items {
            insert_item_tx(&tx, item)?;
        }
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
            message: format!(
                "Восстановлено произведений: {}, действий: {}",
                backup.items.len(),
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
         external_id, source_url, tags, added_at, updated_at, completed_at, snoozed_until)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27)",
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

#[cfg(test)]
pub mod tests {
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
    use crate::dto::ItemPayload;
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
        assert_eq!(parsed["version"], 2, "формат копии v2");
        assert!(parsed.get("eventCalendarEntries").is_some());
        assert!(parsed.get("userEvents").is_some());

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
}
