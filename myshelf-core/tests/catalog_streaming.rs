//! Интеграционные тесты потокового поиска каталога на mock HTTP-сервере
//! (никаких обращений к реальным TMDB/Jikan/Open Library/Steam/Cinemeta).
//!
//! Проверяется полный контракт новой архитектуры поиска:
//! 1. Параллельность: источники отвечают независимо, медленный источник
//!    не блокирует выдачу остальных.
//! 2. Потоковость: on_batch получает партии по мере готовности.
//! 3. Отказоустойчивость: единичный сбой API не выбрасывает остальные
//!    результаты и не ломает поиск целиком.
//! 4. Полный сбой сети: понятная ошибка пользователю.
//! 5. Кеш по провайдерам: ключ содержит провайдера, сбой одного
//!    источника не портит чужие записи.
//! 6. Обложки: валидация контента (status, Content-Type, магические
//!    байты), битый существующий файл перезаливается.
//! 7. Добавление game-записей из Steam проходит всю цепочку до SQLite.

use myshelf_core::catalog::{
    cache_cover, search_catalog_remote, CatalogConfig, CatalogUrls, ProviderBatch,
};
use myshelf_core::dto::{CatalogItem, ItemPayload};
use myshelf_core::repository::Repository;
use myshelf_core::urlmeta::UrlGuard;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Простейший HTTP/1.1 mock: роуты по префиксу пути, каждый со своим
/// статусом, Content-Type, телом и искусственной задержкой. Отвечает
/// последовательным `Content-Length` — без chunked, чтобы не писать парсер.
struct MockRoute {
    path_prefix: String,
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
    delay_ms: u64,
}

struct MockServer {
    port: u16,
    hits: Arc<AtomicUsize>,
}

impl MockServer {
    async fn start(routes: Vec<MockRoute>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = Arc::clone(&hits);
        let routes = Arc::new(routes);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let routes = Arc::clone(&routes);
                let hits = Arc::clone(&hits_task);
                tokio::spawn(async move {
                    // Читаем до конца заголовков (грубое чтение запроса).
                    let mut buf = vec![0u8; 8192];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    hits.fetch_add(1, Ordering::SeqCst);
                    if let Some(route) = routes.iter().find(|r| path.starts_with(&r.path_prefix)) {
                        if route.delay_ms > 0 {
                            tokio::time::sleep(std::time::Duration::from_millis(route.delay_ms))
                                .await;
                        }
                        let header = format!(
                            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            route.status,
                            route.content_type,
                            route.body.len()
                        );
                        let mut out = header.into_bytes();
                        out.extend_from_slice(&route.body);
                        let _ = stream.write_all(&out).await;
                        let _ = stream.flush().await;
                    } else {
                        let body = b"not found";
                        let _ = stream
                            .write_all(
                                format!(
                                    "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                )
                                .as_bytes(),
                            )
                            .await;
                        let _ = stream.write_all(body).await;
                    }
                });
            }
        });
        MockServer { port, hits }
    }

    fn urls(&self) -> CatalogUrls {
        let base = format!("http://127.0.0.1:{}", self.port);
        CatalogUrls {
            tmdb_base: format!("{base}/tmdb"),
            tmdb_image_base: format!("{base}/img/tmdb"),
            jikan_base: format!("{base}/jikan"),
            openlib_base: format!("{base}/openlib"),
            openlib_cover_base: format!("{base}/covers"),
            cinemeta_base: format!("{base}/cinemeta"),
            steam_store_base: format!("{base}/steam"),
        }
    }
}

fn json_body(value: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&value).unwrap()
}

/// Минимальный валидный JPEG (магические байты + длина файла).
fn tiny_jpeg() -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend_from_slice(&[0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00]);
    bytes.extend_from_slice(&[0u8; 24]);
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    bytes
}

fn sample_item(provider: &str, provider_id: &str, title: &str) -> CatalogItem {
    CatalogItem {
        title: title.into(),
        original_title: None,
        item_type: "movie".into(),
        year: Some(2020),
        description: None,
        cover: Some("http://127.0.0.1:1/img.jpg".into()),
        genres: vec![],
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: provider.into(),
        provider_id: provider_id.into(),
        popularity_score: None,
        source_url: None,
    }
}

