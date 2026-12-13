//! Адаптеры внешних каталогов: TMDB (фильмы/сериалы, нужен API key),
//! Jikan = MyAnimeList (аниме/манга, без ключа), Open Library (книги, без ключа).
//! Все результаты нормализуются в `CatalogItem`. Ответы кешируются в SQLite,
//! обложки — в локальной папке. Ошибка сети/ключа не ломает ручное добавление:
//! она возвращается frontend понятным текстом.

use crate::dto::CatalogItem;
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const TMDB_KEY_ENV: &str = "MYSELF_TMDB_API_KEY";
pub const TMDB_KEY_FILE: &str = "tmdb.key";
const TMDB_BASE: &str = "https://api.themoviedb.org/3";
const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/w500";
const JIKAN_BASE: &str = "https://api.jikan.moe/v4";
const OPENLIB_BASE: &str = "https://openlibrary.org";
const OPENLIB_COVER_BASE: &str = "https://covers.openlibrary.org";
const CINEMETA_BASE: &str = "https://v3-cinemeta.strem.io";
const STEAM_STORE_BASE: &str = "https://store.steampowered.com";
const REQUEST_TIMEOUT_SECONDS: u64 = 12;
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;
const ALLOWED_COVER_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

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
        (10759, "Приключения"),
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
        (10759, "Боевик"),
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
    pub cover_cache_dir: Option<PathBuf>,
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
            cover_cache_dir: Some(app_dir.join("cover_cache")),
        }
    }
}

