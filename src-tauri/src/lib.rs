//! MyShelf Tauri 2 shell: единый экземпляр Repository + CatalogConfig
//! и команды, покрытые контрактом frontend (api.js). Пользовательские
//! операции атомарны: один жест = один вызов (PROMPT §1, §6).

use myshelf_core::catalog::{self, CatalogConfig};
use myshelf_core::clock::Clock;
use myshelf_core::dto::{
    Bootstrap, CatalogItem, Collection, CollectionInput, CollectionWithItems, EventCalendar,
    EventInfo, EventPayload, ImportResult, ItemFilters, ItemPayload, MediaItem, Preferences,
    RecommendationContext, Stats, TagInfo,
};
use myshelf_core::error::{MyShelfError, Result};
use myshelf_core::repository::Repository;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

/// Глобальное состояние: БД и конфиг каталогов.
pub struct AppState {
    repo: Mutex<Repository>,
    config: Mutex<CatalogConfig>,
}

fn repo<'a>(state: &'a State<'a, AppState>) -> Result<std::sync::MutexGuard<'a, Repository>> {
    state
        .repo
        .lock()
        .map_err(|_| MyShelfError::Internal("БД заблокирована".into()))
}

fn config<'a>(state: &'a State<'a, AppState>) -> Result<std::sync::MutexGuard<'a, CatalogConfig>> {
    state
        .config
        .lock()
        .map_err(|_| MyShelfError::Internal("конфиг каталогов заблокирован".into()))
}

fn app_dir(app: &AppHandle) -> Result<PathBuf> {
    app.path()
        .app_data_dir()
        .map_err(|e| MyShelfError::Internal(format!("не удалось определить каталог данных: {e}")))
}

// ---- Библиотека ----

#[tauri::command]
fn get_bootstrap(state: State<AppState>) -> Result<Bootstrap> {
    repo(&state)?.bootstrap()
}

#[tauri::command]
fn list_items(state: State<AppState>, filters: Option<ItemFilters>) -> Result<Vec<MediaItem>> {
    repo(&state)?.list_items(&filters.unwrap_or_default())
}

#[tauri::command]
fn create_item(state: State<AppState>, payload: ItemPayload) -> Result<MediaItem> {
    repo(&state)?.create_item(&payload)
}

#[tauri::command]
fn update_item(state: State<AppState>, id: String, payload: ItemPayload) -> Result<MediaItem> {
    repo(&state)?.update_item(&id, &payload)
}

#[tauri::command]
fn delete_item(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_item(&id)
}

/// Undo удаления: возвращает мягко удалённую запись на полку.
#[tauri::command]
fn restore_item(state: State<AppState>, id: String) -> Result<MediaItem> {
    repo(&state)?.restore_item(&id)
}

// ---- Коллекции ----

#[tauri::command]
fn list_collections(state: State<AppState>) -> Result<Vec<Collection>> {
    repo(&state)?.list_collections()
}

#[tauri::command]
fn get_collection(state: State<AppState>, id: String) -> Result<CollectionWithItems> {
    repo(&state)?.get_collection(&id)
}

#[tauri::command]
fn create_collection(state: State<AppState>, payload: CollectionInput) -> Result<Collection> {
    repo(&state)?.create_collection(&payload)
}

#[tauri::command]
fn update_collection(state: State<AppState>, id: String, payload: CollectionInput) -> Result<()> {
    repo(&state)?.update_collection(&id, &payload)
}

#[tauri::command]
fn delete_collection(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_collection(&id)
}

#[tauri::command]
fn add_item_to_collection(
    state: State<AppState>,
    collection_id: String,
    item_id: String,
) -> Result<()> {
    repo(&state)?.add_item_to_collection(&collection_id, &item_id)
}

#[tauri::command]
fn remove_item_from_collection(
    state: State<AppState>,
    collection_id: String,
    item_id: String,
) -> Result<()> {
    repo(&state)?.remove_item_from_collection(&collection_id, &item_id)
}

#[tauri::command]
fn set_item_status(
    state: State<AppState>,
    id: String,
    status: String,
    extra: Option<ItemPayload>,
) -> Result<MediaItem> {
    repo(&state)?.set_item_status(&id, &status, extra.as_ref())
}

// ---- Транзакционные пользовательские операции (PROMPT §1) ----

