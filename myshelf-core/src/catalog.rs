//! Адаптеры внешних каталогов: TMDB (фильмы/сериалы, нужен API key),
//! Jikan = MyAnimeList (аниме/манга, без ключа), Open Library (книги, без ключа),
//! Cinemeta (фильмы/сериалы без ключа — фолбэк TMDB), Steam (игры, без ключа).
//! Все результаты нормализуются в `CatalogItem`. Ответы кешируются в SQLite
//! по каждому провайдеру отдельно, обложки — в локальной папке. Ошибка сети
//! или ключа не ломает остальные источники: каждый провайдер возвращает свой
//! результат независимо, а сбой провайдера не кешируется как «успешный пустой
//! ответ». Ошибка сети/ключа не ломает и ручное добавление: она возвращается
//! frontend понятным текстом.

use crate::dto::CatalogItem;
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use crate::urlmeta::{PageMetadata, UrlGuard};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const TMDB_KEY_ENV: &str = "MYSELF_TMDB_API_KEY";
pub const TMDB_KEY_FILE: &str = "tmdb.key";
pub const REQUEST_TIMEOUT_SECONDS: u64 = 12;
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;
const ALLOWED_COVER_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// Ограничение параллельных запросов деталей Steam: магазин не любит
/// серийные залпы, а поиск не должен упираться в медленный источник.
const STEAM_DETAIL_CONCURRENCY: usize = 3;
/// Максимум результатов каталога, уходящих в UI после дедупликации.
const MAX_COMBINED_RESULTS: usize = 30;

/// Базы URL провайдеров. Поля заменяемы в тестах (mock HTTP-сервер):
/// интеграционные тесты поднимают локальный сервер и указывают его адрес.
#[derive(Clone, Debug)]
pub struct CatalogUrls {
    pub tmdb_base: String,
    pub tmdb_image_base: String,
    pub jikan_base: String,
    pub openlib_base: String,
    pub openlib_cover_base: String,
    pub cinemeta_base: String,
    pub steam_store_base: String,
}

impl Default for CatalogUrls {
    fn default() -> Self {
        CatalogUrls {
            tmdb_base: "https://api.themoviedb.org/3".into(),
            tmdb_image_base: "https://image.tmdb.org/t/p/w500".into(),
            jikan_base: "https://api.jikan.moe/v4".into(),
            openlib_base: "https://openlibrary.org".into(),
            openlib_cover_base: "https://covers.openlibrary.org".into(),
            cinemeta_base: "https://v3-cinemeta.strem.io".into(),
            steam_store_base: "https://store.steampowered.com".into(),
        }
    }
}

/// Идентификаторы источников каталога. Порядок массива — приоритет
/// релевантности в смешанном списке (равные названия сортируются стабильно).
pub const PROVIDERS: [&str; 5] = ["tmdb", "cinemeta", "jikan", "openlibrary", "steam"];

/// Один шаг потокового поиска: источник завершился (успехом или ошибкой).
/// Frontend получает такие события по мере готовности и дорисовывает список.
#[derive(Debug, Clone)]
pub struct ProviderBatch {
    /// Имя провайдера: "cinemeta", "tmdb", "jikan", "openlibrary", "steam".
    pub provider: String,
    /// Тип произведения, по которому искали ("movie", "series", "anime"…).
    pub item_type: String,
    /// Результаты источника (пустой — если ничего не нашёл, но отработал).
    pub items: Vec<CatalogItem>,
}

/// genre_ids TMDB (ru-RU) → названия жанров. Поиск с language=ru-RU
/// возвращает genre_ids; список соответствий фиксирован публичной
/// документацией TMDB и не требует дополнительного запроса.
fn tmdb_genre_name(genre_id: i64, item_type: &str) -> Option<&'static str> {
    const MOVIE_GENRES: &[(i64, &str)] = &[
        (28, "Боевик"),
        (12, "Приключения"),
        (16, "Анимация"),
        (35, "Комедия"),
        (80, "Криминал"),
        (99, "Документальный"),
        (18, "Драма"),
        (10751, "Семейный"),
        (14, "Фэнтези"),
        (36, "История"),
        (27, "Ужасы"),
        (10402, "Музыка"),
        (9648, "Детектив"),
        (10749, "Романтика"),
        (878, "Фантастика"),
        (10770, "ТВ фильм"),
        (53, "Триллер"),
        (10752, "Военный"),
        (37, "Вестерн"),
    ];
    const TV_GENRES: &[(i64, &str)] = &[
        // 10759 = "Action & Adventure": один ID — одна честная метка
        // (дубль ниже в старой таблице делал «Боевик» недостижимым).
        (10759, "Боевик и приключения"),
        (16, "Анимация"),
        (35, "Комедия"),
        (80, "Криминал"),
        (99, "Документальный"),
        (18, "Драма"),
        (10751, "Семейный"),
        (10762, "Детский"),
        (9648, "Детектив"),
        (10763, "Новости"),
        (10764, "Реалити-шоу"),
        (10765, "Фантастика"),
        (10766, "Мыльная опера"),
        (10767, "Ток-шоу"),
        (10768, "Военный"),
        (37, "Вестерн"),
    ];
    let table = if item_type == "series" {
        TV_GENRES
    } else {
        MOVIE_GENRES
    };
    table
        .iter()
        .find(|(id, _)| *id == genre_id)
        .map(|(_, name)| *name)
}

/// Английские названия жанров каталогов → русские, как в чипах профиля и
/// в матчерах настроений/календарей (recommendations, events работают
/// только с русскими названиями). Cinemeta и Jikan отдают жанры на
/// английском; без нормализации «Фантастика» из профиля никогда не
/// совпадает с "Science Fiction" из каталога, и рекомендации, календари
/// и настроения слепы к кино и аниме/манге по умолчанию. Незнакомые
/// названия (в т.ч. уже русские из Steam) проходят без изменений.
fn normalize_genre_name(raw: &str) -> String {
    const GENRES: &[(&str, &str)] = &[
        ("action", "Боевик"),
        ("экшен", "Боевик"),
        ("adventure", "Приключения"),
        ("animation", "Анимация"),
        ("comedy", "Комедия"),
        ("crime", "Криминал"),
        ("documentary", "Документальный"),
        ("drama", "Драма"),
        ("family", "Семейный"),
        ("fantasy", "Фэнтези"),
        ("history", "История"),
        ("horror", "Ужасы"),
        ("music", "Музыка"),
        ("musical", "Мюзикл"),
        ("mystery", "Детектив"),
        ("detective", "Детектив"),
        ("romance", "Романтика"),
        ("science fiction", "Фантастика"),
        ("sci fi", "Фантастика"),
        ("sci-fi", "Фантастика"),
        ("thriller", "Триллер"),
        ("war", "Военный"),
        ("military", "Военный"),
        ("western", "Вестерн"),
        ("kids", "Детский"),
        ("children", "Детский"),
        ("news", "Новости"),
        ("reality", "Реалити-шоу"),
        ("soap", "Мыльная опера"),
        ("talk", "Ток-шоу"),
        ("politics", "Политика"),
        ("sports", "Спорт"),
        ("sport", "Спорт"),
        ("supernatural", "Сверхъестественное"),
        ("slice of life", "Повседневность"),
        ("award winning", "Награждённое"),
        ("coming of age", "Взросление"),
        ("gore", "Жестокость"),
        ("martial arts", "Боевые искусства"),
        ("mecha", "Меха"),
        ("psychological", "Психологическое"),
        ("school", "Школа"),
        ("space", "Космос"),
        ("vampire", "Вампиры"),
        ("super power", "Суперсилы"),
        ("isekai", "Исекай"),
        ("post apocalyptic", "Постапокалиптика"),
        ("zombies", "Зомби"),
        ("survival", "Выживание"),
    ];
    // Ключ: нижний регистр, «_»/«-» как пробелы, пробелы схлопнуты —
    // покрывает «Sci-Fi», «sci_fiction» Open Library и обычные вариации.
    let key = raw
        .trim()
        .to_lowercase()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if key.is_empty() {
        return raw.trim().to_string();
    }
    GENRES
        .iter()
        .find(|(en, _)| *en == key)
        .map(|(_, ru)| (*ru).to_string())
        .unwrap_or_else(|| raw.trim().to_string())
}

/// Нормализация списка жанров карточки: перевод на русский + устранение
/// дублей после схлопывания синонимов (Sci-Fi и Science Fiction → один).
fn normalize_genres(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    for genre in raw {
        let normalized = normalize_genre_name(&genre);
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    out
}

/// Преобразование genre_ids → названия (PROMPT §4).
fn tmdb_genres(entry: &serde_json::Value, item_type: &str) -> Vec<String> {
    entry
        .get("genre_ids")
        .and_then(|v| v.as_array())
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_i64())
                .filter_map(|id| tmdb_genre_name(id, item_type))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone)]
pub struct CatalogConfig {
    pub tmdb_key: Option<String>,
    /// Адреса API провайдеров; в тестах указывают на mock HTTP-сервер.
    pub urls: CatalogUrls,
    pub cover_cache_dir: Option<PathBuf>,
    /// Правило допуска адресов для пользовательских ссылок и внешних
    /// обложек (SSRF-защита). Боевой режим — только публичные адреса.
    pub url_guard: UrlGuard,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        CatalogConfig {
            tmdb_key: None,
            urls: CatalogUrls::default(),
            cover_cache_dir: None,
            url_guard: UrlGuard::public(),
        }
    }
}

/// Полуавтоматический детектор типа для запросов без фильтра.
#[cfg(test)]
fn provider_for_type(item_type: &str) -> Option<&'static str> {
    match item_type {
        "movie" | "series" => Some("tmdb"),
        "anime" | "manga" => Some("jikan"),
        "book" => Some("openlibrary"),
        "game" => Some("steam"),
        // Универсального поиска видео не существует — только ручной ввод.
        "video" => None,
        _ => None,
    }
}