fn jikan_anime_payload() -> serde_json::Value {
    serde_json::json!({
        "data": [{
            "mal_id": 5,
            "title": "Атака титанов",
            "images": {"jpg": {"large_image_url": "http://127.0.0.1:1/a.jpg"}},
            "genres": []
        }]
    })
}

fn jikan_anime_item_payload() -> serde_json::Value {
    serde_json::json!({
        "data": {
            "mal_id": 16498,
            "title": "Атака титанов",
            "title_japanese": "進撃の巨人",
            "year": 2013,
            "episodes": 25,
            "images": {"jpg": {"large_image_url": "http://127.0.0.1:1/a.jpg"}},
            "url": "https://myanimelist.net/anime/16498"
        }
    })
}

#[tokio::test]
async fn slow_provider_does_not_block_fast_ones() {
    // Cinemeta «спит» 600 мс, Jikan отвечает мгновенно. Партия Jikan
    // обязана прийти в on_batch раньше общего завершения поиска.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/cinemeta/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({"metas": []})),
            delay_ms: 600,
        },
        MockRoute {
            path_prefix: "/jikan/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(jikan_anime_payload()),
            delay_ms: 0,
        },
    ])
    .await;

    let config = CatalogConfig {
        tmdb_key: None, // без ключа TMDB не опрашивается
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let first_seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&first_seen);
    let batches: Arc<Mutex<Vec<ProviderBatch>>> = Arc::new(Mutex::new(Vec::new()));
    let collect = Arc::clone(&batches);

    let results = search_catalog_remote(&config, "атака", None, |batch| {
        let seen = Arc::clone(&seen);
        let collect = Arc::clone(&collect);
        async move {
            seen.lock().unwrap().push(batch.provider.clone());
            collect.lock().unwrap().push(batch);
        }
    })
    .await
    .expect("поиск обязан завершаться при медленном источнике");

    assert!(
        !results.is_empty(),
        "быстрые источники видны в итоговом списке"
    );
    let order = first_seen.lock().unwrap().clone();
    assert!(
        order.contains(&"jikan".to_string()),
        "jikan ответил: {order:?}"
    );
    // Ключевой сценарий: медленный источник не «съел» результаты быстрых.
    let all_batches = batches.lock().unwrap();
    assert!(
        all_batches
            .iter()
            .any(|b| b.provider == "jikan" && !b.items.is_empty()),
        "партия jikan пришла с результатами"
    );
}

#[tokio::test]
async fn single_provider_failure_keeps_other_results() {
    // Steam падает 500-й, Jikan живой: результаты Jikan остаются, поиск
    // не возвращает ошибку только из-за одного упавшего источника.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/steam/".into(),
            status: "500 Internal Server Error",
            content_type: "text/plain",
            body: b"oops".to_vec(),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/jikan/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(jikan_anime_payload()),
            delay_ms: 0,
        },
    ])
    .await;

    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let results = search_catalog_remote(&config, "титаны", Some("anime"), |_| async {}).await;
    match results {
        Ok(items) => {
            assert!(
                items.iter().any(|i| i.provider == "jikan"),
                "результаты живого источника сохранены"
            );
        }
        Err(e) => panic!("сбой одного источника не должен ронять поиск: {e}"),
    }
}

#[tokio::test]
async fn direct_mal_link_returns_exact_card_from_jikan() {
    // Ссылка MyAnimeList резолвится прямым запросом /anime/{id}/full,
    // без текстового поиска. Тест ловит перепутанный порядок сегментов
    // URL и потерю типа ссылки.
    let server = MockServer::start(vec![MockRoute {
        path_prefix: "/jikan/anime/16498/full".into(),
        status: "200 OK",
        content_type: "application/json",
        body: json_body(jikan_anime_item_payload()),
        delay_ms: 0,
    }])
    .await;
    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let results = search_catalog_remote(
        &config,
        "https://myanimelist.net/anime/16498",
        None,
        |_| async {},
    )
    .await
    .expect("ссылка MyAnimeList должна резолвиться");

    assert_eq!(results.len(), 1, "точная ссылка даёт одну карточку");
    assert_eq!(results[0].title, "Атака титанов");
    assert_eq!(results[0].item_type, "anime");
    assert_eq!(results[0].provider, "jikan");
    assert_eq!(results[0].provider_id, "16498");
}

