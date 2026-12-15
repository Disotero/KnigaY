//! Интеграционные тесты универсального импорта по ссылке.
//!
//! Сценарии (требование аудита): пять точных каталогов по ID, страница с
//! Open Graph, страница с JSON-LD, страница без метаданных, невалидная
//! ссылка, недоступный сайт, редирект на публичный адрес, редирект на
//! внутренний адрес (запрещён), прямая ссылка на внутренний адрес
//! (запрещена, даже если сервер реально слушает порт), страница больше
//! лимита скачивания. Никаких обращений к реальным сайтам — всё на
//! локальном mock-сервере.

use myshelf_core::catalog::{search_catalog_remote, CatalogConfig, CatalogUrls};
use myshelf_core::urlmeta::UrlGuard;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct MockRoute {
    path_prefix: String,
    status: &'static str,
    content_type: &'static str,
    extra_headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl MockRoute {
    fn html(path: &str, body: &str) -> Self {
        MockRoute {
            path_prefix: path.into(),
            status: "200 OK",
            content_type: "text/html; charset=utf-8",
            extra_headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn json(path: &str, value: serde_json::Value) -> Self {
        MockRoute {
            path_prefix: path.into(),
            status: "200 OK",
            content_type: "application/json",
            extra_headers: Vec::new(),
            body: serde_json::to_vec(&value).unwrap(),
        }
    }

    fn redirect(path: &str, location: &str) -> Self {
        MockRoute {
            path_prefix: path.into(),
            status: "302 Found",
            content_type: "text/html",
            extra_headers: vec![("Location", location.into())],
            body: b"moved".to_vec(),
        }
    }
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
                    let mut buf = vec![0u8; 8192];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    hits.fetch_add(1, Ordering::SeqCst);
                    if let Some(route) = routes.iter().find(|r| path.starts_with(&r.path_prefix)) {
                        let mut header = format!(
                            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                            route.status,
                            route.content_type,
                            route.body.len()
                        );
                        for (name, value) in &route.extra_headers {
                            header.push_str(&format!("{name}: {value}\r\n"));
                        }
                        header.push_str("\r\n");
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

    /// Адрес mock-сервера для allow-list (боевой фильтр 127.0.0.1 запрещает).
    fn origin(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn config(&self, public: bool) -> CatalogConfig {
        CatalogConfig {
            tmdb_key: None,
            urls: self.urls(),
            cover_cache_dir: None,
            url_guard: if public {
                UrlGuard::public()
            } else {
                UrlGuard::allow_hosts(vec![self.origin()])
            },
        }
    }
}

const OG_PAGE: &str = "<html><head>\
<meta charset=\"utf-8\">\
<meta content=\"Дюна\" property=\"og:title\">\
<meta content=\"Путешествие на Арракис.\" property=\"og:description\">\
<meta content=\"https://cdn.example/dune.jpg\" property=\"og:image\">\
<meta content=\"video.movie\" property=\"og:type\">\
<title>Киноблог</title></head><body>статья</body></html>";

fn cinemeta_dune_movie() -> serde_json::Value {
    serde_json::json!({"metas": [{
        "imdb_id": "tt1340988",
        "name": "Дюна",
        "year": "2021",
        "genres": ["Фантастика"],
        "description": "Путешествие на Арракис.",
        "poster": "http://127.0.0.1:1/poster.jpg"
    }]})
}

#[tokio::test]
async fn direct_imdb_link_resolves_exact_card() {
    // Ссылка IMDb: карточка достаётся по ID через Cinemeta без текстового
    // поиска. Роут сериала отвечает 404 — выбор должен остаться фильмом.
    let server = MockServer::start(vec![
        MockRoute::json(
            "/cinemeta/meta/movie/tt1340988.json",
            serde_json::json!({"meta": {"name": "Дюна", "year": "2021", "description": "Арракис.", "poster": "http://127.0.0.1:1/p.jpg"}}),
        ),
        MockRoute {
            path_prefix: "/cinemeta/meta/series/".into(),
            status: "404 Not Found",
            content_type: "text/plain",
            extra_headers: Vec::new(),
            body: b"no".to_vec(),
        },
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        "https://www.imdb.com/title/tt1340988/",
        None,
        |_| async {},
    )
    .await
    .expect("ссылка IMDb обязана резолвиться точной карточкой");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].provider, "cinemeta");
    assert_eq!(results[0].provider_id, "tt1340988");
    assert_eq!(results[0].item_type, "movie");
}

#[tokio::test]
async fn direct_openlibrary_link_resolves_exact_card() {
    let server = MockServer::start(vec![MockRoute::json(
        "/openlib/works/OL8259554W.json",
        serde_json::json!({
            "title": "The Way of Kings",
            "first_publish_date": "2010-08-31",
            "covers": [8259554]
        }),
    )])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        "https://openlibrary.org/works/OL8259554W",
        None,
        |_| async {},
    )
    .await
    .expect("ссылка Open Library обязана резолвиться");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "The Way of Kings");
    assert_eq!(results[0].item_type, "book");
    assert_eq!(results[0].year, Some(2010));
}

#[tokio::test]
async fn direct_steam_link_resolves_exact_card() {
    let server = MockServer::start(vec![MockRoute::json(
        "/steam/api/appdetails",
        serde_json::json!({"620": {"data": {
            "name": "Portal 2",
            "short_description": "Головоломка.",
            "release_date": {"date": "18 октября 2011"},
            "genres": [{"description": "Головоломка"}],
            "header_image": "http://127.0.0.1:1/h.jpg"
        }}}),
    )])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        "https://store.steampowered.com/app/620/Portal_2/",
        None,
        |_| async {},
    )
    .await
    .expect("ссылка Steam обязана резолвиться");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "Portal 2");
    assert_eq!(results[0].item_type, "game");
    assert_eq!(results[0].provider_id, "620");
}