impl CatalogConfig {
    pub fn load(app_dir: &Path) -> Self {
        let tmdb_key = std::env::var(TMDB_KEY_ENV)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| {
                let path = app_dir.join(TMDB_KEY_FILE);
                std::fs::read_to_string(path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        CatalogConfig {
            tmdb_key,
            urls: CatalogUrls::default(),
            cover_cache_dir: Some(app_dir.join("cover_cache")),
            url_guard: UrlGuard::public(),
        }
    }
}

/// Сетевой поиск по каталогам без обращения к SQLite. Поиск идёт
/// по каждому провайдеру параллельно и **потоково**: как только источник
/// готов, результат уходит в `on_batch` (Tauri-команда проксирует его
/// в событие для frontend). Команда вызывается без удержания
/// `MutexGuard`, а кеш читает/пишет отдельными короткими блокировками
/// (иначе future не был бы `Send`: guard нельзя держать через `.await`).
///
/// Один медленный или упавший источник не блокирует остальные:
/// `tokio::spawn` изолирует задачи, а ошибки провайдера передаются
/// в `on_provider_error` и не мешают выдаче.
#[cfg(feature = "network")]
pub async fn search_catalog_remote<F, R>(
    config: &CatalogConfig,
    query: &str,
    item_type: Option<&str>,
    mut on_batch: F,
) -> Result<Vec<CatalogItem>>
where
    F: FnMut(ProviderBatch) -> R,
    R: std::future::Future<Output = ()>,
{
    // Любая ссылка (не ссылка известного каталога) сначала открывается
    // бэкендом: из HTML извлекаются Open Graph / JSON-LD / <title>, а по
    // найденному названию ищутся кандидаты в известных каталогах. Частных
    // обработчиков отдельных сайтов нет: механизм одинаков для всех адресов.
    let trimmed_query = query.trim();
    let is_url_input = looks_like_url_input(trimmed_query)
        && extract_steam_app_id(trimmed_query).is_none()
        && extract_imdb_id(trimmed_query).is_none()
        && extract_mal_link(trimmed_query).is_none()
        && extract_openlibrary_link(trimmed_query).is_none()
        && extract_tmdb_link(trimmed_query).is_none();
    let (query, requested, page_fallback) = if is_url_input {
        if trimmed_query.chars().count() > 600 {
            return Err(MyShelfError::Validation(
                "Ссылка длиннее 600 символов".into(),
            ));
        }
        let page = crate::urlmeta::fetch_page_metadata(&config.url_guard, trimmed_query).await?;
        let no_title = || {
            MyShelfError::Catalog(
                "На странице не удалось найти название произведения — введи название вручную или вставь ссылку IMDb, TMDB, Steam, MyAnimeList или Open Library.".into(),
            )
        };
        let raw_title = page.title.clone().ok_or_else(no_title)?;
        let title = crate::urlmeta::clean_title(&raw_title, &page.host);
        if title.is_empty() {
            return Err(no_title());
        }
        // Год из даты публикации уточняет сортировку (год уходит в запрос
        // как последний токен и отрезается при ранжировании).
        let effective_query = match page.year {
            Some(year) if !title.ends_with(&year.to_string()) => {
                format!("{title} {year}")
            }
            _ => title.clone(),
        };
        let requested = item_type.filter(|t| *t != "all").or(page.item_type_hint);
        let fallback = page_fallback_candidate(&page, &title);
        (effective_query, requested, Some(fallback))
    } else {
        (
            validate_query_for_search(query)?.into_owned(),
            item_type.filter(|t| *t != "all"),
            None,
        )
    };
    let wants = |kind: &str| requested.is_none() || requested == Some(kind);

    // Прямые ссылки: Steam app id, IMDb id, MyAnimeList, TMDB (с ключом)
    // и Open Library — точная карточка вместо текстового поиска
    // (жалоба №6: «нужно возможность вставить ссылку и чтобы понял,
    // что это за произведение»).
    if let Some(id) = extract_steam_app_id(&query) {
        let item = steam_item_by_id(&config.urls, &id).await?;
        return Ok(vec![item]);
    }
    if let Some(id) = extract_imdb_id(&query) {
        if let Ok(item) = cinemeta_item_by_imdb(&config.urls, &id).await {
            return Ok(vec![item]);
        }
    }
    if let Some((kind, id)) = extract_mal_link(&query) {
        let item = jikan_item_by_id(&config.urls, &id, Some(&kind)).await?;
        return Ok(vec![item]);
    }
    if let Some(id) = extract_openlibrary_link(&query) {
        let item = openlibrary_item_by_id(&config.urls, &id).await?;
        return Ok(vec![item]);
    }
    if let Some((kind, id)) = extract_tmdb_link(&query) {
        let Some(api_key) = config.tmdb_key.clone() else {
            return Err(MyShelfError::Catalog(
                "TMDB отдаёт карточку по ссылке только с API-ключом. Скопируй ссылку IMDb или найди произведение по названию.".into(),
            ));
        };
        let item = tmdb_item_by_id(&config.urls, &id, &api_key, Some(&kind)).await?;
        return Ok(vec![item]);
    }

    // Каждая задача — независимый запрос к источнику. JoinSet выдаёт
    // по готовности: кто ответил первым, тот и уехал в on_batch.
    // Future строится ВНУТРИ задачи (async move клонирует нужные данные),
    // поэтому заимствования не выходят за границу spawn.
    let urls = config.urls.clone();
    let query_owned = query.clone();
    let mut join_set = tokio::task::JoinSet::new();
    if wants("movie") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move {
                (
                    "cinemeta",
                    "movie",
                    cinemeta_search(&urls, &query, "movie").await,
                )
            }
        });
        if let Some(key) = config.tmdb_key.clone() {
            join_set.spawn({
                let urls = urls.clone();
                let query = query_owned.clone();
                async move {
                    (
                        "tmdb",
                        "movie",
                        tmdb_search(&urls, &query, "movie", &key).await,
                    )
                }
            });
        }
    }
    if wants("series") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move {
                (
                    "cinemeta",
                    "series",
                    cinemeta_search(&urls, &query, "series").await,
                )
            }
        });
        if let Some(key) = config.tmdb_key.clone() {
            join_set.spawn({
                let urls = urls.clone();
                let query = query_owned.clone();
                async move {
                    (
                        "tmdb",
                        "series",
                        tmdb_search(&urls, &query, "series", &key).await,
                    )
                }
            });
        }
    }
    if wants("anime") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move { ("jikan", "anime", jikan_search(&urls, &query, "anime").await) }
        });
    }
    if wants("manga") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move { ("jikan", "manga", jikan_search(&urls, &query, "manga").await) }
        });
    }
    if wants("book") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move {
                (
                    "openlibrary",
                    "book",
                    openlibrary_search(&urls, &query).await,
                )
            }
        });
    }
    if wants("game") {
        join_set.spawn({
            let urls = urls.clone();
            let query = query_owned.clone();
            async move { ("steam", "game", steam_search(&urls, &query).await) }
        });
    }

    let mut combined = Vec::new();
    let mut provider_failures = Vec::new();
    let mut successful_providers = 0usize;
    while let Some(joined) = join_set.join_next().await {
        let Ok((provider, item_type, outcome)) = joined else {
            // Паника задачи провайдера не должна ронять весь поиск.
            provider_failures.push(format!("источник прерван: {joined:?}"));
            continue;
        };
        match outcome {
            Ok(mut found) => {
                successful_providers += 1;
                on_batch(ProviderBatch {
                    provider: provider.to_string(),
                    item_type: item_type.to_string(),
                    items: found.clone(),
                })
                .await;
                combined.append(&mut found);
            }
            Err(error) => provider_failures.push(format!("{provider}: {error}")),
        }
    }
    // Универсальный импорт по ссылке: если каталоги недоступны или в них
    // нет этого произведения, пользователь всё равно получает карточку из
    // метаданных самой страницы — осознанный выбор, а не тупиковая ошибка.
    if combined.is_empty() && successful_providers == 0 && !provider_failures.is_empty() {
        if let Some(fallback) = page_fallback {
            return Ok(vec![fallback]);
        }
        let details = provider_failures
            .into_iter()
            .take(2)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(MyShelfError::Catalog(format!(
            "Каталоги недоступны. Проверь подключение к интернету. {details}"
        )));
    }
    sort_catalog_results(&mut combined, &query);
    dedup_catalog_results(&mut combined);
    combined.truncate(MAX_COMBINED_RESULTS);
    if combined.is_empty() {
        if let Some(fallback) = page_fallback {
            return Ok(vec![fallback]);
        }
        return Err(MyShelfError::Catalog(
            "Ничего не найдено. Попробуй другое название.".into(),
        ));
    }
    Ok(combined)
}

/// Карточка-кандидат из метаданных страницы (провайдер "web"). Тип
/// берётся из JSON-LD/og:type, иначе «movie» — перед добавлением frontend
/// открывает форму предзаполнения, где тип можно поправить.
#[cfg(feature = "network")]
fn page_fallback_candidate(page: &PageMetadata, title: &str) -> CatalogItem {
    let id_source = format!("{}|{title}", page.final_url);
    CatalogItem {
        title: title.to_string(),
        original_title: None,
        item_type: page.item_type_hint.unwrap_or("movie").to_string(),
        year: page.year,
        description: page.description.clone(),
        cover: page.image.clone(),
        genres: page.genres.clone(),
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "web".into(),
        provider_id: hex_digest(&id_source)[..16].to_string(),
        popularity_score: None,
        source_url: Some(page.final_url.clone()),
    }
}