#[tauri::command]
fn rate_item(
    state: State<AppState>,
    id: String,
    rating: i64,
    note: Option<String>,
) -> Result<MediaItem> {
    repo(&state)?.rate_item(&id, rating, note.as_deref())
}

#[tauri::command]
fn choose_item(
    state: State<AppState>,
    id: String,
    extra: Option<ItemPayload>,
) -> Result<MediaItem> {
    repo(&state)?.choose_item(&id, extra.as_ref())
}

#[tauri::command]
fn start_item(state: State<AppState>, id: String, extra: Option<ItemPayload>) -> Result<MediaItem> {
    repo(&state)?.start_item(&id, extra.as_ref())
}

#[tauri::command]
fn complete_item(state: State<AppState>, id: String) -> Result<MediaItem> {
    repo(&state)?.complete_item(&id)
}

#[tauri::command]
fn skip_item(state: State<AppState>, id: String) -> Result<MediaItem> {
    repo(&state)?.skip_item(&id)
}

#[tauri::command]
fn snooze_item(
    state: State<AppState>,
    id: String,
    extra: Option<ItemPayload>,
) -> Result<MediaItem> {
    repo(&state)?.snooze_item(&id, extra.as_ref())
}

#[tauri::command]
fn update_progress(
    state: State<AppState>,
    id: String,
    progress: serde_json::Value,
) -> Result<MediaItem> {
    repo(&state)?.update_progress(&id, progress)
}

/// Ручная запись действия остаётся для совместимости (показы, refresh);
/// в новых операциях frontend вызывает атомарные команды выше.
#[tauri::command]
fn record_action(
    state: State<AppState>,
    item_id: Option<String>,
    action_type: String,
    value: Option<serde_json::Value>,
) -> Result<bool> {
    repo(&state)?.record_action(item_id.as_deref(), &action_type, value)?;
    Ok(true)
}

// ---- Рекомендации ----

#[tauri::command]
fn get_recommendations(
    state: State<AppState>,
    context: Option<RecommendationContext>,
) -> Result<Vec<MediaItem>> {
    repo(&state)?.recommendations(&context.unwrap_or_default(), 8)
}

// ---- Событийные календари (PROMPT §3) ----

#[tauri::command]
fn get_active_events(state: State<AppState>) -> Result<Vec<myshelf_core::dto::ActiveEventSummary>> {
    repo(&state)?.active_event_summaries()
}

#[tauri::command]
fn get_event_calendar(state: State<AppState>, event_id: String) -> Result<EventCalendar> {
    repo(&state)?.event_calendar(&event_id, &Clock::Local)
}

#[tauri::command]
fn get_seasonal_calendar(state: State<AppState>) -> Result<EventCalendar> {
    repo(&state)?.seasonal_calendar()
}

#[tauri::command]
fn open_event_day(state: State<AppState>, event_id: String, slot: i64) -> Result<MediaItem> {
    repo(&state)?.open_event_day(&event_id, slot, &Clock::Local)
}

#[tauri::command]
fn list_user_events(state: State<AppState>) -> Result<Vec<EventInfo>> {
    repo(&state)?.list_user_events()
}