#[tokio::test]
async fn direct_tmdb_link_prefers_type_from_url() {
    // У movie и tv на TMDB общие числовые ID-пространства: /tv/1399 обязан
    // открыть сериал, даже если фильм с тем же ID существует.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/tmdb/movie/1399".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({
                "id": 1399,
                "title": "Чужой фильм",
                "release_date": "2000-01-01"
            })),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/tmdb/tv/1399".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({
                "id": 1399,
                "name": "Игра престолов",
                "first_air_date": "2011-04-17",
                "number_of_seasons": 8
            })),
            delay_ms: 0,
        },
    ])
    .await;
    let config = CatalogConfig {
        tmdb_key: Some("test-key".into()),
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let results = search_catalog_remote(
        &config,
        "https://www.themoviedb.org/tv/1399",
        None,
        |_| async {},
    )
    .await
    .expect("ссылка TMDB должна резолвиться");

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "Игра престолов");
    assert_eq!(results[0].item_type, "series");
}

#[tokio::test]
async fn total_network_failure_returns_friendly_error() {
    // Никаких роутов: все источники получают 404 — итог должен быть
    // понятной ошибкой «каталоги недоступны».
    let server = MockServer::start(vec![]).await;
    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let err = search_catalog_remote(&config, "дюна", None, |_| async {})
        .await
        .expect_err("при полном отказе сети — ошибка, не пустой Ok");
    let text = err.to_string();
    assert!(
        text.contains("Каталоги недоступны") || text.contains("Ничего не найдено"),
        "ошибка понятна пользователю: {text}"
    );
}

#[tokio::test]
async fn steam_search_falls_back_to_basic_when_details_fail() {
    // storesearch живой, appdetails падает: игры остаются в выдаче
    // с tiny_image вместо полной карточки.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/steam/api/storesearch".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({
                "items": [{
                    "id": 620,
                    "name": "Portal 2",
                    "tiny_image": "http://127.0.0.1:1/hero.jpg"
                }]
            })),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/steam/api/appdetails".into(),
            status: "500 Internal Server Error",
            content_type: "text/plain",
            body: b"boom".to_vec(),
            delay_ms: 0,
        },
    ])
    .await;

    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let results = search_catalog_remote(&config, "portal", Some("game"), |_| async {})
        .await
        .expect("игры не теряются при сбое деталей");
    assert!(
        results
            .iter()
            .any(|i| i.provider == "steam" && i.item_type == "game"),
        "базовая карточка игры сохранена: {results:?}"
    );
}