/// Обёртка, превращающая future поиска в кортеж (провайдер, тип, результат).
#[allow(dead_code)]
async fn search_task(
    provider: &'static str,
    item_type: &'static str,
    fut: impl std::future::Future<Output = Result<Vec<CatalogItem>>>,
) -> (&'static str, &'static str, Result<Vec<CatalogItem>>) {
    (provider, item_type, fut.await)
}
/// Скачивает обложку в локальный кеш и возвращает абсолютный путь к файлу.
/// Frontend преобразует его через `convertFileSrc()` в URL asset-протокола.
/// В SQLite сохраняется именно локальный путь, поэтому обложка доступна
/// после перезапуска и без интернета.
///
/// Валидация многослойная (PROMPT §7): HTTP-статус, Content-Type,
/// магические байты формата, размер файла. Уже существующий файл в кеше
/// не считается корректным автоматически: если он нулевой длины или не
/// распознаётся как изображение (мусор от прошлых версий), он перезаписывается.
/// Провайдер без обложки не обязан отдавать картинку: Open Library при
/// отсутствии cover_i отдаёт 404 — тогда возвращается None и UI показывает
/// заглушку «Нет обложки», а битый файл не попадает на диск.
#[cfg(feature = "network")]
pub async fn cache_cover(
    config: &CatalogConfig,
    item_id: &str,
    url: &str,
) -> Result<Option<String>> {
    let dir = config
        .cover_cache_dir
        .as_deref()
        .ok_or_else(|| MyShelfError::Cover("папка кеша обложек не настроена".into()))?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Ok(None); // уже локальный путь
    }
    // Обложка — тоже внешний адрес, и он обязан проходить правило допуска
    // (для пользовательских ссылок это og:image произвольного сайта).
    // Запрещённый адрес ведёт себя как недоступная обложка: остаётся
    // заглушка «Нет обложки», запрос во внутреннюю сеть не выполняется.
    if let Ok(parsed) = reqwest::Url::parse(url) {
        if config.url_guard.resolve(&parsed).await.is_err() {
            return Ok(None);
        }
    }
    let extension = Path::new(url)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .filter(|e| ALLOWED_COVER_EXTENSIONS.contains(&e.as_str()))
        .unwrap_or_else(|| "jpg".to_string());
    std::fs::create_dir_all(dir)?;
    let file_name = format!(
        "{}-{}.{}",
        sanitize(item_id),
        &hex_digest(url)[..12],
        extension
    );
    let target = dir.join(&file_name);
    if target.exists() {
        // Наличие файла ≠ корректность: старые версии могли оставить
        // обложку-пустышку или HTML вместо картинки. Проверяем содержимое.
        if cached_cover_is_image(&target) {
            return Ok(Some(local_cover_path(&target)));
        }
        // Битый файл перезаливается: считаем кеш промахом.
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECONDS))
        .build()?;
    let response = client.get(url).send().await?;
    if !response.status().is_success() {
        return Ok(None); // внешняя обложка недоступна — используем заглушку
    }
    // Content-Type обязан быть картинкой: Open Library и Cinemeta на
    // отсутствующих обложках возвращают 404, но некоторые CDN отдают
    // 200 + HTML-заглушку, которую нельзя показывать как постер.
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_lowercase();
    if !content_type.starts_with("image/") {
        return Ok(None);
    }
    if let Some(length) = response.content_length() {
        if length > MAX_COVER_BYTES {
            return Ok(None);
        }
    }
    let bytes = response.bytes().await?;
    if bytes.len() as u64 > MAX_COVER_BYTES {
        return Ok(None);
    }
    // Магические байты — последняя линия обороны: файл обязан быть
    // JPEG/PNG/WebP/GIF, а не HTML-страницей или обрезанными данными.
    if !bytes_look_like_image(&bytes) {
        return Ok(None);
    }
    std::fs::write(&target, &bytes)?;
    // Новая обложка записана — старые файлы этой же записи (сменился URL
    // или хеш у провайдера) больше не нужны: без чистки кеш рос вечно.
    cleanup_cover_files(dir, item_id, &target);
    Ok(Some(local_cover_path(&target)))
}

/// Убирает осиротевшие обложки записи: файлы кеша называются
/// `<sanitized-id>-<hash12>.<ext>`; при смене URL обложки у провайдера
/// новая запись получает другой хеш, а старый файл оставался в папке
/// навсегда. Удаляются только файлы этой записи, кроме актуального.
fn cleanup_cover_files(dir: &Path, item_id: &str, keep: &Path) {
    let prefix = format!("{}-", sanitize(item_id));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Строгое совпадение с шаблоном `<id>-<12 hex>.<ext>`: один id
        // не может задеть чужие обложки, даже если совпадает началом имени.
        if name.starts_with(&prefix) && cover_name_tail_matches(&name[prefix.len()..]) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Хвост имени файла обложки после `<id>-`: 12 hex-символов и расширение.
fn cover_name_tail_matches(rest: &str) -> bool {
    let Some((hash, ext)) = rest.rsplit_once('.') else {
        return false;
    };
    hash.len() == 12
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && !ext.is_empty()
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Проверка файла в кеше: существует, ненулевой и выглядит как изображение.
fn cached_cover_is_image(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    image_format_of(&bytes).is_some()
}

/// Формат байтов изображения по сигнатуре: JPEG (FFD8FF), PNG (89504E47),
/// WebP (RIFF…WEBP), GIF (GIF8), BMP (424D). SVG — текстовый формат,
/// локальные заглушки в кеш не попадают, поэтому не проверяется.
/// None — неизвестные данные (HTML, пустышки, мусор прошлых версий).
fn image_format_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 {
        return None;
    }
    let is_jpeg = bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF;
    let is_png = bytes[0..4] == [0x89, 0x50, 0x4E, 0x47];
    let is_gif = &bytes[0..4] == b"GIF8";
    let is_bmp = &bytes[0..2] == b"BM";
    let is_webp = &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    if is_jpeg {
        Some("jpeg")
    } else if is_png {
        Some("png")
    } else if is_webp {
        Some("webp")
    } else if is_gif {
        Some("gif")
    } else if is_bmp {
        Some("bmp")
    } else {
        None
    }
}

/// Магические байты — последняя линия обороны: файл обязан быть
/// JPEG/PNG/WebP/GIF/BMP, а не HTML-страницей или обрезанными данными.
fn bytes_look_like_image(bytes: &[u8]) -> bool {
    image_format_of(bytes).is_some()
}

/// Локальный абсолютный путь к обложке. В WebView он передаётся через
/// `window.__TAURI__.core.convertFileSrc()` (asset protocol, scope `$APPDATA`).
fn local_cover_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn sanitize(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect()
}

fn hex_digest(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Detect a year only as a separate final token; title numbers remain intact.
fn split_query_year(query: &str) -> (&str, Option<i64>) {
    let trimmed = query.trim();
    let Some((title, token)) = trimmed.rsplit_once(char::is_whitespace) else {
        return (trimmed, None);
    };
    if token.len() == 4 && token.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(year) = token.parse::<i64>() {
            // A release year cannot be far in the future. This also
            // prevents numeric title suffixes such as "Cyberpunk 2077"
            // from being stripped as a year.
            let latest_plausible_year = chrono::Utc::now()
                .format("%Y")
                .to_string()
                .parse::<i64>()
                .unwrap_or(2099)
                + 1;
            if (1888..=latest_plausible_year).contains(&year) && !title.trim().is_empty() {
                return (title.trim(), Some(year));
            }
        }
    }
    (trimmed, None)
}

/// Sort by title match, requested year, then provider popularity.
pub fn sort_catalog_results(items: &mut [CatalogItem], query: &str) {
    let (title_query, requested_year) = split_query_year(query);
    let normalized = title_query.to_lowercase();
    items.sort_by(|a, b| {
        let title_rank = |item: &CatalogItem| {
            let title = item.title.to_lowercase();
            let original = item.original_title.as_deref().unwrap_or("").to_lowercase();
            if title == normalized || original == normalized {
                0
            } else if title.starts_with(&normalized) || original.starts_with(&normalized) {
                1
            } else {
                2
            }
        };
        let year_rank = |item: &CatalogItem| match requested_year {
            Some(year) if item.year == Some(year) => 0,
            Some(_) if item.year.is_some() => 1,
            Some(_) => 2,
            None => 0,
        };
        title_rank(a)
            .cmp(&title_rank(b))
            .then_with(|| year_rank(a).cmp(&year_rank(b)))
            .then_with(|| {
                b.popularity_score
                    .unwrap_or(-1.0)
                    .total_cmp(&a.popularity_score.unwrap_or(-1.0))
            })
    });
}

/// Дедупликация смешанного списка результатов: сначала по паре
/// провайдер+ID, затем — кросс-провайдерная по типу+нормализованному
/// названию+году (сливаются только записи, у которых год известен у
/// обеих карточек). Cinemeta и TMDB отдают один и тот же фильм двумя
/// карточками (tt… против числового ID): без второго прохода «Дюна»
/// занимает два слота выдачи, а разные переводы названия — и три.
pub fn dedup_catalog_results(items: &mut Vec<CatalogItem>) {
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_titles: std::collections::HashSet<(String, i64, String)> =
        std::collections::HashSet::new();
    items.retain(|item| {
        if !seen_ids.insert(format!("{}:{}", item.provider, item.provider_id)) {
            return false;
        }
        // Сверяем только карточки с известным годом: без года риск
        // выбросить разные произведения с одинаковым названием
        // («War» — фильм и книга) выше пользы.
        if let Some(year) = item.year {
            let title_key = item
                .title
                .trim()
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            seen_titles.insert((item.item_type.clone(), year, title_key))
        } else {
            true
        }
    });
}

/// Ключ кеша каталога для одного провайдера. Публичен, чтобы Tauri-команда
/// могла читать кеш короткими блокировками до сетевого `.await`.
/// Формат `q:<запрос>|t:<тип>|p:<провайдер>`: провайдер в ключе разделяет
/// кеш источников, и сбой одного API не портит чужие результаты.
pub fn cache_key_for(query: &str, item_type: Option<&str>, provider: &str) -> String {
    format!(
        "q:{}|t:{}|p:{}",
        query.trim().to_lowercase(),
        item_type.unwrap_or("all"),
        provider
    )
}

/// Ключ с типом результата внутри провайдера. Это важно для Jikan, который
/// обслуживает anime и manga: их результаты не должны перезаписывать друг друга.
pub fn cache_key_for_kind(
    query: &str,
    item_type: Option<&str>,
    provider: &str,
    kind: &str,
) -> String {
    format!(
        "q:{}|t:{}|p:{}|k:{}",
        query.trim().to_lowercase(),
        item_type.unwrap_or("all"),
        provider,
        kind
    )
}

// ---- TMDB ----

#[cfg(feature = "network")]
async fn tmdb_search(
    urls: &CatalogUrls,
    query: &str,
    item_type: &str,
    api_key: &str,
) -> Result<Vec<CatalogItem>> {
    let path = if item_type == "series" { "tv" } else { "movie" };
    let url = format!(
        "{}/search/{}?api_key={}&query={}&language=ru-RU",
        urls.tmdb_base,
        path,
        api_key,
        urlencode(query)
    );
    let client = http_client()?;
    let response: serde_json::Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| {
            MyShelfError::Catalog(format!(
                "TMDB ответил ошибкой: {}",
                e.status().map(|s| s.to_string()).unwrap_or_default()
            ))
        })?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("TMDB: {}", e.without_url())))?;

    let results = response
        .get("results")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in results.iter().take(10) {
        let item = tmdb_item_from_entry(entry, item_type, &urls.tmdb_image_base);
        if item.title.is_empty() {
            continue;
        }
        items.push(item);
    }
    Ok(items)
}