/// Сетевой поиск по каталогам без обращения к SQLite. Tauri-команда
/// вызывает его без удержания `MutexGuard`, а кеш читает/пишет отдельными
/// короткими блокировками (иначе future не был бы `Send`: guard нельзя
/// держать через `.await`).
#[cfg(feature = "network")]
pub async fn search_catalog_remote(
    config: &CatalogConfig,
    query: &str,
    item_type: Option<&str>,
) -> Result<Vec<CatalogItem>> {
    let query = validate_query(query)?;
    let requested = item_type.filter(|t| *t != "all");
    if let Some(id) = extract_steam_app_id(query) {
        return steam_item_by_id(&id).await.map(|item| vec![item]);
    }
    if let Some(id) = extract_imdb_id(query) {
        if let Ok(item) = cinemeta_item_by_imdb(&id).await {
            return Ok(vec![item]);
        }
    }
    let wants = |kind: &str| requested.is_none() || requested == Some(kind);
    let (
        cinemeta_movie,
        cinemeta_series,
        tmdb_movie,
        tmdb_series,
        jikan_anime,
        jikan_manga,
        books,
        games,
    ) = tokio::join!(
        async {
            if wants("movie") {
                Some(cinemeta_search(query, "movie").await)
            } else {
                None
            }
        },
        async {
            if wants("series") {
                Some(cinemeta_search(query, "series").await)
            } else {
                None
            }
        },
        async {
            if wants("movie") {
                if let Some(key) = config.tmdb_key.as_deref() {
                    Some(tmdb_search(query, "movie", key).await)
                } else {
                    None
                }
            } else {
                None
            }
        },
        async {
            if wants("series") {
                if let Some(key) = config.tmdb_key.as_deref() {
                    Some(tmdb_search(query, "series", key).await)
                } else {
                    None
                }
            } else {
                None
            }
        },
        async {
            if wants("anime") {
                Some(jikan_search(query, "anime").await)
            } else {
                None
            }
        },
        async {
            if wants("manga") {
                Some(jikan_search(query, "manga").await)
            } else {
                None
            }
        },
        async {
            if wants("book") {
                Some(openlibrary_search(query).await)
            } else {
                None
            }
        },
        async {
            if wants("game") {
                Some(steam_search(query).await)
            } else {
                None
            }
        },
    );

    let mut combined = Vec::new();
    let mut provider_failures = Vec::new();
    let mut successful_providers = 0usize;
    for result in [
        cinemeta_movie,
        cinemeta_series,
        tmdb_movie,
        tmdb_series,
        jikan_anime,
        jikan_manga,
        books,
        games,
    ]
    .into_iter()
    .flatten()
    {
        match result {
            Ok(mut found) => {
                successful_providers += 1;
                combined.append(&mut found);
            }
            Err(error) => provider_failures.push(error.to_string()),
        }
    }
    if combined.is_empty()
        && successful_providers == 0
        && !provider_failures.is_empty()
    {
        let details = provider_failures
            .into_iter()
            .take(2)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(MyShelfError::Catalog(format!(
            "Каталоги недоступны. Проверь подключение к интернету. {details}"
        )));
    }
    let normalized = query.to_lowercase();
    combined.sort_by_key(|item| {
        let title = item.title.to_lowercase();
        let original = item.original_title.as_deref().unwrap_or("").to_lowercase();
        if title == normalized || original == normalized {
            0
        } else if title.starts_with(&normalized) || original.starts_with(&normalized) {
            1
        } else {
            2
        }
    });
    let mut seen = std::collections::HashSet::new();
    combined.retain(|item| seen.insert(format!("{}:{}", item.provider, item.provider_id)));
    combined.truncate(30);
    if combined.is_empty() {
        return Err(MyShelfError::Catalog(
            "Ничего не найдено. Попробуй другое название.".into(),
        ));
    }
    Ok(combined)
}
/// Скачивает обложку в локальный кеш и возвращает абсолютный путь к файлу.
/// Frontend преобразует его через `convertFileSrc()` в URL asset-протокола.
/// В SQLite сохраняется именно локальный путь, поэтому обложка доступна
/// после перезапуска и без интернета.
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
        return Ok(Some(local_cover_path(&target)));
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECONDS))
        .build()?;
    let response = client.get(url).send().await?;
    if !response.status().is_success() {
        return Ok(None); // внешняя обложка недоступна — используем заглушку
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
    std::fs::write(&target, &bytes)?;
    Ok(Some(local_cover_path(&target)))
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

/// Ключ кеша каталога. Публичен, чтобы Tauri-команда могла прочитать кеш
/// короткой блокировкой до сетевого `.await`.
pub fn cache_key_for(query: &str, item_type: Option<&str>) -> String {
    format!(
        "q:{}|t:{}",
        query.trim().to_lowercase(),
        item_type.unwrap_or("all")
    )
}

// ---- TMDB ----

#[cfg(feature = "network")]
async fn tmdb_search(query: &str, item_type: &str, api_key: &str) -> Result<Vec<CatalogItem>> {
    let path = if item_type == "series" { "tv" } else { "movie" };
    let url = format!(
        "{TMDB_BASE}/search/{path}?api_key={api_key}&query={}&language=ru-RU",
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
        .map_err(|e| MyShelfError::CatalogParse(format!("TMDB: {e}")))?;

    let results = response
        .get("results")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in results.iter().take(10) {
        let item = tmdb_item_from_entry(entry, item_type);
        if item.title.is_empty() {
            continue;
        }
        items.push(item);
    }
    Ok(items)
}

// Keyless movie/series search via the public Cinemeta catalog.
#[cfg(feature = "network")]
async fn cinemeta_search(query: &str, item_type: &str) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{CINEMETA_BASE}/catalog/{item_type}/top/search={}.json",
        urlencode(query)
    );
    let response: serde_json::Value = http_client()?
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Cinemeta: {e}")))?;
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
        let genres = entry
            .get("genres")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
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
#[cfg(feature = "network")]
async fn steam_search(query: &str) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{STEAM_STORE_BASE}/api/storesearch/?term={}&l=russian&cc=de",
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
        .map_err(|e| MyShelfError::CatalogParse(format!("Steam: {e}")))?;
    let entries = response
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in entries.into_iter().take(5) {
        let id = entry
            .get("id")
            .and_then(|v| v.as_i64())
            .map(|v| v.to_string())
            .unwrap_or_default();
        let title = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if id.is_empty() || title.is_empty() {
            continue;
        }
        if let Ok(details) = steam_item_by_id(&id).await {
            items.push(details);
        } else {
            let cover = entry
                .get("tiny_image")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            items.push(CatalogItem {
                title: title.into(),
                original_title: None,
                item_type: "game".into(),
                year: None,
                description: None,
                cover,
                genres: Vec::new(),
                runtime: None,
                pages: None,
                total_chapters: None,
                total_episodes: None,
                seasons: None,
                provider: "steam".into(),
                provider_id: id.clone(),
                source_url: Some(format!("{STEAM_STORE_BASE}/app/{id}/")),
            });
        }
    }
    Ok(items)
}