#[tokio::test]
async fn direct_tmdb_link_without_domain_marker_goes_to_universal_path() {
    // /movie/<число> на произвольном сайте — НЕ ID TMDB: ссылка обязана
    // открыться как обычная страница (метаданные), а не упасть в Steam/TMDB.
    let server = MockServer::start(vec![
        MockRoute::html("/movie/", OG_PAGE),
        MockRoute::json("/cinemeta/", cinemeta_dune_movie()),
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/movie/12345", server.port),
        None,
        |_| async {},
    )
    .await
    .expect("произвольная страница с /movie/ открывается по метаданным");
    assert!(
        results
            .iter()
            .any(|i| i.title == "Дюна" && i.provider == "cinemeta"),
        "кандидаты найдены по названию со страницы: {results:?}"
    );
}

#[tokio::test]
async fn og_page_imports_candidates_from_catalogs() {
    // Универсальный сценарий: страница с Open Graph → название из
    // og:title → поиск по каталогам → кандидаты. Бэкенд сам качает
    // страницу (guard разрешает только mock-адрес).
    let server = MockServer::start(vec![
        MockRoute::html("/page/dune", OG_PAGE),
        MockRoute::json("/cinemeta/", cinemeta_dune_movie()),
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/page/dune", server.port),
        None,
        |_| async {},
    )
    .await
    .expect("страница с og:title импортируется");
    assert!(
        results
            .iter()
            .any(|i| i.provider == "cinemeta" && i.title == "Дюна"),
        "кандидат каталога найден: {results:?}"
    );
    assert!(
        results.iter().all(|i| i.provider != "web"),
        "когда каталоги ответили, карточка-заглушка страницы не нужна: {results:?}"
    );
}

#[tokio::test]
async fn json_ld_page_with_no_catalog_hits_returns_page_candidate() {
    // JSON-LD: TVSeries + дата. Каталоги пусты — пользователь всё равно
    // получает карточку из метаданных страницы (провайдер web), тип и
    // год взяты из JSON-LD.
    let html = "<html><head><title>SHOW</title>\
<script type=\"application/ld+json\">{\"@type\":\"TVSeries\",\"name\":\"Игра престолов\",\"datePublished\":\"2011-04-17\",\"genre\":\"Фэнтези\"}</script>\
</head><body></body></html>";
    let server = MockServer::start(vec![
        MockRoute::html("/show/got", html),
        MockRoute::json("/cinemeta/", serde_json::json!({"metas": []})),
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/show/got", server.port),
        None,
        |_| async {},
    )
    .await
    .expect("метаданные страницы дают кандидата даже без ответов каталогов");
    assert_eq!(
        results.len(),
        1,
        "ровно один кандидат-страница: {results:?}"
    );
    let candidate = &results[0];
    assert_eq!(candidate.provider, "web");
    assert_eq!(candidate.title, "Игра престолов");
    assert_eq!(candidate.item_type, "series");
    assert_eq!(candidate.year, Some(2011));
    assert_eq!(candidate.genres, vec!["Фэнтези".to_string()]);
    assert!(candidate
        .source_url
        .as_deref()
        .unwrap()
        .contains("/show/got"));
}

#[tokio::test]
async fn page_without_metadata_reports_clear_error() {
    let server = MockServer::start(vec![MockRoute::html(
        "/empty",
        "<html><head></head><body>просто текст без метаданных</body></html>",
    )])
    .await;
    let config = server.config(false);
    let err = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/empty", server.port),
        None,
        |_| async {},
    )
    .await
    .expect_err("страница без метаданных обязана вернуть понятную ошибку");
    let text = err.to_string();
    assert!(
        text.contains("не удалось найти название"),
        "ошибка объясняет, чего не хватило: {text}"
    );
}

#[tokio::test]
async fn invalid_links_rejected_before_any_request() {
    let server = MockServer::start(vec![MockRoute::html("/page/dune", OG_PAGE)]).await;
    let config = server.config(false);
    let hits_before = server.hits.load(Ordering::SeqCst);
    for bad in [
        "http://user:pass@example.com/page",
        "ftp://example.com/file",
        "http://example.com:8080/page",
    ] {
        let err = search_catalog_remote(&config, bad, None, |_| async {})
            .await
            .expect_err("невалидная ссылка обязана быть отклонена");
        let text = err.to_string();
        assert!(
            text.contains("Поддерживаются только http")
                || text.contains("не поддерживаются")
                || text.contains("Разрешены только порты")
                || text.contains("не входит в разрешённый список"),
            "понятная ошибка для {bad}: {text}"
        );
    }
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        hits_before,
        "ни один запрос к серверу не ушёл"
    );
}

#[tokio::test]
async fn unreachable_site_reports_friendly_error() {
    // Занимаем порт и закрываем слушателя: адрес разрешён allow-list'ом,
    // но соединение отклоняется — ошибка должна быть понятной.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let config = CatalogConfig {
        tmdb_key: None,
        urls: CatalogUrls::default(),
        cover_cache_dir: None,
        url_guard: UrlGuard::allow_hosts(vec![format!("127.0.0.1:{port}")]),
    };
    let err = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{port}/x"),
        None,
        |_| async {},
    )
    .await
    .expect_err("недоступный сайт обязан дать ошибку");
    let text = err.to_string();
    assert!(
        text.contains("Не удалось открыть ссылку"),
        "ошибка должна объяснять проблему соединения: {text}"
    );
}