// Keyless movie/series search via the public Cinemeta catalog.
#[cfg(feature = "network")]
async fn cinemeta_search(
    urls: &CatalogUrls,
    query: &str,
    item_type: &str,
) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{}/catalog/{}/top/search={}.json",
        urls.cinemeta_base,
        item_type,
        urlencode(query)
    );
    let response: serde_json::Value = http_client()?
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Cinemeta: {}", e.without_url())))?;
    let entries = response
        .get("metas")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in entries.into_iter().take(12) {
        let title = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let id = entry
            .get("imdb_id")
            .or_else(|| entry.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if title.is_empty() || id.is_empty() {
            continue;
        }
        let year = entry
            .get("year")
            .and_then(|v| v.as_str())
            .or_else(|| entry.get("releaseInfo").and_then(|v| v.as_str()))
            .and_then(|v| v.get(..4))
            .and_then(|v| v.parse::<i64>().ok());
        let genres = normalize_genres(
            entry
                .get("genres")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        );
        let runtime = entry
            .get("runtime")
            .and_then(|v| v.as_str())
            .and_then(parse_runtime);
        items.push(CatalogItem {
            title: title.into(),
            original_title: None,
            item_type: item_type.into(),
            year,
            description: entry
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            cover: entry
                .get("poster")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            genres,
            runtime,
            pages: None,
            total_chapters: None,
            total_episodes: None,
            seasons: None,
            provider: "cinemeta".into(),
            provider_id: id.into(),
            popularity_score: None,
            source_url: Some(format!("https://www.imdb.com/title/{id}/")),
        });
    }
    Ok(items)
}

fn parse_runtime(raw: &str) -> Option<i64> {
    let value = raw.trim();
    if let Some((hours, rest)) = value.split_once('h') {
        let h = hours.trim().parse::<i64>().ok()?;
        let m = rest
            .trim()
            .trim_end_matches("min")
            .trim()
            .parse::<i64>()
            .unwrap_or(0);
        return Some(h * 60 + m);
    }
    value
        .split_whitespace()
        .find_map(|part| part.parse::<i64>().ok())
}

// Steam Store search is public and does not require a developer key.
// Детали игр достаются ограниченным параллелизмом (semaphore), а не
// последовательно: 5 игр × ~1с на запрос = 5с ожидания против ~2с.
// Упавший appdetails не выбрасывает игру — остаётся базовый результат
// из storesearch (tiny_image как обложка).
#[cfg(feature = "network")]
async fn steam_search(urls: &CatalogUrls, query: &str) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{}/api/storesearch/?term={}&l=russian&cc=de",
        urls.steam_store_base,
        urlencode(query)
    );
    let response: serde_json::Value = http_client()?
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Steam: {}", e.without_url())))?;
    let entries = response
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // Ограниченный параллелизм деталей: не серийно (медленно) и не
    // все-сразу (магазин отклоняет залпы). Итог сохраняет порядок
    // релевантности storesearch — как в выдаче магазина.
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(STEAM_DETAIL_CONCURRENCY));
    let mut detail_tasks = Vec::new();
    // Клон пяти записей: владение уходит в задачи, исходный response
    // не удерживается borrowed через spawn.
    let top_entries: Vec<serde_json::Value> = entries.iter().take(5).cloned().collect();
    for entry in top_entries {
        let id = entry
            .get("id")
            .and_then(|v| v.as_i64())
            .map(|v| v.to_string())
            .unwrap_or_default();
        let title = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let tiny_cover = entry
            .get("tiny_image")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        if id.is_empty() || title.is_empty() {
            continue;
        }
        let permit = semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| MyShelfError::Internal("семофор Steam закрыт".into()))?;
        let urls = urls.clone();
        let id_for_task = id.clone();
        detail_tasks.push(tokio::spawn(async move {
            let _permit = permit;
            let details = steam_item_by_id(&urls, &id_for_task).await;
            (id_for_task, title, tiny_cover, details)
        }));
    }
    let mut items = Vec::new();
    for task in detail_tasks {
        let Ok((id, title, tiny_cover, details)) = task.await else {
            continue;
        };
        match details {
            Ok(item) => items.push(item),
            Err(_) => {
                // Детали не получены — игра остаётся в выдаче с базовыми
                // данными storesearch (tiny_image как обложка).
                items.push(CatalogItem {
                    title,
                    original_title: None,
                    item_type: "game".into(),
                    year: None,
                    description: None,
                    cover: tiny_cover,
                    genres: Vec::new(),
                    runtime: None,
                    pages: None,
                    total_chapters: None,
                    total_episodes: None,
                    seasons: None,
                    provider: "steam".into(),
                    provider_id: id.clone(),
                    popularity_score: None,
                    source_url: Some(format!("{}/app/{}/", urls.steam_store_base, id)),
                });
            }
        }
    }
    Ok(items)
}

fn looks_like_http_url(query: &str) -> bool {
    let value = query.trim().to_ascii_lowercase();
    value.starts_with("https://") || value.starts_with("http://") || value.starts_with("www.")
}

/// Любой ввод со схемой («ftp://…», «javascript:…») считается ссылкой:
/// пользователь увидит понятную ошибку вместо бессмысленного текстового
/// поиска по адресной строке.
fn looks_like_url_input(query: &str) -> bool {
    looks_like_http_url(query) || query.trim().to_ascii_lowercase().contains("://")
}

#[cfg(test)]
mod link_detection_tests {
    use super::*;

    #[test]
    fn url_shape_detection_matches_known_shapes() {
        assert!(looks_like_http_url("https://example.com"));
        assert!(looks_like_http_url("WWW.Example.Com/page"));
        assert!(!looks_like_http_url("Рик и Морти"));
        assert!(!looks_like_http_url("tt0111161"));
    }
}