#[tauri::command]
fn create_user_event(state: State<AppState>, payload: EventPayload) -> Result<String> {
    repo(&state)?.create_user_event(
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
}

#[tauri::command]
fn update_user_event(
    state: State<AppState>,
    id: String,
    payload: EventPayload,
) -> Result<EventInfo> {
    repo(&state)?.update_user_event(
        &id,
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
}

#[tauri::command]
fn delete_user_event(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_user_event(&id)
}

// ---- Пользовательские теги ----

#[tauri::command]
fn list_tags(state: State<AppState>) -> Result<Vec<TagInfo>> {
    repo(&state)?.list_tags()
}

#[tauri::command]
fn rename_tag(state: State<AppState>, old: String, new: String) -> Result<i64> {
    repo(&state)?.rename_tag(&old, &new)
}

#[tauri::command]
fn delete_tag(state: State<AppState>, tag: String) -> Result<i64> {
    repo(&state)?.delete_tag(&tag)
}

// ---- Каталоги ----

/// Сетевой поиск по каталогам. Блокировка БД берётся только на чтение/запись
/// кеша короткими отрезками: `MutexGuard` нельзя держать через `.await`.
#[tauri::command]
async fn search_catalog(
    state: State<'_, AppState>,
    query: String,
    item_type: Option<String>,
) -> Result<Vec<CatalogItem>> {
    let query = catalog::validate_query(&query)?.to_string();
    let cache_key = catalog::cache_key_for(&query, item_type.as_deref());

    {
        let repository = repo(&state)?;
        if let Some(cached) = repository.cache_get(&cache_key, 72)? {
            return Ok(cached);
        }
    }

    let config = { config(&state)?.clone() };
    let results = catalog::search_catalog_remote(&config, &query, item_type.as_deref()).await?;

    {
        let repository = repo(&state)?;
        repository.cache_put(&cache_key, &query, item_type.as_deref(), "remote", &results)?;
    }
    Ok(results)
}

/// Добавление произведения из каталога: сохраняет все метаданные
/// провайдера (provider, providerId, sourceUrl, жанры) и качает обложку
/// в локальный кеш (PROMPT §4). Запись создаётся до скачивания, поэтому
/// отсутствие сети не теряет произведение; при ошибке ставится заглушка.
#[tauri::command]
async fn create_item_from_catalog(
    state: State<'_, AppState>,
    found: CatalogItem,
    overrides: Option<ItemPayload>,
) -> Result<MediaItem> {
    let mut payload = catalog::catalog_item_to_payload(&found);
    catalog::apply_catalog_overrides(&mut payload, overrides.as_ref());
    let effective_cover = payload
        .cover
        .as_ref()
        .and_then(|cover| cover.as_deref())
        .map(str::to_string);

    // Короткая блокировка: только создание записи в SQLite.
    let created = { repo(&state)?.create_item(&payload)? };

    let cover = match effective_cover {
        Some(url) if url.starts_with("http://") || url.starts_with("https://") => {
            let config = { config(&state)?.clone() };
            match catalog::cache_cover(&config, &created.id, &url).await {
                Ok(Some(local_path)) => local_path,
                Ok(None) | Err(_) => catalog::COVER_PLACEHOLDER.to_string(),
            }
        }
        Some(local) if !local.trim().is_empty() => local,
        _ => catalog::COVER_PLACEHOLDER.to_string(),
    };

    // Короткая блокировка: сохраняем локальный путь к обложке в SQLite.
    let item = repo(&state)?.update_item(
        &created.id,
        &ItemPayload {
            cover: Some(Some(cover)),
            ..Default::default()
        },
    )?;
    Ok(item)
}

// ---- Настройки, статистика, бэкапы ----

#[tauri::command]
fn update_preferences(state: State<AppState>, payload: serde_json::Value) -> Result<Preferences> {
    repo(&state)?.update_preferences(&payload)
}

#[tauri::command]
fn get_stats(state: State<AppState>) -> Result<Stats> {
    repo(&state)?.stats()
}

#[tauri::command]
fn export_backup_json(state: State<AppState>) -> Result<String> {
    repo(&state)?.export_backup()
}

#[tauri::command]
fn import_backup_json(state: State<AppState>, json_text: String) -> Result<ImportResult> {
    repo(&state)?.import_backup(&json_text)
}

// ---- Запуск ----

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app_dir(app.handle())?;
            std::fs::create_dir_all(&dir)?;
            let db_path = dir.join("myshelf.db");
            let repository = Repository::open(&db_path)?;
            let config = CatalogConfig::load(&dir);
            app.manage(AppState {
                repo: Mutex::new(repository),
                config: Mutex::new(config),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            list_items,
            create_item,
            update_item,
            delete_item,
            restore_item,
            list_collections,
            get_collection,
            create_collection,
            update_collection,
            delete_collection,
            add_item_to_collection,
            remove_item_from_collection,
            set_item_status,
            rate_item,
            choose_item,
            start_item,
            complete_item,
            skip_item,
            snooze_item,
            update_progress,
            record_action,
            get_recommendations,
            get_active_events,
            get_event_calendar,
            get_seasonal_calendar,
            open_event_day,
            list_user_events,
            create_user_event,
            update_user_event,
            delete_user_event,
            list_tags,
            rename_tag,
            delete_tag,
            search_catalog,
            create_item_from_catalog,
            update_preferences,
            get_stats,
            export_backup_json,
            import_backup_json
        ])
        .run(tauri::generate_context!())
        .expect("запустить MyShelf");
}
