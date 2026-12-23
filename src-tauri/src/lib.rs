//! MyShelf Tauri 2 shell: единый экземпляр Repository + CatalogConfig
//! и команды, покрытые контрактом frontend (api.js). Пользовательские
//! операции атомарны: один жест = один вызов (PROMPT §1, §6).

use myshelf_core::catalog::{self, CatalogConfig};
use myshelf_core::clock::Clock;
use myshelf_core::dto::{
    Bootstrap, CatalogItem, Collection, CollectionInput, CollectionWithItems, EventCalendar,
    EventInfo, EventPayload, ImportResult, ItemFilters, ItemPayload, MediaItem, Preferences,
    RecommendationContext, RecommendationHistoryEntry, Stats, TagInfo,
};
use myshelf_core::error::{MyShelfError, Result};
use myshelf_core::repository::Repository;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

/// Глобальное состояние: БД и конфиг каталогов.
pub struct AppState {
    repo: Mutex<Repository>,
    config: Mutex<CatalogConfig>,
    /// Последний запрошенный requestId подбора: устаревший расчёт не
    /// фиксирует показ и не применяется поверх более нового запроса.
    recs_latest: std::sync::atomic::AtomicU64,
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

/// Раздел «Продолжить» (Этап B).
#[tauri::command]
fn get_continue_items(state: State<AppState>) -> Result<Vec<myshelf_core::dto::ContinueEntry>> {
    repo(&state)?.continue_items()
}

/// История значимых изменений прогресса записи (Этап A).
#[tauri::command]
fn get_progress_history(
    state: State<AppState>,
    id: String,
) -> Result<Vec<myshelf_core::dto::ProgressChange>> {
    repo(&state)?.progress_history(&id)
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

/// Обратная связь рекомендациям (Этап C): liked | disliked | want_later |
/// hidden | dislike_similar.
#[tauri::command]
fn set_item_feedback(state: State<AppState>, id: String, feedback: String) -> Result<MediaItem> {
    repo(&state)?.set_item_feedback(&id, &feedback)
}

/// Записи, скрытые из рекомендаций («не показывать повторно»).
#[tauri::command]
fn get_hidden_items(state: State<AppState>) -> Result<Vec<String>> {
    repo(&state)?.hidden_item_ids()
}

/// Вернуть скрытую запись в рекомендации.
#[tauri::command]
fn unhide_item(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.unhide_item(&id)?;
    Ok(true)
}

// ---- Умные коллекции (Этап G) ----

#[tauri::command]
fn list_smart_collections(
    state: State<AppState>,
) -> Result<Vec<myshelf_core::dto::SmartCollection>> {
    repo(&state)?.list_smart_collections()
}

#[tauri::command]
fn get_smart_collection_items(state: State<AppState>, id: String) -> Result<Vec<MediaItem>> {
    repo(&state)?.get_smart_collection_items(&id)
}

#[tauri::command]
fn create_smart_collection(
    state: State<AppState>,
    payload: myshelf_core::dto::SmartCollectionInput,
) -> Result<myshelf_core::dto::SmartCollection> {
    repo(&state)?.create_smart_collection(&payload)
}

#[tauri::command]
fn update_smart_collection(
    state: State<AppState>,
    id: String,
    payload: myshelf_core::dto::SmartCollectionInput,
) -> Result<()> {
    repo(&state)?.update_smart_collection(&id, &payload)
}

#[tauri::command]
fn delete_smart_collection(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_smart_collection(&id)
}

// ---- Статистика (Этап F) ----

#[tauri::command]
fn get_stats_detailed(
    state: State<AppState>,
    period: String,
) -> Result<myshelf_core::dto::StatsDetailed> {
    repo(&state)?.stats_detailed(&period)
}

// ---- Франшизы (Этап E) ----

#[tauri::command]
fn list_franchises(state: State<AppState>) -> Result<Vec<myshelf_core::dto::Franchise>> {
    repo(&state)?.list_franchises()
}

#[tauri::command]
fn get_franchise(
    state: State<AppState>,
    id: String,
) -> Result<myshelf_core::dto::FranchiseWithItems> {
    repo(&state)?.get_franchise(&id)
}

#[tauri::command]
fn create_franchise(
    state: State<AppState>,
    payload: myshelf_core::dto::FranchiseInput,
) -> Result<myshelf_core::dto::Franchise> {
    repo(&state)?.create_franchise(&payload)
}

#[tauri::command]
fn update_franchise(
    state: State<AppState>,
    id: String,
    payload: myshelf_core::dto::FranchiseInput,
) -> Result<()> {
    repo(&state)?.update_franchise(&id, &payload)
}

#[tauri::command]
fn delete_franchise(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_franchise(&id)
}

#[tauri::command]
fn add_item_to_franchise(
    state: State<AppState>,
    franchise_id: String,
    item_id: String,
    official_position: Option<i64>,
) -> Result<()> {
    repo(&state)?.add_item_to_franchise(&franchise_id, &item_id, official_position)
}

#[tauri::command]
fn remove_item_from_franchise(
    state: State<AppState>,
    franchise_id: String,
    item_id: String,
) -> Result<()> {
    repo(&state)?.remove_item_from_franchise(&franchise_id, &item_id)
}

#[tauri::command]
fn reorder_franchise(
    state: State<AppState>,
    franchise_id: String,
    item_ids: Vec<String>,
) -> Result<()> {
    repo(&state)?.reorder_franchise(&franchise_id, &item_ids)
}

#[tauri::command]
fn franchises_of_item(
    state: State<AppState>,
    id: String,
) -> Result<Vec<myshelf_core::dto::Franchise>> {
    repo(&state)?.franchises_of_item(&id)
}

// ---- Планировщик досуга (Этап D) ----

#[tauri::command]
fn generate_plan(
    state: State<AppState>,
    input: myshelf_core::dto::PlanGenerateInput,
) -> Result<Vec<myshelf_core::dto::PlanSuggestion>> {
    repo(&state)?.generate_plan(&input)
}

#[tauri::command]
fn save_plan(
    state: State<AppState>,
    title: String,
    plan_date: String,
    input: myshelf_core::dto::PlanGenerateInput,
    entries: Vec<myshelf_core::dto::PlanEntry>,
) -> Result<myshelf_core::dto::Plan> {
    repo(&state)?.save_plan(&title, &plan_date, &input, &entries)
}

#[tauri::command]
fn list_plans(state: State<AppState>) -> Result<Vec<myshelf_core::dto::Plan>> {
    repo(&state)?.list_plans()
}

#[tauri::command]
fn get_plan(state: State<AppState>, id: String) -> Result<myshelf_core::dto::Plan> {
    repo(&state)?.get_plan(&id)
}

#[tauri::command]
fn update_plan(
    state: State<AppState>,
    id: String,
    entries: Vec<myshelf_core::dto::PlanEntry>,
) -> Result<myshelf_core::dto::Plan> {
    repo(&state)?.update_plan(&id, &entries)
}

#[tauri::command]
fn delete_plan(state: State<AppState>, id: String) -> Result<bool> {
    repo(&state)?.delete_plan(&id)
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

/// Асинхронная команда: расчёт подбора идёт вне основного потока, а
/// `request_id` защищает от устаревших ответов — показ фиксируется только
/// для последнего запроса, frontend применяет только свой результат.
#[tauri::command(async)]
fn get_recommendations(
    state: State<AppState>,
    context: Option<RecommendationContext>,
    request_id: Option<u64>,
) -> Result<Vec<MediaItem>> {
    use std::sync::atomic::Ordering;
    if let Some(id) = request_id {
        state.recs_latest.store(id, Ordering::SeqCst);
    }
    let record_shown = match request_id {
        Some(id) => state.recs_latest.load(Ordering::SeqCst) == id,
        None => true,
    };
    repo(&state)?.recommendations_with_clock(
        &context.unwrap_or_default(),
        8,
        &Clock::Local,
        record_shown,
    )
}

#[tauri::command]
fn get_recommendation_history(
    state: State<AppState>,
    limit: Option<i64>,
) -> Result<Vec<RecommendationHistoryEntry>> {
    repo(&state)?.recommendation_history(limit.unwrap_or(200))
}

#[tauri::command]
fn clear_recommendation_history(state: State<AppState>) -> Result<i64> {
    repo(&state)?.clear_recommendation_history()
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

/// Событие прогресса поиска для frontend: один источник готов.
/// Формат согласован с `frontend/src/api.js` (catalog:progress listener).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogProgress {
    /// ID запроса: frontend игнорирует события чужих (устаревших) запросов.
    request_id: u64,
    provider: String,
    item_type: String,
    count: usize,
    /// Полная партия результатов: frontend добавляет её сразу, не ожидая invoke.
    items: Vec<CatalogItem>,
}

/// Итоговое событие поиска: все источники завершились.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogDone {
    request_id: u64,
    failed_providers: Vec<String>,
}

/// Кеш поиска живёт столько же, сколько раньше (72 часа), но теперь
/// по каждому провайдеру отдельно: сбой одного API не вытесняет
/// результаты остальных из кеша, а ошибочный пустой ответ не
/// запоминается как «успех».
const SEARCH_CACHE_HOURS: i64 = 72;

/// Сетевой поиск по каталогам с потоковой выдачей. Блокировка БД берётся
/// только на чтение/запись кеша короткими отрезками: `MutexGuard` нельзя
/// держать через `.await`. Каждый готовый источник сразу отправляет
/// событие `catalog:progress` с request_id — frontend дорисовывает
/// результаты до завершения всего поиска. Итоговый список команда
/// возвращает как раньше (совместимость контракта).
#[tauri::command]
async fn search_catalog(
    app: AppHandle,
    state: State<'_, AppState>,
    query: String,
    item_type: Option<String>,
    request_id: Option<u64>,
) -> Result<Vec<CatalogItem>> {
    let request_id = request_id.unwrap_or_default();
    // Ссылки длиннее обычного текстового запроса: лимит 120 символов
    // применён только к названиям (проверка адреса — в urlmeta).
    let query = catalog::validate_query_for_search(&query)?.into_owned();

    // Кеш читается по каждому провайдеру отдельно. Провайдеры, чьи
    // результаты уже в кеше, не опрашиваются по сети повторно; кеш
    // ошибки не содержит (ошибки не кешируются), поэтому упавший в
    // прошлый раз источник будет запрошен снова.
    let requested_type = item_type.as_deref();
    let wants = |kind: &str| {
        requested_type.is_none() || requested_type == Some("all") || requested_type == Some(kind)
    };
    let providers: Vec<(&'static str, &'static str)> = {
        let mut list = Vec::new();
        if wants("movie") {
            list.push(("cinemeta", "movie"));
            list.push(("tmdb", "movie"));
        }
        if wants("series") {
            list.push(("cinemeta", "series"));
            list.push(("tmdb", "series"));
        }
        if wants("anime") {
            list.push(("jikan", "anime"));
        }
        if wants("manga") {
            list.push(("jikan", "manga"));
        }
        if wants("book") {
            list.push(("openlibrary", "book"));
        }
        if wants("game") {
            list.push(("steam", "game"));
        }
        list
    };

    // ТМDB нужен только с ключом — без ключа его записи в кеше не ждём.
    let tmdb_key_present = { config(&state)?.tmdb_key.is_some() };
    let mut cached_batches: Vec<catalog::ProviderBatch> = Vec::new();
    let mut uncached_providers: Vec<(&'static str, &'static str)> = Vec::new();
    {
        let repository = repo(&state)?;
        for (provider, kind) in providers {
            if provider == "tmdb" && !tmdb_key_present {
                continue;
            }
            let key = catalog::cache_key_for_kind(&query, requested_type, provider, kind);
            match repository.cache_get(&key, SEARCH_CACHE_HOURS) {
                Ok(Some(items)) => cached_batches.push(catalog::ProviderBatch {
                    provider: provider.to_string(),
                    item_type: kind.to_string(),
                    items,
                }),
                _ => uncached_providers.push((provider, kind)),
            }
        }
    }

    // Кеш — тоже валидные результаты: их видно сразу, без сети.
    for batch in &cached_batches {
        let _ = app.emit(
            "catalog:progress",
            CatalogProgress {
                request_id,
                provider: batch.provider.clone(),
                item_type: batch.item_type.clone(),
                count: batch.items.len(),
                items: batch.items.clone(),
            },
        );
    }

    if uncached_providers.is_empty() {
        let combined = finalize_combined(&cached_batches, &query);
        let _ = app.emit(
            "catalog:done",
            CatalogDone {
                request_id,
                failed_providers: Vec::new(),
            },
        );
        if combined.is_empty() {
            return Err(MyShelfError::Catalog(
                "Ничего не найдено. Попробуй другое название.".into(),
            ));
        }
        return Ok(combined);
    }

    // Сетевой поиск по некешированным провайдерам. `search_catalog_remote`
    // сам посылает партии по мере готовности — колбэк пробрасывает их в
    // события WebView.
    let config = { config(&state)?.clone() };
    let app_handle = app.clone();
    let mut provider_errors: Vec<String> = Vec::new();
    let progress_app = app_handle.clone();
    // В callback попадают только успешно завершившиеся провайдеры, включая
    // успешный пустой ответ. Это позволяет не кешировать сетевые ошибки.
    let successful_batches = std::sync::Arc::new(Mutex::new(std::collections::HashMap::<
        String,
        catalog::ProviderBatch,
    >::new()));
    let callback_batches = successful_batches.clone();
    let result = catalog::search_catalog_remote(&config, &query, requested_type, |batch| {
        let app = progress_app.clone();
        let batches = callback_batches.clone();
        async move {
            if let Ok(mut completed) = batches.lock() {
                completed.insert(
                    format!("{}:{}", batch.provider, batch.item_type),
                    batch.clone(),
                );
            }
            let _ = app.emit(
                "catalog:progress",
                CatalogProgress {
                    request_id,
                    provider: batch.provider.clone(),
                    item_type: batch.item_type.clone(),
                    count: batch.items.len(),
                    items: batch.items.clone(),
                },
            );
        }
    })
    .await;

    let completed: Vec<catalog::ProviderBatch> = successful_batches
        .lock()
        .map(|batches| batches.values().cloned().collect())
        .unwrap_or_default();
    // Кешируем только провайдеров, для которых callback получил успешный
    // ответ. Успешный пустой список тоже кешируется, а сетевая ошибка —
    // нет: упавший источник будет запрошен повторно при следующем поиске.
    for batch in &completed {
        if let Ok(repository) = repo(&state) {
            let key = catalog::cache_key_for_kind(
                &query,
                requested_type,
                &batch.provider,
                &batch.item_type,
            );
            let _ =
                repository.cache_put(&key, &query, requested_type, &batch.provider, &batch.items);
        }
    }

    let combined = match result {
        Ok(fresh) => {
            // Объединяем кеш + свежие успешные партии и применяем общий порядок.
            let mut all = cached_batches;
            all.extend(completed);
            // Прямые ID-запросы возвращают результат без callback.
            if all.is_empty() && !fresh.is_empty() {
                all.extend(provider_batches_from(&fresh));
            }
            finalize_combined(&all, &query)
        }
        Err(error) => {
            // Сеть упала целиком (нет интернета): кеш всё равно отдаём,
            // если он есть — частичный результат лучше пустоты. Успешные
            // партии (в том числе пустые) уже закешированы выше.
            provider_errors.push(error.to_string());
            let mut all = cached_batches;
            all.extend(completed);
            let combined = finalize_combined(&all, &query);
            if combined.is_empty() {
                return Err(error);
            }
            combined
        }
    };

    let _ = app.emit(
        "catalog:done",
        CatalogDone {
            request_id,
            failed_providers: provider_errors,
        },
    );
    if combined.is_empty() {
        return Err(MyShelfError::Catalog(
            "Ничего не найдено. Попробуй другое название.".into(),
        ));
    }
    Ok(combined)
}

/// Сборка смешанного списка из партий провайдеров: релевантность
/// названия (точное совпадение → префикс → остальное), дедупликация
/// provider:provider_id + кросс-провайдерная (один фильм от Cinemeta
/// и TMDB — одна карточка), максимум 30 записей — как в поиске до кеша.
fn finalize_combined(batches: &[catalog::ProviderBatch], query: &str) -> Vec<CatalogItem> {
    let mut combined: Vec<CatalogItem> = batches
        .iter()
        .flat_map(|batch| batch.items.iter().cloned())
        .collect();
    catalog::sort_catalog_results(&mut combined, query);
    catalog::dedup_catalog_results(&mut combined);
    combined.truncate(30);
    combined
}

/// Разбивает итоговый список на партии по провайдерам для кеша.
/// Группировка идёт по фактическим provider/type элементов, поэтому
/// прямой ID-запрос (Steam/IMDb) не создаёт пустых партий для остальных
/// источников и не засоряет их кеш ложными «ничего не найдено».
fn provider_batches_from(items: &[CatalogItem]) -> Vec<catalog::ProviderBatch> {
    let mut grouped: std::collections::HashMap<(String, String), Vec<CatalogItem>> =
        std::collections::HashMap::new();
    for item in items {
        grouped
            .entry((item.provider.clone(), item.item_type.clone()))
            .or_default()
            .push(item.clone());
    }
    grouped
        .into_iter()
        .map(|((provider, item_type), items)| catalog::ProviderBatch {
            provider,
            item_type,
            items,
        })
        .collect()
}

/// Результат перезапроса обложки: обновлённая запись и признак того,
/// что картинка реально перекачана из источника (файл записан/валиден).
/// Путь к кешу детерминирован по URL, поэтому совпадение пути со старым
/// не означает неудачу — frontend ориентируется на `refreshed`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CoverRefetchOutcome {
    item: MediaItem,
    refreshed: bool,
}

/// Пере-получение обложки существующей записи (PROMPT §8): запись с
/// внешним ID провайдера, у которой обложка не скачалась, может её
/// безопасно перезапросить. Библиотека при открытии ничего не качает —
/// только по этому явному вызову. Восстановление сразу пачки записей
/// (после импорта старой копии без встроенных изображений) делает
/// frontend через серию таких вызовов.
#[tauri::command]
async fn refetch_item_cover(state: State<'_, AppState>, id: String) -> Result<CoverRefetchOutcome> {
    let (provider, external_id, item_type) = {
        let repository = repo(&state)?;
        let item = repository.get_item(&id)?;
        (
            item.external_provider.clone(),
            item.external_id.clone(),
            item.item_type.clone(),
        )
    };
    let (Some(provider), Some(external_id)) = (provider, external_id) else {
        // Без внешнего ID перезапрос невозможен — запись не трогаем.
        let item = repo(&state)?.get_item(&id)?;
        return Ok(CoverRefetchOutcome {
            item,
            refreshed: false,
        });
    };
    let config = { config(&state)?.clone() };
    let cover = catalog::refetch_cover(
        &config,
        &provider,
        &external_id,
        &id,
        Some(item_type.as_str()),
    )
    .await?;
    let repository = repo(&state)?;
    match cover {
        Some(local_path) => {
            let item = repository.update_item(
                &id,
                &ItemPayload {
                    cover: Some(Some(local_path)),
                    ..Default::default()
                },
            )?;
            Ok(CoverRefetchOutcome {
                item,
                refreshed: true,
            })
        }
        None => {
            let item = repository.get_item(&id)?;
            Ok(CoverRefetchOutcome {
                item,
                refreshed: false,
            })
        }
    }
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let dir = app_dir(app.handle())?;
            std::fs::create_dir_all(&dir)?;
            let db_path = dir.join("myshelf.db");
            let repository = Repository::open(&db_path)?;
            let config = CatalogConfig::load(&dir);
            // Разовая чистка просроченного кеша каталогов при старте:
            // таблица росла с каждым уникальным поиском и не удалялась.
            // Ошибка чистки не мешает запуску — это только кеш.
            if let Err(error) = repository.cleanup_catalog_cache(SEARCH_CACHE_HOURS) {
                eprintln!("catalog cache cleanup failed: {error}");
            }
            app.manage(AppState {
                repo: Mutex::new(repository),
                config: Mutex::new(config),
                recs_latest: std::sync::atomic::AtomicU64::new(0),
            });

            // Явно назначаем окну иконку из bundle-конфигурации.
            // Это покрывает runtime-иконку окна/панели задач Windows,
            // а не только иконку установщика и ярлыка.
            if let (Some(window), Some(icon)) =
                (app.get_webview_window("main"), app.default_window_icon())
            {
                window.set_icon(icon.clone())?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            get_continue_items,
            get_progress_history,
            set_item_feedback,
            get_hidden_items,
            unhide_item,
            list_smart_collections,
            get_smart_collection_items,
            create_smart_collection,
            update_smart_collection,
            delete_smart_collection,
            get_stats_detailed,
            list_franchises,
            get_franchise,
            create_franchise,
            update_franchise,
            delete_franchise,
            add_item_to_franchise,
            remove_item_from_franchise,
            reorder_franchise,
            franchises_of_item,
            generate_plan,
            save_plan,
            list_plans,
            get_plan,
            update_plan,
            delete_plan,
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
            get_recommendation_history,
            clear_recommendation_history,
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
            refetch_item_cover,
            create_item_from_catalog,
            update_preferences,
            get_stats,
            export_backup_json,
            import_backup_json
        ])
        .run(tauri::generate_context!())
        .expect("запустить MyShelf");
}