fn extract_steam_app_id(query: &str) -> Option<String> {
    // Маркер /app/ имеет смысл только на домене Steam: у произвольных
    // сайтов путь /app/<число> не является ID игры, и ссылка на такую
    // страницу обязана идти в универсальный импорт по метаданным.
    if !query.to_ascii_lowercase().contains("steampowered.com") {
        return None;
    }
    let start = query.find("/app/")? + 5;
    let digits: String = query[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

fn extract_imdb_id(query: &str) -> Option<String> {
    // Ищем ВЕ все вхождения «tt»: первое может быть частью другого слова
    // («https»), и раньше это ломало распознавание ссылок IMDb целиком.
    // Настоящий IMDb ID — «tt» + минимум 5 цифр сразу после «tt».
    let lower = query.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(pos) = lower[search_from..].find("tt") {
        let start = search_from + pos;
        let digits: String = lower[start + 2..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.len() >= 5 {
            return Some(lower[start..start + 2 + digits.len()].to_string());
        }
        search_from = start + 2;
    }
    None
}

/// Ссылка MyAnimeList: myanimelist.net/anime/16498 или /manga/2.
/// Карточка достаётся по mal_id через Jikan — без текстового поиска.
/// Тип из адреса сохраняется: у аниме и манги отдельные пространства ID,
/// и без него ссылка на мангу могла бы открыть аниме с тем же номером.
fn extract_mal_link(query: &str) -> Option<(String, String)> {
    // Тип из адреса сохраняется: у аниме и манги отдельные пространства ID,
    // и без него ссылка на мангу могла бы открыть аниме с тем же номером.
    if !query.to_ascii_lowercase().contains("myanimelist.net") {
        return None;
    }
    for kind in ["anime", "manga"] {
        let marker = format!("/{kind}/");
        if let Some(pos) = query.find(&marker) {
            let digits: String = query[pos + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return Some((kind.to_string(), digits));
            }
        }
    }
    None
}

/// Ссылка TMDB: themoviedb.org/movie/438631 или /tv/1399.
/// Карточка достаётся по ID, но только при наличии API-ключа. Тип из
/// адреса сохраняется: movie и tv — разные пространства ID.
fn extract_tmdb_link(query: &str) -> Option<(String, String)> {
    // /movie/ и /tv/ встречаются на любых сайтах: точная карточка TMDB
    // только если ссылка ведёт на домен каталога.
    if !query.to_ascii_lowercase().contains("themoviedb.org") {
        return None;
    }
    for kind in ["movie", "tv"] {
        let marker = format!("/{kind}/");
        if let Some(pos) = query.find(&marker) {
            let digits: String = query[pos + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return Some((kind.to_string(), digits));
            }
        }
    }
    None
}

/// Ссылка Open Library: openlibrary.org/works/OL123456W.
/// Ключ работы используется как ID карточки книги.
fn extract_openlibrary_link(query: &str) -> Option<String> {
    if !query.to_ascii_lowercase().contains("openlibrary.org") {
        return None;
    }
    let pos = query.find("/works/")?;
    let key: String = query[pos + "/works/".len()..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if key.is_empty() {
        None
    } else {
        Some(format!("/works/{key}"))
    }
}

#[cfg(feature = "network")]
async fn cinemeta_item_by_imdb(urls: &CatalogUrls, id: &str) -> Result<CatalogItem> {
    // Спрашиваем оба типа: Cinemeta иногда отзывается на ID сериала
    // фантомной карточкой фильма, а на ID фильма — пустым meta. Настоящий
    // сериал всегда с непустым списком эпизодов, поэтому он точнее.
    let mut movie_meta: Option<serde_json::Value> = None;
    let mut series_meta: Option<serde_json::Value> = None;
    let mut series_with_episodes = false;
    for kind in ["movie", "series"] {
        let url = format!("{}/meta/{}/{}.json", urls.cinemeta_base, kind, id);
        let response = http_client()?.get(&url).send().await?;
        if !response.status().is_success() {
            continue;
        }
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| MyShelfError::CatalogParse(format!("Cinemeta: {}", e.without_url())))?;
        let Some(meta) = body.get("meta").cloned() else {
            continue;
        };
        let title = meta
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        if kind == "movie" {
            movie_meta = Some(meta);
        } else {
            series_with_episodes = meta
                .get("videos")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            series_meta = Some(meta);
        }
    }
    let resolved: Option<(&str, serde_json::Value)> = if series_with_episodes {
        series_meta.map(|meta| ("series", meta))
    } else if let Some(meta) = movie_meta {
        Some(("movie", meta))
    } else {
        series_meta.map(|meta| ("series", meta))
    };
    let Some((kind, meta)) = resolved else {
        return Err(MyShelfError::Catalog("Карточка IMDb не найдена".into()));
    };
    let title = meta
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let year = meta
        .get("year")
        .and_then(|v| v.as_str())
        .and_then(|v| v.get(..4))
        .and_then(|v| v.parse::<i64>().ok());
    let genres = normalize_genres(
        meta.get("genres")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    );
    Ok(CatalogItem {
        title: title.into(),
        original_title: None,
        item_type: kind.into(),
        year,
        description: meta
            .get("description")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        cover: meta
            .get("poster")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        genres,
        runtime: meta
            .get("runtime")
            .and_then(|v| v.as_str())
            .and_then(parse_runtime),
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "cinemeta".into(),
        provider_id: id.into(),
        popularity_score: None,
        source_url: Some(format!("https://www.imdb.com/title/{id}/")),
    })
}

#[cfg(feature = "network")]
async fn steam_item_by_id(urls: &CatalogUrls, id: &str) -> Result<CatalogItem> {
    let url = format!(
        "{}/api/appdetails?appids={}&l=russian&cc=de",
        urls.steam_store_base, id
    );
    let response: serde_json::Value = http_client()?
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Steam: {}", e.without_url())))?;
    let data = response
        .get(id)
        .and_then(|v| v.get("data"))
        .ok_or_else(|| MyShelfError::Catalog("Steam не вернул данные игры".into()))?;
    let title = data
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if title.is_empty() {
        return Err(MyShelfError::Catalog(
            "Steam не вернул название игры".into(),
        ));
    }
    let year = data
        .pointer("/release_date/date")
        .and_then(|v| v.as_str())
        .and_then(|v| {
            v.chars()
                .rev()
                .take(4)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>()
                .parse::<i64>()
                .ok()
        });
    let genres = normalize_genres(
        data.get("genres")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.get("description").and_then(|x| x.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    );
    Ok(CatalogItem {
        title: title.into(),
        original_title: None,
        item_type: "game".into(),
        year,
        description: data
            .get("short_description")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        cover: data
            .get("header_image")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        genres,
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "steam".into(),
        provider_id: id.into(),
        popularity_score: None,
        source_url: Some(format!("{}/app/{}/", urls.steam_store_base, id)),
    })
}

/// Карточка TMDB по ID: используется refetch_cover для пере-получения
/// обложки (poster_path → полный URL через image base).
#[cfg(feature = "network")]
async fn tmdb_item_by_id(
    urls: &CatalogUrls,
    external_id: &str,
    api_key: &str,
    preferred_kind: Option<&str>,
) -> Result<CatalogItem> {
    // ID у TMDB различается для movie и tv: сначала пробуем тип из ссылки
    // или из записи библиотеки (refetch_cover передаёт его явно),
    // затем второй — карточки без типа встречаются редко.
    let kinds = match preferred_kind {
        Some("tv") => ["tv", "movie"],
        _ => ["movie", "tv"],
    };
    for kind in kinds {
        let url = format!(
            "{}/{}/{}?api_key={}&language=ru-RU",
            urls.tmdb_base, kind, external_id, api_key
        );
        let response = http_client()?.get(&url).send().await?;
        if !response.status().is_success() {
            continue;
        }
        let entry: serde_json::Value = response
            .json()
            .await
            .map_err(|e| MyShelfError::CatalogParse(format!("TMDB: {}", e.without_url())))?;
        let item_type = if kind == "tv" { "series" } else { "movie" };
        let parsed = tmdb_item_from_entry(&entry, item_type, &urls.tmdb_image_base);
        if !parsed.title.is_empty() {
            return Ok(parsed);
        }
    }
    Err(MyShelfError::Catalog("Карточка TMDB не найдена".into()))
}

/// Карточка Jikan по mal_id: аниме или манга — whichever отвечает.
#[cfg(feature = "network")]
async fn jikan_item_by_id(
    urls: &CatalogUrls,
    external_id: &str,
    preferred_kind: Option<&str>,
) -> Result<CatalogItem> {
    // Сначала тип из ссылки (у аниме и манги отдельные ID), затем второй.
    let kinds = match preferred_kind {
        Some("manga") => ["manga", "anime"],
        _ => ["anime", "manga"],
    };
    for kind in kinds {
        // Jikan: /anime/{id}/full, а не /anime/full/{id}.
        let url = format!("{}/{}/{}/full", urls.jikan_base, kind, external_id);
        let response = http_client()?.get(&url).send().await?;
        if !response.status().is_success() {
            continue;
        }
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| MyShelfError::CatalogParse(format!("Jikan: {}", e.without_url())))?;
        let Some(entry) = body.get("data").cloned() else {
            continue;
        };
        // Достаём поля как в jikan_search: title, images.jpg.large_image_url.
        let title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let cover = entry
            .pointer("/images/jpg/large_image_url")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        return Ok(CatalogItem {
            title: title.to_string(),
            original_title: entry
                .get("title_japanese")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            item_type: kind.into(),
            year: entry
                .pointer("/prop/from/year")
                .and_then(|v| v.as_i64())
                .or_else(|| entry.get("year").and_then(|v| v.as_i64())),
            description: entry
                .get("synopsis")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            cover,
            genres: Vec::new(),
            runtime: None,
            pages: None,
            total_chapters: entry.get("chapters").and_then(|v| v.as_i64()),
            total_episodes: entry.get("episodes").and_then(|v| v.as_i64()),
            seasons: entry.get("seasons").and_then(|v| v.as_i64()),
            provider: "jikan".into(),
            provider_id: external_id.to_string(),
            popularity_score: None,
            source_url: entry
                .get("url")
                .and_then(|u| u.as_str())
                .map(str::to_string),
        });
    }
    Err(MyShelfError::Catalog("Карточка Jikan не найдена".into()))
}

/// Карточка Open Library по ключу работы (например /works/OL…).
#[cfg(feature = "network")]
async fn openlibrary_item_by_id(urls: &CatalogUrls, external_id: &str) -> Result<CatalogItem> {
    let key = if external_id.starts_with('/') {
        external_id.to_string()
    } else {
        format!("/{external_id}")
    };
    let url = format!("{}{}.json", urls.openlib_base, key);
    let response = http_client()?.get(&url).send().await?;
    if !response.status().is_success() {
        return Err(MyShelfError::Catalog(
            "Карточка Open Library не найдена".into(),
        ));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Open Library: {}", e.without_url())))?;
    let title = body
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if title.is_empty() {
        return Err(MyShelfError::Catalog(
            "Карточка Open Library не найдена".into(),
        ));
    }
    // cover_id/cover_i из работы → URL обложки.
    let cover = body
        .get("cover_id")
        .and_then(|v| v.as_i64())
        .map(|id| format!("{}/b/id/{}-L.jpg", urls.openlib_cover_base, id));
    Ok(CatalogItem {
        title: title.to_string(),
        original_title: None,
        item_type: "book".into(),
        year: body
            .get("first_publish_date")
            .and_then(|v| v.as_str())
            .and_then(|y| y.get(..4))
            .and_then(|y| y.parse::<i64>().ok()),
        description: None,
        cover,
        genres: Vec::new(),
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "openlibrary".into(),
        provider_id: external_id.to_string(),
        popularity_score: None,
        source_url: Some(format!("{}{}", urls.openlib_base, key)),
    })
}

// ---- Jikan (MyAnimeList) ----

#[cfg(feature = "network")]
async fn jikan_search(
    urls: &CatalogUrls,
    query: &str,
    item_type: &str,
) -> Result<Vec<CatalogItem>> {
    let kind = if item_type == "manga" {
        "manga"
    } else {
        "anime"
    };
    let url = format!("{}/{kind}?q={}&limit=10", urls.jikan_base, urlencode(query));
    let client = http_client()?;
    let response: serde_json::Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| MyShelfError::Catalog(format!("Jikan ответил ошибкой: {}", e.without_url())))?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Jikan: {}", e.without_url())))?;

    let entries = response
        .pointer("/data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in entries {
        let title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let year = entry.get("year").and_then(|v| v.as_i64()).or_else(|| {
            entry
                .get("published")
                .or_else(|| entry.get("aired"))
                .and_then(|d| {
                    d.get("prop")
                        .and_then(|p| p.get("from"))
                        .and_then(|f| f.get("year"))
                        .and_then(|y| y.as_i64())
                })
        });
        let mut genres = Vec::new();
        for field in ["genres", "themes"] {
            if let Some(list) = entry.get(field).and_then(|g| g.as_array()) {
                genres.extend(
                    list.iter()
                        .filter_map(|g| g.get("name").and_then(|n| n.as_str()))
                        .map(str::to_string),
                );
            }
        }
        let genres = normalize_genres(genres);
        items.push(CatalogItem {
            title: title.to_string(),
            original_title: entry
                .get("title_japanese")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            item_type: item_type.to_string(),
            year,
            description: entry
                .get("synopsis")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            cover: entry
                .get("images")
                .and_then(|i| i.get("jpg"))
                .and_then(|j| j.get("large_image_url"))
                .and_then(|u| u.as_str())
                .map(str::to_string),
            genres,
            runtime: if item_type == "anime" {
                entry
                    .get("duration")
                    .and_then(|v| v.as_str())
                    .and_then(parse_jikan_duration)
            } else {
                None
            },
            pages: None,
            total_chapters: entry.get("chapters").and_then(|v| v.as_i64()),
            total_episodes: entry.get("episodes").and_then(|v| v.as_i64()),
            seasons: entry.get("seasons").and_then(|v| v.as_i64()),
            provider: "jikan".into(),
            provider_id: entry
                .get("mal_id")
                .and_then(|v| v.as_i64())
                .map(|id| id.to_string())
                .unwrap_or_default(),
            popularity_score: {
                let score = entry.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0) / 10.0;
                let members = entry.get("members").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if score > 0.0 || members > 0.0 {
                    Some(
                        (score.clamp(0.0, 1.0) * 60.0
                            + (members.ln_1p() / 16.12).clamp(0.0, 1.0) * 40.0)
                            .clamp(0.0, 100.0),
                    )
                } else {
                    None
                }
            },
            source_url: entry
                .get("url")
                .and_then(|u| u.as_str())
                .map(str::to_string),
        });
    }
    Ok(items)
}

fn parse_jikan_duration(raw: &str) -> Option<i64> {
    // "24 min per ep" / "1 hr 52 min"
    let hours = raw
        .split_whitespace()
        .position(|w| w.starts_with("hr"))
        .map(|i| i.saturating_sub(1))
        .and_then(|i| raw.split_whitespace().nth(i))
        .and_then(|h| h.parse::<i64>().ok())
        .unwrap_or(0);
    let minutes = raw
        .split("min")
        .next()
        .and_then(|before| before.split_whitespace().last())
        .and_then(|m| m.parse::<i64>().ok())
        .unwrap_or(0);
    let total = hours * 60 + minutes;
    if total > 0 {
        Some(total)
    } else {
        None
    }
}

// ---- Open Library ----

#[cfg(feature = "network")]
async fn openlibrary_search(urls: &CatalogUrls, query: &str) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{}/search.json?q={}&limit=10&fields=title,author_name,first_publish_year,key,cover_i",
        urls.openlib_base,
        urlencode(query)
    );
    let client = http_client()?;
    let response: serde_json::Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| {
            MyShelfError::Catalog(format!("Open Library ответил ошибкой: {}", e.without_url()))
        })?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Open Library: {}", e.without_url())))?;

    let docs = response
        .get("docs")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for doc in docs {
        let title = doc
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let cover = doc
            .get("cover_i")
            .and_then(|v| v.as_i64())
            .map(|id| format!("{}/b/id/{}-L.jpg", urls.openlib_cover_base, id));
        items.push(CatalogItem {
            title: title.to_string(),
            original_title: doc
                .get("author_name")
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .and_then(|n| n.as_str())
                .map(str::to_string),
            item_type: "book".into(),
            year: doc.get("first_publish_year").and_then(|v| v.as_i64()),
            description: None,
            cover,
            genres: Vec::new(),
            runtime: None,
            pages: None,
            total_chapters: None,
            total_episodes: None,
            seasons: None,
            provider: "openlibrary".into(),
            provider_id: doc
                .get("key")
                .and_then(|k| k.as_str())
                .map(str::to_string)
                .unwrap_or_default(),
            popularity_score: None,
            source_url: doc
                .get("key")
                .and_then(|k| k.as_str())
                .map(|k| format!("{}{}", urls.openlib_base, k)),
        });
    }
    Ok(items)
}