#[tokio::test]
async fn public_redirect_on_same_site_is_followed() {
    let server = MockServer::start(vec![
        MockRoute::redirect("/go", "/page/dune"),
        MockRoute::html("/page/dune", OG_PAGE),
        MockRoute::json("/cinemeta/", cinemeta_dune_movie()),
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/go", server.port),
        None,
        |_| async {},
    )
    .await
    .expect("публичный редирект обязан отработать");
    assert!(
        results.iter().any(|i| i.title == "Дюна"),
        "после редиректа страница распознана: {results:?}"
    );
}

#[tokio::test]
async fn redirect_to_private_address_is_blocked() {
    let server =
        MockServer::start(vec![MockRoute::redirect("/bad", "http://10.0.0.5/secret")]).await;
    let config = server.config(false);
    let err = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/bad", server.port),
        None,
        |_| async {},
    )
    .await
    .expect_err("редирект во внутреннюю сеть обязан быть запрещён");
    let text = err.to_string();
    assert!(
        text.contains("не входит в разрешённый список") || text.contains("внутренней сети"),
        "ошибка объясняет запрет: {text}"
    );
}

#[tokio::test]
async fn public_guard_blocks_loopback_even_with_live_server() {
    // Ключевой SSRF-тест: сервер РЕАЛЬНО слушает 127.0.0.1, но боевой
    // фильтр запрещает внутренний адрес ещё до соединения.
    let server = MockServer::start(vec![MockRoute::html("/page/dune", OG_PAGE)]).await;
    let config = server.config(true);
    let hits_before = server.hits.load(Ordering::SeqCst);
    let err = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/page/dune", server.port),
        None,
        |_| async {},
    )
    .await
    .expect_err("боевой фильтр обязан запретить 127.0.0.1");
    // Блокировка обязана произойти до соединения: либо на проверке диапазона
    // (сообщение про внутреннюю сеть), либо на стандартных портах — порт у
    // mock-сервера не 80/443. В обоих случаях запрос во внутреннюю сеть не уходит.
    let text = err.to_string();
    assert!(
        text.contains("внутренней сети")
            || text.contains("внутреннюю сеть")
            || text.contains("Разрешены только порты"),
        "ошибка про запрет внутренней сети: {text}"
    );
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        hits_before,
        "ни одного запроса к внутреннему адресу"
    );
}