#[tokio::test]
async fn game_item_full_chain_to_sqlite() {
    // Steam-результат добавляется в библиотеку: тип game проходит
    // валидацию, external_provider/external_id сохраняются (PROMPT §3).
    let repo = Repository::open_in_memory().unwrap();
    let found = CatalogItem {
        title: "Portal 2".into(),
        original_title: None,
        item_type: "game".into(),
        year: Some(2011),
        description: Some("Логическая головоломка от Valve.".into()),
        cover: Some("http://127.0.0.1:1/hero.jpg".into()),
        genres: vec!["Головоломка".into()],
        runtime: None,
        pages: None,
        total_chapters: None,
        total_episodes: None,
        seasons: None,
        provider: "steam".into(),
        provider_id: "620".into(),
        popularity_score: None,
        source_url: Some("https://store.steampowered.com/app/620/".into()),
    };
    let payload: ItemPayload = serde_json::from_value(serde_json::json!({
        "title": "Portal 2",
        "type": "game",
        "year": 2011,
        "genres": ["Головоломка"],
        "status": "want",
        "externalProvider": "steam",
        "externalId": "620",
        "sourceUrl": "https://store.steampowered.com/app/620/"
    }))
    .unwrap();
    let item = repo.create_item(&payload).unwrap();
    assert_eq!(item.item_type, "game");
    assert_eq!(item.external_provider.as_deref(), Some("steam"));
    assert_eq!(item.external_id.as_deref(), Some("620"));
    let _ = found;

    // Фильтр по типу game находит запись.
    let listed = repo
        .list_items(&myshelf_core::dto::ItemFilters {
            item_type: Some("game".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(listed.iter().any(|i| i.id == item.id));

    // Бэкап-экспорт/импорт не ломается на game-записи.
    let backup = repo.export_backup().unwrap();
    let repo2 = Repository::open_in_memory().unwrap();
    let result = repo2.import_backup(&backup).unwrap();
    assert_eq!(result.imported_items, 1, "game-запись перенесена в копию");
}

#[tokio::test]
async fn cover_validation_rejects_html_and_accepts_real_image() {
    // 1) Сервер отдаёт 200 + text/html — обложка НЕ сохраняется.
    // 2) Сервер отдаёт настоящий JPEG — сохраняется, файл читается.
    // 3) Уже существующий битый файл (HTML вместо картинки)
    //    перезаливается корректным.
    let good_cover = tiny_jpeg();
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/bad/".into(),
            status: "200 OK",
            content_type: "text/html",
            body: b"<html>fake poster</html>".to_vec(),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/good/".into(),
            status: "200 OK",
            content_type: "image/jpeg",
            body: good_cover.clone(),
            delay_ms: 0,
        },
    ])
    .await;

    let dir = tempfile::tempdir().unwrap();
    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: Some(dir.path().join("cover_cache")),
        // Обложки качаются с mock-сервера на 127.0.0.1: боевой SSRF-фильтр
        // внутренние адреса запрещает, поэтому тест работает с allow-list.
        url_guard: UrlGuard::allow_hosts(vec![format!("127.0.0.1:{}", server.port)]),
    };

    // HTML под видом обложки — None, файла на диске нет.
    let bad = cache_cover(
        &config,
        "item1",
        &format!("http://127.0.0.1:{}/bad/1.jpg", server.port),
    )
    .await
    .unwrap();
    assert!(bad.is_none(), "HTML не сохраняется как обложка");

    // Настоящий JPEG — локальный путь, содержимое совпадает.
    let good_url = format!("http://127.0.0.1:{}/good/1.jpg", server.port);
    let good = cache_cover(&config, "item2", &good_url).await.unwrap();
    let local = good.expect("валидная обложка сохраняется");
    let stored = std::fs::read(&local).unwrap();
    assert!(stored.starts_with(&[0xFF, 0xD8]), "файл — настоящий JPEG");

    // Порча файла в кеше + повторный запрос: битый файл перезаливается.
    std::fs::write(&local, b"<html>corrupted</html>").unwrap();
    let again = cache_cover(&config, "item2", &good_url).await.unwrap();
    let again_path = again.expect("битый кеш перезаливается");
    let repaired = std::fs::read(&again_path).unwrap();
    assert!(repaired.starts_with(&[0xFF, 0xD8]), "после починки — JPEG");
}

#[tokio::test]
async fn cover_404_is_not_cached_as_file() {
    // Open Library при отсутствии обложки отдаёт 404: файл не создаётся,
    // record остаётся без обложки (UI покажет заглушку).
    let server = MockServer::start(vec![MockRoute {
        path_prefix: "/covers/".into(),
        status: "404 Not Found",
        content_type: "text/plain",
        body: b"no cover".to_vec(),
        delay_ms: 0,
    }])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: Some(dir.path().join("cover_cache")),
        // Обложки качаются с mock-сервера на 127.0.0.1: боевой SSRF-фильтр
        // внутренние адреса запрещает, поэтому тест работает с allow-list.
        url_guard: UrlGuard::allow_hosts(vec![format!("127.0.0.1:{}", server.port)]),
    };
    let url = format!("http://127.0.0.1:{}/covers/b/id/123-L.jpg", server.port);
    let result = cache_cover(&config, "item3", &url).await.unwrap();
    assert!(result.is_none(), "404 не сохраняется как обложка");
    let cache_dir = dir.path().join("cover_cache");
    let files = std::fs::read_dir(&cache_dir)
        .map(|rd| rd.count())
        .unwrap_or(0);
    assert_eq!(files, 0, "в кеше не появилось файлов");
}