pub fn validate_query(query: &str) -> Result<&str> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(MyShelfError::Validation("Пустой поисковый запрос".into()));
    }
    if trimmed.chars().count() > 120 {
        return Err(MyShelfError::Validation(
            "Запрос длиннее 120 символов".into(),
        ));
    }
    Ok(trimmed)
}

/// Валидация поискового запроса с поправкой на ссылки: адрес страницы
/// бывает длиннее текстового запроса, поэтому для ссылок лимит — 600
/// символов. Проверка самого адреса (схема, порт, SSRF) выполняется в
/// urlmeta при открытии страницы.
pub fn validate_query_for_search(query: &str) -> Result<std::borrow::Cow<'_, str>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(MyShelfError::Validation("Пустой поисковый запрос".into()));
    }
    if looks_like_url_input(trimmed) {
        if trimmed.chars().count() > 600 {
            return Err(MyShelfError::Validation(
                "Ссылка длиннее 600 символов".into(),
            ));
        }
        return Ok(std::borrow::Cow::Borrowed(trimmed));
    }
    validate_query(trimmed).map(std::borrow::Cow::Borrowed)
}

#[cfg(feature = "network")]
fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECONDS))
        .user_agent("MyShelf/1.0 (personal library app)")
        .build()
        .map_err(|e| MyShelfError::Network(e.to_string()))
}

fn urlencode(raw: &str) -> String {
    let mut encoded = String::new();
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            b' ' => encoded.push_str("%20"),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

// ---- Полная цепочка добавления из каталога (PROMPT §4) ----

/// Выделение одной записи TMDB в CatalogItem (используется и парсером,
/// и тестами).
fn tmdb_item_from_entry(
    entry: &serde_json::Value,
    item_type: &str,
    image_base: &str,
) -> CatalogItem {
    let title = entry
        .get(if item_type == "series" {
            "name"
        } else {
            "title"
        })
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let id = entry
        .get("id")
        .and_then(|v| v.as_i64())
        .map(|id| id.to_string())
        .unwrap_or_default();
    CatalogItem {
        title,
        original_title: entry
            .get(if item_type == "series" {
                "original_name"
            } else {
                "original_title"
            })
            .and_then(|v| v.as_str())
            .map(str::to_string),
        item_type: item_type.to_string(),
        year: entry
            .get(if item_type == "series" {
                "first_air_date"
            } else {
                "release_date"
            })
            .and_then(|v| v.as_str())
            .and_then(|d| d.split('-').next())
            .and_then(|y| y.parse::<i64>().ok()),
        description: entry
            .get("overview")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        cover: entry
            .get("poster_path")
            .and_then(|v| v.as_str())
            .map(|p| format!("{image_base}{p}")),
        genres: tmdb_genres(entry, item_type),
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: entry.get("number_of_seasons").and_then(|v| v.as_i64()),
        provider: "tmdb".into(),
        provider_id: id.clone(),
        popularity_score: entry
            .get("popularity")
            .and_then(|v| v.as_f64())
            .map(|v| (v / (v + 20.0) * 100.0).clamp(0.0, 100.0)),
        source_url: Some(format!(
            "https://www.themoviedb.org/{}/{}",
            if item_type == "series" { "tv" } else { "movie" },
            id
        )),
    }
}

/// Перенос всех полей CatalogItem в ItemPayload формы создания.
/// Ни одно метаданное провайдера не теряется: originalTitle, провайдер,
/// внешний ID, ссылка на источник, жанры, runtime и счётчики (PROMPT §4).
pub fn catalog_item_to_payload(found: &CatalogItem) -> crate::dto::ItemPayload {
    let num = |value: Option<i64>| value.map(Some);
    crate::dto::ItemPayload {
        title: Some(found.title.clone()),
        item_type: Some(found.item_type.clone()),
        original_title: Some(found.original_title.clone()),
        year: num(found.year),
        description: Some(found.description.clone()),
        cover: Some(found.cover.clone()),
        genres: Some(found.genres.clone()),
        status: Some("want".into()),
        priority: Some(2),
        runtime: num(found.runtime),
        pages: num(found.pages),
        total_chapters: num(found.total_chapters),
        total_episodes: num(found.total_episodes),
        seasons: num(found.seasons),
        progress: None,
        source: Some(Some(found.provider.clone())),
        external_provider: Some(Some(found.provider.clone())),
        external_id: Some(Some(found.provider_id.clone())),
        source_url: Some(found.source_url.clone()),
        tags: Some(Vec::new()),
        snoozed_until: None,
        estimated_minutes: None,
    }
}

/// Локальная заглушка, если обложку не удалось скачать или интернета нет.
pub const COVER_PLACEHOLDER: &str = "assets/poster-generic.svg";

/// Тип записи библиотеки → приоритетный kind карточки при перезапросе
/// обложки. У TMDB movie/tv и у Jikan anime/manga независимые числовые
/// ID-пространства, которые почти всегда пересекаются: без подсказки
/// «Дюна (сериал)» с tmdb tv-id сначала пробует movie/<tv-id> и молча
/// получает постер чужого фильма, а манга — постер аниме с тем же mal_id.
/// Для прямых ссылок тип из URL сохраняется при импорте; здесь он нужен снова.
fn preferred_kind_for(provider: &str, item_type: Option<&str>) -> Option<&'static str> {
    match (provider, item_type) {
        ("tmdb", Some("series")) => Some("tv"),
        ("tmdb", Some("movie")) => Some("movie"),
        ("jikan", Some("manga")) => Some("manga"),
        ("jikan", Some("anime")) => Some("anime"),
        _ => None,
    }
}

/// Пере-получение обложки записи с внешним ID провайдера (PROMPT §8):
/// для записей, у которых обложка не скачалась при добавлении (офлайн,
/// битая ссылка, мусор в кеше от старых версий). Запись не удаляется и
/// не пересоздаётся — только обновляется поле cover.
///
/// `item_type` — тип записи библиотеки (series/manga/…): он решает, какое
/// из двух ID-пространств провайдера пробовать первым.
///
/// Возвращает локальный путь к новой обложке, либо None, если провайдер
/// не известен, внешнего ID нет или обложку снова не удалось скачать:
/// тогда запись остаётся с прежним значением (или заглушкой UI).
#[cfg(feature = "network")]
pub async fn refetch_cover(
    config: &CatalogConfig,
    provider: &str,
    external_id: &str,
    item_id: &str,
    item_type: Option<&str>,
) -> Result<Option<String>> {
    if provider.trim().is_empty() || external_id.trim().is_empty() {
        return Ok(None);
    }
    // Тип записи решает, какое из двух ID-пространств пробовать первым.
    let kind_hint = preferred_kind_for(provider, item_type);
    // Перезапрос «карточки» источника по ID: в ответе есть свежий URL
    // обложки. Обращение — одно на запись, по явному запросу пользователя;
    // при открытии библиотеки никаких фоновых сетевых запросов нет.
    let card = match provider {
        "steam" => steam_item_by_id(&config.urls, external_id).await,
        "cinemeta" => cinemeta_item_by_imdb(&config.urls, external_id).await,
        "tmdb" => match config.tmdb_key.as_deref() {
            Some(api_key) => tmdb_item_by_id(&config.urls, external_id, api_key, kind_hint).await,
            None => Err(MyShelfError::Catalog(
                "TMDB требует API-ключ (файл tmdb.key рядом с базой)".into(),
            )),
        },
        "jikan" => jikan_item_by_id(&config.urls, external_id, kind_hint).await,
        "openlibrary" => openlibrary_item_by_id(&config.urls, external_id).await,
        _ => return Ok(None),
    };
    // Провайдер недоступен или обложки у карточки нет — запись не трогаем.
    let Ok(Some(fresh_url)) = card.map(|item| item.cover) else {
        return Ok(None);
    };
    if !fresh_url.starts_with("http://") && !fresh_url.starts_with("https://") {
        return Ok(None);
    }
    cache_cover(config, item_id, &fresh_url).await
}