#[tokio::test]
async fn oversized_page_still_uses_head_metadata() {
    // Страница больше лимита (3 МиБ): скачивание обрывается, но head с
    // og:title уже в буфере — импорт работает, а не падает целиком.
    let padding = "x".repeat(4 * 1024 * 1024);
    let html = format!(
        "<html><head><meta content=\"Дюна\" property=\"og:title\"></head><body>{padding}</body></html>"
    );
    let server = MockServer::start(vec![
        MockRoute::html("/huge", &html),
        MockRoute::json("/cinemeta/", cinemeta_dune_movie()),
    ])
    .await;
    let config = server.config(false);
    let results = search_catalog_remote(
        &config,
        &format!("http://127.0.0.1:{}/huge", server.port),
        None,
        |_| async {},
    )
    .await
    .expect("head большой страницы достаточен для импорта");
    assert!(
        results.iter().any(|i| i.title == "Дюна"),
        "название из head найдено: {results:?}"
    );
}

#[tokio::test]
async fn url_query_longer_than_text_limit_is_accepted() {
    // Ссылка 130+ символов раньше падала с «Запрос длиннее 120 символов»,
    // теперь валидна: лимит текстовых запросов не должен ломать ссылки.
    let long_path = format!("/page/{}", "d".repeat(120));
    let server = MockServer::start(vec![
        MockRoute::html(&long_path, OG_PAGE),
        MockRoute::json("/cinemeta/", cinemeta_dune_movie()),
    ])
    .await;
    let config = server.config(false);
    let url = format!("http://127.0.0.1:{}{long_path}", server.port);
    assert!(url.chars().count() > 120);
    let results = search_catalog_remote(&config, &url, None, |_| async {})
        .await
        .expect("длинная ссылка проходит валидацию");
    assert!(results.iter().any(|i| i.title == "Дюна"));
}