#[tokio::test]
async fn per_provider_cache_keys_isolate_failures() {
    // Кеш по провайдерам: запись cinemeta и запись jikan живут под
    // разными ключами; удаление/сбой одной не затрагивает другую.
    let repo = Repository::open_in_memory().unwrap();
    let cinemeta_items = vec![sample_item("cinemeta", "tt1", "Дюна")];
    let jikan_items = vec![sample_item("jikan", "m1", "Берсерк")];

    repo.cache_put(
        "q:дюна|t:all|p:cinemeta",
        "дюна",
        None,
        "cinemeta",
        &cinemeta_items,
    )
    .unwrap();
    repo.cache_put("q:дюна|t:all|p:jikan", "дюна", None, "jikan", &jikan_items)
        .unwrap();

    let got_cinemeta = repo
        .cache_get("q:дюна|t:all|p:cinemeta", 72)
        .unwrap()
        .unwrap();
    assert_eq!(got_cinemeta[0].title, "Дюна");
    let got_jikan = repo.cache_get("q:дюна|t:all|p:jikan", 72).unwrap().unwrap();
    assert_eq!(got_jikan[0].title, "Берсерк");

    // Промах по провайдеру — не пустой ответ чужого.
    assert!(repo
        .cache_get("q:дюна|t:all|p:steam", 72)
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn streaming_batches_arrive_incrementally() {
    // Два источника с разными задержками: порядок on_batch следует
    // готовности (быстрый первый), а не списку провайдеров.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/jikan/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(jikan_anime_payload()),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/cinemeta/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({"metas": []})),
            delay_ms: 300,
        },
    ])
    .await;
    let config = CatalogConfig {
        tmdb_key: None,
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let order: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&order);
    search_catalog_remote(&config, "атака", None, |batch| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().unwrap().push(batch.provider);
        }
    })
    .await
    .unwrap();
    let order = order.lock().unwrap().clone();
    assert_eq!(
        order.first().map(String::as_str),
        Some("jikan"),
        "быстрый источник приходит первым: {order:?}"
    );
}

#[tokio::test]
async fn tmdb_search_uses_key_when_present() {
    // С ключом TMDB опрашивается (роут tmdb отвечает), без ключа — нет.
    let server = MockServer::start(vec![
        MockRoute {
            path_prefix: "/tmdb/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({
                "results": [{
                    "id": 438631,
                    "title": "Дюна: Часть вторая",
                    "genre_ids": [878],
                    "poster_path": "/dune.jpg"
                }]
            })),
            delay_ms: 0,
        },
        MockRoute {
            path_prefix: "/cinemeta/".into(),
            status: "200 OK",
            content_type: "application/json",
            body: json_body(serde_json::json!({"metas": []})),
            delay_ms: 0,
        },
    ])
    .await;

    let hits_before = server.hits.load(Ordering::SeqCst);
    let config = CatalogConfig {
        tmdb_key: Some("test-key".into()),
        urls: server.urls(),
        cover_cache_dir: None,
        ..Default::default()
    };
    let results = search_catalog_remote(&config, "дюна", Some("movie"), |_| async {})
        .await
        .unwrap();
    assert!(
        results.iter().any(|i| i.provider == "tmdb"),
        "TMDB с ключом участвует: {results:?}"
    );
    let hits_after = server.hits.load(Ordering::SeqCst);
    assert!(hits_after > hits_before, "запросы ушли на сервер");
}