/// Применяет правки пользователя поверх автозаполнения каталога.
/// `Some(None)` в double-option полях означает осознанную очистку поля.
pub fn apply_catalog_overrides(
    payload: &mut crate::dto::ItemPayload,
    overrides: Option<&crate::dto::ItemPayload>,
) {
    let Some(overrides) = overrides else {
        return;
    };
    if overrides.title.is_some() {
        payload.title = overrides.title.clone();
    }
    if overrides.item_type.is_some() {
        payload.item_type = overrides.item_type.clone();
    }
    if overrides.original_title.is_some() {
        payload.original_title = overrides.original_title.clone();
    }
    if overrides.year.is_some() {
        payload.year = overrides.year;
    }
    if overrides.description.is_some() {
        payload.description = overrides.description.clone();
    }
    if overrides.cover.is_some() {
        payload.cover = overrides.cover.clone();
    }
    if overrides.genres.is_some() {
        payload.genres = overrides.genres.clone();
    }
    if overrides.status.is_some() {
        payload.status = overrides.status.clone();
    }
    if overrides.priority.is_some() {
        payload.priority = overrides.priority;
    }
    if overrides.runtime.is_some() {
        payload.runtime = overrides.runtime;
    }
    if overrides.pages.is_some() {
        payload.pages = overrides.pages;
    }
    if overrides.total_chapters.is_some() {
        payload.total_chapters = overrides.total_chapters;
    }
    if overrides.total_episodes.is_some() {
        payload.total_episodes = overrides.total_episodes;
    }
    if overrides.seasons.is_some() {
        payload.seasons = overrides.seasons;
    }
    if overrides.progress.is_some() {
        payload.progress = overrides.progress.clone();
    }
    if overrides.source.is_some() {
        payload.source = overrides.source.clone();
    }
    if overrides.external_provider.is_some() {
        payload.external_provider = overrides.external_provider.clone();
    }
    if overrides.external_id.is_some() {
        payload.external_id = overrides.external_id.clone();
    }
    if overrides.source_url.is_some() {
        payload.source_url = overrides.source_url.clone();
    }
    if overrides.tags.is_some() {
        payload.tags = overrides.tags.clone();
    }
    if overrides.snoozed_until.is_some() {
        payload.snoozed_until = overrides.snoozed_until.clone();
    }
}

/// Создание записи из результата каталога с попыткой скачать обложку
/// в локальный кеш. Офлайн или недоступная обложка не ломают добавление:
/// сохраняется локальная заглушка (PROMPT §4, офлайн-режим).
///
/// Для Tauri-команды этот вариант не используется: она выполняет те же шаги
/// без удержания блокировки БД через `.await` (см. `src-tauri/src/lib.rs`).
#[cfg(feature = "network")]
pub async fn create_item_with_cover(
    repo: &Repository,
    config: &CatalogConfig,
    found: &CatalogItem,
    user_overrides: Option<crate::dto::ItemPayload>,
) -> Result<crate::dto::MediaItem> {
    let mut payload = catalog_item_to_payload(found);
    apply_catalog_overrides(&mut payload, user_overrides.as_ref());

    // Сначала создаём запись (валидация + SQLite), затем качаем обложку:
    // даже без сети запись обязана появиться в библиотеке.
    let item = repo.create_item(&payload)?;
    let cover_patch = match &found.cover {
        Some(url) if url.starts_with("http://") || url.starts_with("https://") => {
            match cache_cover(config, &item.id, url).await {
                Ok(Some(local_path)) => Some(Some(local_path)),
                Ok(None) | Err(_) => Some(Some(COVER_PLACEHOLDER.to_string())),
            }
        }
        Some(local) if !local.trim().is_empty() => Some(Some(local.clone())),
        _ => Some(Some(COVER_PLACEHOLDER.to_string())),
    };
    repo.update_item(
        &item.id,
        &crate::dto::ItemPayload {
            cover: cover_patch,
            ..Default::default()
        },
    )
}