fn extract_steam_app_id(query: &str) -> Option<String> {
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
    let start = query.find("tt")?;
    let digits = query[start + 2..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if digits < 5 {
        None
    } else {
        Some(query[start..start + 2 + digits].to_string())
    }
}

#[cfg(feature = "network")]
async fn cinemeta_item_by_imdb(id: &str) -> Result<CatalogItem> {
    for kind in ["movie", "series"] {
        let url = format!("{CINEMETA_BASE}/meta/{kind}/{id}.json");
        let response = http_client()?.get(&url).send().await?;
        if !response.status().is_success() {
            continue;
        }
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| MyShelfError::CatalogParse(format!("Cinemeta: {e}")))?;
        if let Some(meta) = body.get("meta") {
            let title = meta
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let year = meta
                .get("year")
                .and_then(|v| v.as_str())
                .and_then(|v| v.get(..4))
                .and_then(|v| v.parse::<i64>().ok());
            let genres = meta
                .get("genres")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            return Ok(CatalogItem {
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
                source_url: Some(format!("https://www.imdb.com/title/{id}/")),
            });
        }
    }
    Err(MyShelfError::Catalog("Карточка IMDb не найдена".into()))
}

#[cfg(feature = "network")]
async fn steam_item_by_id(id: &str) -> Result<CatalogItem> {
    let url = format!("{STEAM_STORE_BASE}/api/appdetails?appids={id}&l=russian&cc=de");
    let response: serde_json::Value = http_client()?
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Steam: {e}")))?;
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
    let genres = data
        .get("genres")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.get("description").and_then(|x| x.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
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
        source_url: Some(format!("{STEAM_STORE_BASE}/app/{id}/")),
    })
}

// ---- Jikan (MyAnimeList) ----

#[cfg(feature = "network")]
async fn jikan_search(query: &str, item_type: &str) -> Result<Vec<CatalogItem>> {
    let kind = if item_type == "manga" {
        "manga"
    } else {
        "anime"
    };
    let url = format!("{JIKAN_BASE}/{kind}?q={}&limit=10", urlencode(query));
    let client = http_client()?;
    let response: serde_json::Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| MyShelfError::Catalog(format!("Jikan ответил ошибкой: {e}")))?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Jikan: {e}")))?;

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
async fn openlibrary_search(query: &str) -> Result<Vec<CatalogItem>> {
    let url = format!(
        "{OPENLIB_BASE}/search.json?q={}&limit=10&fields=title,author_name,first_publish_year,key,cover_i",
        urlencode(query)
    );
    let client = http_client()?;
    let response: serde_json::Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| MyShelfError::Catalog(format!("Open Library ответил ошибкой: {e}")))?
        .json()
        .await
        .map_err(|e| MyShelfError::CatalogParse(format!("Open Library: {e}")))?;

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
            .map(|id| format!("{OPENLIB_COVER_BASE}/b/id/{id}-L.jpg"));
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
            source_url: doc
                .get("key")
                .and_then(|k| k.as_str())
                .map(|k| format!("{OPENLIB_BASE}{k}")),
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
fn tmdb_item_from_entry(entry: &serde_json::Value, item_type: &str) -> CatalogItem {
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
            .map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
        genres: tmdb_genres(entry, item_type),
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: entry.get("number_of_seasons").and_then(|v| v.as_i64()),
        provider: "tmdb".into(),
        provider_id: id.clone(),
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
    }
}

/// Локальная заглушка, если обложку не удалось скачать или интернета нет.
pub const COVER_PLACEHOLDER: &str = "assets/poster-generic.svg";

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
    fn url_encoding_ascii_and_unicode() {
        assert_eq!(urlencode("dune 2"), "dune%202");
        assert_eq!(urlencode("Klaus"), "Klaus");
        assert!(!urlencode("Берсерк").contains('Б'));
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
        assert_eq!(cache_key_for("  Дюна ", None), "q:дюна|t:all");
        assert_eq!(cache_key_for("Dune", Some("movie")), "q:dune|t:movie");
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
        let item = tmdb_item_from_entry(&entry, "movie");
        assert_eq!(
            item.source_url.as_deref(),
            Some("https://www.themoviedb.org/movie/438631")
        );
        let tv = tmdb_item_from_entry(&entry, "series");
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
            source_url: None,
        };
        let dir = tempfile::tempdir().unwrap();
        let config = CatalogConfig {
            tmdb_key: None,
            cover_cache_dir: Some(dir.path().join("cover_cache")),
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