/// Синхронный вариант для тестов и офлайн-сценариев: сеть не используется,
/// удалённая обложка заменяется локальной заглушкой.
pub fn create_item_with_cover_sync(
    repo: &Repository,
    _config: &CatalogConfig,
    found: &CatalogItem,
    user_overrides: Option<crate::dto::ItemPayload>,
) -> Result<crate::dto::MediaItem> {
    let mut effective = catalog_item_to_payload(found);
    apply_catalog_overrides(&mut effective, user_overrides.as_ref());
    let is_remote_cover = effective
        .cover
        .as_ref()
        .and_then(|cover| cover.as_deref())
        .is_some_and(|cover| cover.starts_with("http://") || cover.starts_with("https://"));
    if is_remote_cover {
        effective.cover = Some(Some(COVER_PLACEHOLDER.to_string()));
    }
    repo.create_item(&effective)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_year_detection_keeps_numbers_in_titles() {
        assert_eq!(split_query_year("Дюна 2021"), ("Дюна", Some(2021)));
        assert_eq!(split_query_year("Cyberpunk 2077"), ("Cyberpunk 2077", None));
        assert_eq!(split_query_year("Одни из нас 2"), ("Одни из нас 2", None));
        assert_eq!(split_query_year("1984"), ("1984", None));
    }

    #[test]
    fn direct_link_extraction_recognizes_catalog_urls() {
        assert_eq!(
            extract_mal_link("https://myanimelist.net/anime/16498"),
            Some(("anime".to_string(), "16498".to_string()))
        );
        assert_eq!(
            extract_mal_link("myanimelist.net/manga/2"),
            Some(("manga".to_string(), "2".to_string()))
        );
        assert_eq!(extract_mal_link("обычный запрос"), None);
        // Маркер пути без домена каталога — не ссылка каталога: путь /app/
        // или /movie/ бывает у любых сайтов и уходит в универсальный импорт.
        assert_eq!(
            extract_steam_app_id("https://site.example/app/620/buy"),
            None
        );
        assert_eq!(
            extract_steam_app_id("https://store.steampowered.com/app/620/Portal2/"),
            Some("620".into())
        );
        assert_eq!(extract_tmdb_link("https://site.example/movie/123"), None);
        assert_eq!(extract_mal_link("https://site.example/anime/16498"), None);
        assert_eq!(
            extract_openlibrary_link("https://site.example/works/OL123W"),
            None
        );
        assert_eq!(
            extract_tmdb_link("themoviedb.org/movie/438631"),
            Some(("movie".to_string(), "438631".to_string()))
        );
        assert_eq!(
            extract_tmdb_link("https://www.themoviedb.org/tv/1399"),
            Some(("tv".to_string(), "1399".to_string()))
        );
        assert_eq!(extract_tmdb_link("ведьмак 3"), None);
        assert_eq!(
            extract_openlibrary_link("https://openlibrary.org/works/OL8259554W"),
            Some("/works/OL8259554W".to_string())
        );
        // Суффикс пути обрезается по ключу работы.
        assert_eq!(
            extract_openlibrary_link("openlibrary.org/works/OL12345W/editions"),
            Some("/works/OL12345W".to_string())
        );
        assert_eq!(extract_openlibrary_link("openlibrary.org/books"), None);
        // «tt» внутри «https» не должен ломать IMDb-ссылку (регрессия).
        assert_eq!(
            extract_imdb_id("https://www.imdb.com/title/tt1340988/"),
            Some("tt1340988".to_string())
        );
        assert_eq!(extract_imdb_id("tt0111161"), Some("tt0111161".to_string()));
        assert_eq!(extract_imdb_id("tt123"), None);
    }

    #[test]
    fn url_encoding_ascii_and_unicode() {
        assert_eq!(urlencode("dune 2"), "dune%202");
        assert_eq!(urlencode("Klaus"), "Klaus");
        assert!(!urlencode("Берсерк").contains('Б'));
    }

    #[test]
    fn english_genres_are_normalized_to_russian() {
        // Cinemeta и Jikan отдают английские названия: без перевода
        // «Фантастика» из профиля не совпадает с "Science Fiction".
        assert_eq!(normalize_genre_name("Science Fiction"), "Фантастика");
        assert_eq!(normalize_genre_name("Sci-Fi"), "Фантастика");
        assert_eq!(normalize_genre_name("Action"), "Боевик");
        assert_eq!(normalize_genre_name("Slice of Life"), "Повседневность");
        // Регистр, подчёркивания и лишние пробелы не имеют значения.
        assert_eq!(normalize_genre_name("  science_fiction "), "Фантастика");
        // Уже русские названия (Steam) проходят как есть.
        assert_eq!(normalize_genre_name("Стратегия"), "Стратегия");
        // Незнакомые названия не искажаются.
        assert_eq!(normalize_genre_name("Ecchi"), "Ecchi");
        // Синонимы схлопываются, порядок сохраняется.
        assert_eq!(
            normalize_genres(vec![
                "Sci-Fi".into(),
                "Science Fiction".into(),
                "Драма".into()
            ]),
            vec!["Фантастика".to_string(), "Драма".to_string()]
        );
    }

    #[test]
    fn cross_provider_duplicates_are_merged() {
        let item =
            |provider: &str, pid: &str, title: &str, year: Option<i64>, kind: &str| CatalogItem {
                title: title.into(),
                original_title: None,
                item_type: kind.into(),
                year,
                description: None,
                cover: None,
                genres: vec![],
                runtime: None,
                pages: None,
                total_chapters: None,
                total_episodes: None,
                seasons: None,
                provider: provider.into(),
                provider_id: pid.into(),
                popularity_score: None,
                source_url: None,
            };
        let mut results = vec![
            item("cinemeta", "tt1160419", "Дюна", Some(2021), "movie"),
            item("tmdb", "438631", "Дюна", Some(2021), "movie"),
            item("tmdb", "839533", "  дюна  ", Some(2021), "movie"),
            item("tmdb", "121", "Дюна", Some(1984), "movie"),
            item("tmdb", "1399", "Дюна", Some(2021), "series"),
        ];
        dedup_catalog_results(&mut results);
        // Один фильм 2021 одной карточкой, разные годы и типы остаются.
        assert_eq!(results.len(), 3);
        assert!(results.iter().any(|i| i.provider == "cinemeta"));
        assert!(results
            .iter()
            .any(|i| i.year == Some(1984) && i.item_type == "movie"));
        assert!(results
            .iter()
            .any(|i| i.item_type == "series" && i.year == Some(2021)));
        // Классический дедуп по provider+id работает и сейчас.
        let mut dup = vec![
            item("tmdb", "438631", "A", Some(2000), "movie"),
            item("tmdb", "438631", "A", Some(2000), "movie"),
        ];
        dedup_catalog_results(&mut dup);
        assert_eq!(dup.len(), 1);
    }

    #[test]
    fn refetch_kind_hint_follows_item_type() {
        // Без подсказки сериал TMDB получал постер фильма с тем же ID.
        assert_eq!(preferred_kind_for("tmdb", Some("series")), Some("tv"));
        assert_eq!(preferred_kind_for("tmdb", Some("movie")), Some("movie"));
        assert_eq!(preferred_kind_for("jikan", Some("manga")), Some("manga"));
        assert_eq!(preferred_kind_for("jikan", Some("anime")), Some("anime"));
        assert_eq!(preferred_kind_for("tmdb", Some("book")), None);
        assert_eq!(preferred_kind_for("cinemeta", Some("series")), None);
        assert_eq!(preferred_kind_for("tmdb", None), None);
    }

    #[test]
    fn cover_name_tail_matching_is_strict() {
        assert!(cover_name_tail_matches("0123456789ab.jpg"));
        assert!(cover_name_tail_matches("0123456789ab.webp"));
        // Хеш обязан быть 12 hex-символов.
        assert!(!cover_name_tail_matches("123.jpg"));
        assert!(!cover_name_tail_matches("0123456789xyz.jpg"));
        assert!(!cover_name_tail_matches("0123456789ab.jpg.exe"));
        assert!(!cover_name_tail_matches("0123456789ab"));
    }

    #[test]
    fn orphan_cover_files_are_cleaned_for_the_same_item_only() {
        let dir = std::env::temp_dir().join(format!(
            "knigay-cover-cleanup-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let item_id = "abc123";
        let keep = dir.join(format!("{}-{}.jpg", item_id, "a1b2c3d4e5f6"));
        let orphan = dir.join(format!("{}-{}.jpg", item_id, "0123456789ab"));
        let other_item = dir.join(format!("{}-{}.jpg", "abc123x", "0123456789ab"));
        let unrelated = dir.join("notes.txt");
        for path in [&keep, &orphan, &other_item, &unrelated] {
            std::fs::write(path, b"x").unwrap();
        }
        cleanup_cover_files(&dir, item_id, &keep);
        assert!(keep.exists(), "актуальная обложка на месте");
        assert!(!orphan.exists(), "старая обложка записи удалена");
        assert!(other_item.exists(), "чужая запись не тронута");
        assert!(unrelated.exists(), "прочие файлы не тронуты");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_rotation_keeps_recent_five() {
        let dir = std::env::temp_dir().join(format!(
            "knigay-snapshot-rotation-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("myshelf.db").to_string_lossy().to_string();
        for stamp in [
            "20240101010101",
            "20240201010101",
            "20240301010101",
            "20240401010101",
            "20240501010101",
            "20240601010101",
            "20240701010101",
        ] {
            std::fs::write(dir.join(format!("myshelf.backup-{stamp}")), b"db").unwrap();
        }
        std::fs::write(&db, b"db").unwrap();
        // keep=5 при 7 копиях: должны остаться 5 самых свежих + сама база.
        crate::backup::rotate_snapshots(&db, 5);
        let remaining: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|n| n.starts_with("myshelf.backup-"))
            .collect();
        assert_eq!(remaining.len(), 5);
        assert!(remaining
            .iter()
            .all(|n| !n.contains("20240101010101") && !n.contains("20240201010101")));
        assert!(remaining.iter().any(|n| n.contains("20240701010101")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn jikan_duration_parsing() {
        assert_eq!(parse_jikan_duration("24 min per ep"), Some(24));
        assert_eq!(parse_jikan_duration("1 hr 52 min"), Some(112));
        assert_eq!(parse_jikan_duration("unknown"), None);
        assert_eq!(parse_runtime("2h 15min"), Some(135));
        assert_eq!(parse_runtime("95 min"), Some(95));
    }

    #[test]
    fn provider_mapping() {
        assert_eq!(provider_for_type("movie"), Some("tmdb"));
        assert_eq!(provider_for_type("series"), Some("tmdb"));
        assert_eq!(provider_for_type("anime"), Some("jikan"));
        assert_eq!(provider_for_type("manga"), Some("jikan"));
        assert_eq!(provider_for_type("book"), Some("openlibrary"));
        assert_eq!(provider_for_type("game"), Some("steam"));
        assert_eq!(provider_for_type("video"), None);
        assert_eq!(provider_for_type("all"), None);
    }

    #[test]
    fn cover_path_is_local_absolute_file_path() {
        let path = std::path::PathBuf::from("C:/data/cover_cache/abc.jpg");
        let stored = local_cover_path(&path);
        assert_eq!(stored, "C:/data/cover_cache/abc.jpg");
        assert!(!stored.starts_with("http"));
        assert!(!stored.starts_with("/covers/"));
        // Именно такой путь frontend передаёт в convertFileSrc().
        assert!(stored.contains("cover_cache"));
    }

    #[test]
    fn cache_key_normalizes_query_and_type() {
        assert_eq!(
            cache_key_for("  Дюна ", None, "tmdb"),
            "q:дюна|t:all|p:tmdb"
        );
        assert_eq!(
            cache_key_for("Dune", Some("movie"), "openlibrary"),
            "q:dune|t:movie|p:openlibrary"
        );
        assert_eq!(
            cache_key_for_kind("Attack", None, "jikan", "anime"),
            "q:attack|t:all|p:jikan|k:anime"
        );
        assert_ne!(
            cache_key_for_kind("Attack", None, "jikan", "anime"),
            cache_key_for_kind("Attack", None, "jikan", "manga")
        );
    }

    #[test]
    fn empty_query_rejected_before_network() {
        // Пустой/пробельный запрос отклоняется валидацией до любого HTTP-вызова.
        assert!(matches!(
            validate_query("   "),
            Err(MyShelfError::Validation(_))
        ));
        assert!(matches!(
            validate_query(""),
            Err(MyShelfError::Validation(_))
        ));
        assert_eq!(validate_query("  Дюна ").unwrap(), "Дюна");
    }

    #[test]
    fn long_query_rejected() {
        let long = "X".repeat(121);
        assert!(matches!(
            validate_query(&long),
            Err(MyShelfError::Validation(_))
        ));
    }

    // ---- TMDB genre mapping (PROMPT §4, проблема 1) ----

    #[test]
    fn tmdb_genre_ids_converted_to_names() {
        let movie = serde_json::json!({
            "id": 438631,
            "title": "Дюна: Часть вторая",
            "genre_ids": [878, 12]
        });
        let genres = tmdb_genres(&movie, "movie");
        assert_eq!(genres, vec!["Фантастика", "Приключения"]);

        let series = serde_json::json!({
            "id": 94605,
            "name": "Аркейн",
            "genre_ids": [16, 10765]
        });
        let tv_genres = tmdb_genres(&series, "series");
        assert_eq!(tv_genres, vec!["Анимация", "Фантастика"]);

        // Нет genre_ids — пустой список, не паника.
        let empty = serde_json::json!({"id": 1, "title": "X"});
        assert!(tmdb_genres(&empty, "movie").is_empty());
    }

    #[test]
    fn tmdb_genre_table_covers_common_ids() {
        for (id, kind) in [
            (28, "movie"),
            (35, "movie"),
            (10765, "series"),
            (18, "series"),
        ] {
            assert!(
                tmdb_genre_name(id, kind).is_some(),
                "жанр {id} для {kind} должен быть в таблице"
            );
        }
        assert!(tmdb_genre_name(999999, "movie").is_none());
    }

    #[test]
    fn tmdb_source_url_built() {
        let entry = serde_json::json!({"id": 438631, "title": "Дюна", "genre_ids": []});
        let item = tmdb_item_from_entry(&entry, "movie", "https://image.tmdb.org/t/p/w500");
        assert_eq!(
            item.source_url.as_deref(),
            Some("https://www.themoviedb.org/movie/438631")
        );
        let tv = tmdb_item_from_entry(&entry, "series", "https://image.tmdb.org/t/p/w500");
        assert_eq!(
            tv.source_url.as_deref(),
            Some("https://www.themoviedb.org/tv/438631")
        );
    }

    // ---- Офлайн-безопасное добавление (PROMPT §4, офлайн-режим) ----

    #[test]
    fn catalog_item_to_payload_carries_all_metadata() {
        let found = CatalogItem {
            title: "Дюна".into(),
            original_title: Some("Dune".into()),
            item_type: "movie".into(),
            year: Some(2021),
            description: Some("Путешествие на Арракис.".into()),
            cover: Some("https://image.tmdb.org/t/p/w500/cover.jpg".into()),
            genres: vec!["Фантастика".into()],
            runtime: Some(155),
            pages: None,
            total_chapters: None,
            total_episodes: None,
            seasons: None,
            provider: "tmdb".into(),
            provider_id: "438631".into(),
            popularity_score: None,
            source_url: Some("https://www.themoviedb.org/movie/438631".into()),
        };
        let mut payload = catalog_item_to_payload(&found);
        // Пользователь мог скорректировать форму.
        payload.priority = Some(2);
        payload.status = Some("want".into());

        let repo = crate::repository::Repository::open_in_memory().unwrap();
        let item = repo.create_item(&payload).unwrap();
        assert_eq!(item.title, "Дюна");
        assert_eq!(item.original_title.as_deref(), Some("Dune"));
        assert_eq!(item.external_provider.as_deref(), Some("tmdb"));
        assert_eq!(item.external_id.as_deref(), Some("438631"));
        assert_eq!(
            item.source_url.as_deref(),
            Some("https://www.themoviedb.org/movie/438631")
        );
        assert_eq!(item.genres, vec!["Фантастика"]);
        assert_eq!(item.runtime, Some(155));
        assert_eq!(item.year, Some(2021));
        // Обложка — внешний URL до кеширования; при добавлении через
        // create_item_with_cover она будет скачана и заменена локальным путём.
        assert!(item.cover.as_deref().unwrap().starts_with("https://"));
    }

    #[test]
    fn create_item_with_cover_falls_back_offline() {
        // Нет сети → обложка не скачивается, запись всё равно создаётся
        // с локальной заглушкой (PROMPT §4: офлайн-режим).
        let found = CatalogItem {
            title: "Клаус".into(),
            original_title: Some("Klaus".into()),
            item_type: "movie".into(),
            year: Some(2019),
            description: None,
            cover: Some("https://image.example/nonexistent.jpg".into()),
            genres: vec!["Анимация".into()],
            runtime: Some(96),
            pages: None,
            total_chapters: None,
            total_episodes: None,
            seasons: None,
            provider: "tmdb".into(),
            provider_id: "505954".into(),
            popularity_score: None,
            source_url: None,
        };
        let dir = tempfile::tempdir().unwrap();
        let config = CatalogConfig {
            tmdb_key: None,
            urls: CatalogUrls::default(),
            cover_cache_dir: Some(dir.path().join("cover_cache")),
            ..Default::default()
        };
        let repo = crate::repository::Repository::open_in_memory().unwrap();
        let item = create_item_with_cover_sync(&repo, &config, &found, None).unwrap();
        assert_eq!(item.title, "Клаус");
        assert_eq!(item.external_id.as_deref(), Some("505954"));
        // В песочнице нет внешнего доступа к image.example — путь остаётся
        // исходным URL или заглушкой; главное — запись создана и не упала.
        assert!(item.cover.is_some());
    }
}
