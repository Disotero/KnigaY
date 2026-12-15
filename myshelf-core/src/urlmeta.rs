//! Универсальный импорт по ссылке: пользователь вставляет адрес любой
//! страницы фильма/сериала/книги/игры, Rust-бэкенд сам скачивает страницу
//! (не браузер!) и извлекает метаданные: Open Graph, Twitter-карточки,
//! `<title>`, JSON-LD (schema.org). Из названия потом ищутся кандидаты в
//! известных каталогах.
//!
//! Безопасность сети (SSRF): запросы выполняются в этом процессе, поэтому
//! адреса пользователя проверяются перед каждым соединением:
//! - только http/https, только порты 80/443, без userinfo (`http://user@host`);
//! - запрещены localhost и внутренние имена (`.local`, `.home.arpa`, …);
//! - запрещены частные/резервные IPv4 и IPv6 (RFC1918, CGNAT, ULA,
//!   link-local, документационные, multicast) — в том числе в редиректах
//!   и в IPv4-внутри-IPv6 (::ffff:10.0.0.1);
//! - DNS-подмена: соединение привязывается к проверенному IP через
//!   `ClientBuilder::resolve`, поэтому редирект или DNS не могут увести
//!   запрос внутрь внутренней сети после проверки;
//! - максимум 5 редиректов, каждый целевой адрес проходит те же проверки;
//! - таймауты: 10 с на соединение, 15 с на запрос, 20 с на всю цепочку;
//! - скачивается не больше `MAX_PAGE_BYTES` (head-часть HTML достаточна);
//! - JavaScript страниц никогда не исполняется: HTML разбирается как текст.

use crate::error::{MyShelfError, Result};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// Таймаут соединения и одного запроса.
pub const PAGE_REQUEST_TIMEOUT_SECONDS: u64 = 10;
/// Общий бюджет всей цепочки редиректов.
pub const PAGE_TOTAL_TIMEOUT_SECONDS: u64 = 20;
/// Максимум скачиваемых байтов страницы (head с метаданными меньше).
pub const MAX_PAGE_BYTES: usize = 3 * 1024 * 1024;
/// Максимум переходов по редиректам.
pub const MAX_REDIRECTS: usize = 5;

/// Правило допуска адресов для пользовательских ссылок и внешних обложек.
/// `Public` — боевая защита; `AllowList` используется тестами, чтобы
/// разрешить mock-сервер на 127.0.0.1 (в бою такой адрес запрещён).
#[derive(Clone, Debug)]
pub enum UrlGuard {
    /// Разрешены только публичные интернет-адреса (боевой режим).
    Public,
    /// Тестовый режим: доступны только перечисленные «host:port».
    AllowList(std::sync::Arc<[String]>),
}

impl UrlGuard {
    pub fn public() -> Self {
        UrlGuard::Public
    }

    /// Список разрешённых адресов в формате `host:port` (для тестов).
    pub fn allow_hosts(hosts: Vec<String>) -> Self {
        UrlGuard::AllowList(hosts.into())
    }

    /// Проверка адреса перед соединением: возвращает проверенный IP для
    /// привязки соединения (`ClientBuilder::resolve`) и имя хоста для
    /// этой привязки. Каждый редирект проходит через тот же метод.
    pub async fn resolve(&self, url: &reqwest::Url) -> Result<(SocketAddr, String)> {
        let scheme = url.scheme();
        if scheme != "http" && scheme != "https" {
            return Err(MyShelfError::Network(format!(
                "Поддерживаются только http и https-ссылки (получено {scheme:?})"
            )));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(MyShelfError::Network(
                "Ссылки с логином и паролем не поддерживаются".into(),
            ));
        }
        let host = url
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| MyShelfError::Network("В ссылке нет адреса сайта".into()))?
            .to_string();
        let port = url
            .port_or_known_default()
            .ok_or_else(|| MyShelfError::Network("Неизвестный порт в ссылке".into()))?;
        match self {
            UrlGuard::Public => {
                // Боевой режим: только стандартные порты. AllowList (тесты)
                // разрешает точные пары «host:port» из своего списка.
                if port != 80 && port != 443 {
                    return Err(MyShelfError::Network(format!(
                        "Разрешены только порты 80 и 443, в ссылке — {port}"
                    )));
                }
                if forbidden_hostname(&host) {
                    return Err(MyShelfError::Network(format!(
                        "Адрес {host} находится во внутренней сети и не открывается"
                    )));
                }
                let literal_ip = parse_literal_ip(&host);
                if let Some(ip) = literal_ip {
                    if forbidden_ip(&ip) {
                        return Err(MyShelfError::Network(
                            "Ссылки на адреса внутренней сети не открываются".into(),
                        ));
                    }
                    return Ok((SocketAddr::new(ip, port), host.to_ascii_lowercase()));
                }
                // Доменное имя: резолвим сами и проверяем КАЖДЫЙ ответ DNS.
                // Ни один из адресов не имеет права быть внутренним.
                let mut checked: Option<SocketAddr> = None;
                let mut seen = std::collections::HashSet::new();
                let addrs = tokio::net::lookup_host((host.as_str(), port))
                    .await
                    .map_err(|e| {
                        MyShelfError::Network(format!(
                            "Не удалось определить адрес сайта {host}: {e}"
                        ))
                    })?;
                for addr in addrs {
                    if !seen.insert(addr) {
                        continue;
                    }
                    if forbidden_ip(&addr.ip()) {
                        return Err(MyShelfError::Network(format!(
                            "Сайт {host} отвечает адресом внутренней сети — ссылка не открывается"
                        )));
                    }
                    if checked.is_none() {
                        checked = Some(addr);
                    }
                }
                checked.ok_or_else(|| {
                    MyShelfError::Network(format!("Сайт {host} не отвечает адресом"))
                })?;
                Ok((checked.unwrap(), host.to_ascii_lowercase()))
            }
            UrlGuard::AllowList(list) => {
                let key = format!("{}:{}", host.to_ascii_lowercase(), port);
                let allowed = list.iter().any(|entry| entry.to_ascii_lowercase() == key);
                if !allowed {
                    return Err(MyShelfError::Network(format!(
                        "Адрес {key} не входит в разрешённый список"
                    )));
                }
                let addr: SocketAddr = key
                    .parse()
                    .map_err(|_| MyShelfError::Network("Некорректный адрес теста".into()))?;
                Ok((addr, host.to_ascii_lowercase()))
            }
        }
    }
}

/// IP-литерал в host (без DNS-запроса). Скобки IPv6 («[::1]») снимает
/// сам парсер `reqwest::Url` — в host_str они уже отсутствуют.
fn parse_literal_ip(host: &str) -> Option<IpAddr> {
    host.parse::<IpAddr>().ok()
}

/// Имена, которые заведомо указывают внутрь машины или локальной сети.
fn forbidden_hostname(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" {
        return true;
    }
    for suffix in [
        ".localhost",
        ".local",
        ".home.arpa",
        ".internal",
        ".lan",
        ".localdomain",
        ".invalid",
    ] {
        if lower.ends_with(suffix) {
            return true;
        }
    }
    false
}

/// Частные и резервные диапазоны: соединение к ним запрещено.
fn forbidden_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 0 // «this network»
                || o[0] == 10 // RFC1918
                || o[0] == 127 // loopback
                || (o[0] == 169 && o[1] == 254) // link-local
                || (o[0] == 172 && (o[1] & 0xf0) == 16) // 172.16/12
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 CGNAT
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0/24
                || (o[0] == 192 && o[1] == 0 && o[2] == 2) // 192.0.2/24 документационный
                || (o[0] == 192 && o[1] == 168) // RFC1918
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15
                || (o[0] == 198 && o[1] == 51 && o[2] == 100) // документационный
                || (o[0] == 203 && o[1] == 0 && o[2] == 113) // документационный
                || o[0] >= 224 // multicast 224/4 + reserved 240/4
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                // ::ffff:10.0.0.1 — спрятанный IPv4, проверяем те же правила.
                return forbidden_ip(&IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            v6.is_loopback() // ::1
                || v6.is_unspecified() // ::
                || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
                || (seg[0] & 0xff00) == 0xff00 // ff00::/8 multicast
                || (seg[0] == 0x2001 && seg[1] == 0x0db8) // 2001:db8::/32
                || (seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0
                    && seg[4] == 0 && seg[5] == 0 && seg[6] != 0) // ::a.b.c.d (IPv4-compatible)
        }
    }
}

/// Метаданные, извлечённые из HTML-страницы.
#[derive(Debug, Clone, Default)]
pub struct PageMetadata {
    pub requested_url: String,
    pub final_url: String,
    pub host: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
    pub site_name: Option<String>,
    pub genres: Vec<String>,
    pub year: Option<i64>,
    /// Угаданный тип произведения ("movie", "series", "book", "game", "video").
    pub item_type_hint: Option<&'static str>,
}

/// Скачивание страницы и извлечение метаданных. Проверка адреса (в т.ч.
/// каждого редиректа) выполняется до соединения, соединение привязывается
/// к проверенному IP.
pub async fn fetch_page_metadata(guard: &UrlGuard, raw: &str) -> Result<PageMetadata> {
    let start = normalize_input_url(raw)?;
    guard.resolve(&start).await?;
    let fetch_chain =
        async {
            let mut url = start.clone();
            let requested_url = url.to_string();
            for _ in 0..=MAX_REDIRECTS {
                let (addr, domain) = guard.resolve(&url).await?;
                let client = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(PAGE_REQUEST_TIMEOUT_SECONDS))
                    .timeout(Duration::from_secs(PAGE_REQUEST_TIMEOUT_SECONDS))
                    .resolve(&domain, addr)
                    .user_agent("KnigaY/1.0 (personal media library)")
                    .build()
                    .map_err(|e| MyShelfError::Network(e.to_string()))?;
                let mut response = client.get(url.clone()).send().await.map_err(|e| {
                    MyShelfError::Network(format!("Не удалось открыть ссылку: {e}"))
                })?;
                let status = response.status();
                if status.is_redirection() {
                    let location = response
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            MyShelfError::Network("Сайт ответил редиректом без адреса".into())
                        })?;
                    url = url.join(&location).map_err(|_| {
                        MyShelfError::Network("Сайт ответил некорректным редиректом".into())
                    })?;
                    continue;
                }
                if !status.is_success() {
                    return Err(MyShelfError::Network(format!(
                        "Сайт ответил ошибкой {status}"
                    )));
                }
                let content_type = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !content_type.is_empty()
                    && !(content_type.starts_with("text/html")
                        || content_type.starts_with("application/xhtml+xml")
                        || content_type.starts_with("text/plain"))
                {
                    return Err(MyShelfError::Network(
                        "Содержимое ссылки не является HTML-страницей".into(),
                    ));
                }
                let mut body: Vec<u8> = Vec::new();
                let mut truncated = false;
                while let Some(chunk) = response.chunk().await.map_err(|e| {
                    MyShelfError::Network(format!("Не удалось получить страницу: {e}"))
                })? {
                    if body.len() + chunk.len() > MAX_PAGE_BYTES {
                        truncated = true; // head уже в буфере — разбираем что есть
                        break;
                    }
                    body.extend_from_slice(&chunk);
                }
                let html = String::from_utf8_lossy(&body).into_owned();
                let final_url = url.to_string();
                let mut meta = extract_page_metadata(&html, &final_url);
                meta.requested_url = requested_url;
                meta.final_url = url.to_string();
                meta.host = url
                    .host_str()
                    .unwrap_or_default()
                    .trim_start_matches("www.")
                    .to_string();
                if truncated && meta.title.is_none() {
                    return Err(MyShelfError::Network(
                        "Страница слишком большая и не содержит названия в начале".into(),
                    ));
                }
                return Ok(meta);
            }
            Err(MyShelfError::Network(format!(
                "Слишком много редиректов (> {MAX_REDIRECTS})"
            )))
        };
    tokio::time::timeout(Duration::from_secs(PAGE_TOTAL_TIMEOUT_SECONDS), fetch_chain)
        .await
        .map_err(|_| {
            MyShelfError::Network(format!(
                "Сайт не ответил за {PAGE_TOTAL_TIMEOUT_SECONDS} секунд"
            ))
        })?
}

/// Приведение пользовательского ввода к URL: схема опциональна
/// («myanimelist.net/anime/1» — валидная ссылка). Только http/https.
pub fn normalize_input_url(raw: &str) -> Result<reqwest::Url> {
    let text = raw.trim();
    // Явно указанная чужая схема («ftp://…», «javascript:…») — сразу понятная
    // ошибка: после дописывания «https://» префикс «ftp:» выглядел бы
    // именем хоста и не был бы замечен.
    if let Some(scheme_end) = text.find("://") {
        let scheme = &text[..scheme_end];
        let valid_scheme = scheme.len() >= 2
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
            && scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic());
        let scheme_lower = scheme.to_ascii_lowercase();
        if valid_scheme
            && !scheme_lower.eq_ignore_ascii_case("http")
            && !scheme_lower.eq_ignore_ascii_case("https")
        {
            return Err(MyShelfError::Network(format!(
                "Поддерживаются только http и https-ссылки (получено {scheme:?})"
            )));
        }
    }
    let candidate = if text.starts_with("http://") || text.starts_with("https://") {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let url = reqwest::Url::parse(&candidate)
        .map_err(|_| MyShelfError::Network("Ссылка не похожа на адрес сайта".into()))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(MyShelfError::Network(
            "Поддерживаются только http и https-ссылки".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(MyShelfError::Network(
            "Ссылки с логином и паролем не поддерживаются".into(),
        ));
    }
    if url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(MyShelfError::Network("В ссылке нет адреса сайта".into()));
    }
    Ok(url)
}

/// Основной заголовок страницы с HTML (текстовые теги, не исполняя JS).
pub fn extract_page_metadata(html: &str, final_url: &str) -> PageMetadata {
    let lower = html.to_ascii_lowercase();
    let mut meta = PageMetadata {
        final_url: final_url.to_string(),
        ..Default::default()
    };
    let mut og_type: Option<String> = None;
    let mut twitter_title: Option<String> = None;
    let mut twitter_image: Option<String> = None;

    let mut pos = 0usize;
    while pos < lower.len() {
        let Some(tag_start_rel) = lower[pos..].find("<meta") else {
            break;
        };
        let tag_start = pos + tag_start_rel;
        let Some(tag_end_rel) = lower[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + tag_end_rel;
        let tag = &html[tag_start..tag_end];
        let tag_lower = &lower[tag_start..tag_end];
        pos = tag_end;
        let property = attr_value(tag, tag_lower, "property");
        let name =
            attr_value(tag, tag_lower, "name").or_else(|| attr_value(tag, tag_lower, "itemprop"));
        let content = attr_value(tag, tag_lower, "content");
        let Some(content) = content else { continue };
        let key = property.or(name).unwrap_or_default().to_ascii_lowercase();
        match key.as_str() {
            "og:title" if meta.title.is_none() => meta.title = Some(decode_entities(content)),
            "og:description" if meta.description.is_none() => {
                meta.description = Some(decode_entities(content))
            }
            "og:image" | "og:image:secure_url" if meta.image.is_none() => {
                meta.image = Some(decode_entities(content).trim().to_string())
            }
            "og:type" if og_type.is_none() => og_type = Some(content.to_ascii_lowercase()),
            "og:site_name" if meta.site_name.is_none() => {
                meta.site_name = Some(decode_entities(content))
            }
            "og:video:tag" => {
                let tag_value = decode_entities(content).trim().to_string();
                if !tag_value.is_empty() && meta.genres.len() < 6 {
                    meta.genres.push(tag_value);
                }
            }
            "twitter:title" if twitter_title.is_none() => {
                twitter_title = Some(decode_entities(content))
            }
            "twitter:image" if twitter_image.is_none() => {
                twitter_image = Some(decode_entities(content).trim().to_string())
            }
            "twitter:description" if meta.description.is_none() => {
                meta.description = Some(decode_entities(content))
            }
            "description" if meta.description.is_none() => {
                meta.description = Some(decode_entities(content))
            }
            "article:published_time" | "datepublished" | "publisheddate" if meta.year.is_none() => {
                meta.year = year_from_date(content)
            }
            _ => {}
        }
    }

    // JSON-LD: главный источник —Structured-данные сайта.
    let ld = extract_json_ld(&lower, html);
    if let Some(ld) = ld {
        if let Some(name) = ld.name {
            meta.title = Some(name);
        }
        if meta.description.is_none() {
            if let Some(description) = ld.description {
                meta.description = Some(description);
            }
        }
        if meta.image.is_none() {
            meta.image = ld.image;
        }
        if meta.year.is_none() {
            meta.year = ld.year;
        }
        if meta.genres.is_empty() && !ld.genres.is_empty() {
            meta.genres = ld.genres;
        }
        if let Some(kind) = ld.kind {
            meta.item_type_hint = item_type_hint(Some(&kind), None);
        }
    }

    if meta.image.is_none() {
        meta.image = twitter_image;
    }
    if meta.title.is_none() {
        meta.title = twitter_title;
    }
    if meta.title.is_none() {
        meta.title = plain_title_tag(&lower, html);
    }
    if meta.item_type_hint.is_none() {
        meta.item_type_hint = item_type_hint(None, og_type.as_deref());
    }
    meta
}

// Вспомогательный трейт больше не нужен: og:title проверяется напрямую.

/// Значение атрибута внутри тега с учётом кавычек обоих стилей.
/// Имена атрибутов сравниваются в нижнем регистре (tag_lower), а значение
/// берётся из оригинальной строки — регистр контента не портится.
fn attr_value<'a>(tag: &'a str, tag_lower: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=");
    let mut search_from = 0usize;
    while let Some(found) = tag_lower[search_from..].find(&needle) {
        let key_start = search_from + found;
        // Атрибут должен стоять в начале тега или после пробела — иначе
        // это чужой атрибут, содержащий подстроку (например, "data-og:title").
        if key_start > 0 {
            let before = tag_lower.as_bytes()[key_start - 1];
            if !(before == b' ' || before == b'\t' || before == b'\n' || before == b'\r') {
                search_from = key_start + needle.len();
                continue;
            }
        }
        let value_start = key_start + needle.len();
        let rest = &tag_lower[value_start..];
        let (offset, len) = if let Some(stripped) = rest.strip_prefix('"') {
            let inner = stripped.find('"')?;
            (1, inner)
        } else if let Some(stripped) = rest.strip_prefix('\'') {
            let inner = stripped.find('\'')?;
            (1, inner)
        } else {
            // значение без кавычек — до следующего пробела или конца тега
            let inner = rest
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(rest.len());
            (0, inner)
        };
        return Some(&tag[value_start + offset..value_start + offset + len]);
    }
    None
}

/// Первый JSON-LD-блок страницы: имя, тип, дата, картинка, жанры.
fn extract_json_ld(lower: &str, html: &str) -> Option<LdSummary> {
    let mut best: Option<LdSummary> = None;
    let mut pos = 0usize;
    while let Some(script_rel) = lower[pos..].find("<script") {
        let script_start = pos + script_rel;
        let Some(tag_end_rel) = lower[script_start..].find('>') else {
            break;
        };
        let tag = &html[script_start..script_start + tag_end_rel];
        let tag_lower = &lower[script_start..script_start + tag_end_rel];
        let Some(close_rel) = lower[script_start + tag_end_rel..].find("</script>") else {
            break;
        };
        let body_start = script_start + tag_end_rel + 1;
        let body_end = script_start + tag_end_rel + close_rel;
        pos = body_end + "</script>".len();
        let is_ld = attr_value(tag, tag_lower, "type")
            .map(|t| t.trim().eq_ignore_ascii_case("application/ld+json"))
            .unwrap_or(false);
        if !is_ld {
            continue;
        }
        let raw_body = html[body_start..body_end].trim();
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw_body) else {
            continue; // битый JSON-LD не ломает извлечение остального
        };
        let mut walker = LdWalker::default();
        walk_json_ld(&value, &mut walker, 0);
        if let Some(found) = walker.found.take() {
            best = Some(found);
            break;
        }
    }
    best
}

#[derive(Default)]
struct LdWalker {
    found: Option<LdSummary>,
}

#[derive(Default)]
struct LdSummary {
    name: Option<String>,
    description: Option<String>,
    image: Option<String>,
    year: Option<i64>,
    genres: Vec<String>,
    kind: Option<String>,
}

/// Обход JSON-LD: первый объект с распознанным @type приоритетен;
/// без него — первый объект, у которого есть имя. @graph, массивы и
/// типовые обёртки раскрываются рекурсивно.
fn walk_json_ld(value: &serde_json::Value, walker: &mut LdWalker, depth: usize) {
    if walker.found.as_ref().is_some_and(|f| f.kind.is_some()) || depth > 6 {
        return;
    }
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                walk_json_ld(item, walker, depth + 1);
            }
        }
        serde_json::Value::Object(map) => {
            let kind = map.get("@type").and_then(|v| match v {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Array(list) => {
                    list.first().and_then(|x| x.as_str().map(str::to_owned))
                }
                _ => None,
            });
            let known_kind = kind.as_deref().map(kd_type_known).unwrap_or(false);
            let name = map
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .filter(|s| !s.trim().is_empty());
            if known_kind {
                walker.found = Some(LdSummary {
                    name,
                    description: map
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    image: image_of(map.get("image")),
                    year: map
                        .get("datePublished")
                        .or_else(|| map.get("dateCreated"))
                        .and_then(|v| v.as_str())
                        .and_then(year_from_date),
                    genres: string_list(map.get("genre")),
                    kind,
                });
                return;
            }
            if name.is_some() && walker.found.is_none() {
                walker.found = Some(LdSummary {
                    name,
                    description: map
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    image: image_of(map.get("image")),
                    year: map
                        .get("datePublished")
                        .or_else(|| map.get("dateCreated"))
                        .and_then(|v| v.as_str())
                        .and_then(year_from_date),
                    genres: string_list(map.get("genre")),
                    kind: None,
                });
            }
            for key in ["@graph", "itemListElement", "mainEntity", "about"] {
                if let Some(child) = map.get(key) {
                    walk_json_ld(child, walker, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn image_of(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(list) => list.iter().find_map(|item| match item {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Object(_) => image_of(Some(item)),
            _ => None,
        }),
        serde_json::Value::Object(map) => map
            .get("url")
            .and_then(|u| u.as_str())
            .map(str::to_owned)
            .or_else(|| {
                map.get("contentUrl")
                    .and_then(|u| u.as_str())
                    .map(str::to_owned)
            }),
        _ => None,
    }
}

fn string_list(value: Option<&serde_json::Value>) -> Vec<String> {
    match value {
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => vec![s.clone()],
        Some(serde_json::Value::Array(list)) => list
            .iter()
            .filter_map(|item| item.as_str())
            .filter(|s| !s.trim().is_empty())
            .take(6)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// @type JSON-LD, который описывает произведение (а не сайт/хлебные крошки).
fn kd_type_known(kind: &str) -> bool {
    matches!(
        kind,
        "Movie"
            | "TVSeries"
            | "TVSeason"
            | "TVEpisode"
            | "Book"
            | "VideoGame"
            | "BoardGame"
            | "VideoObject"
            | "Audiobook"
            | "MusicRelease"
    )
}

/// Тип произведения из @type JSON-LD или og:type.
pub fn item_type_hint(json_ld_type: Option<&str>, og_type: Option<&str>) -> Option<&'static str> {
    let known = |kind: &str| match kind {
        "Movie" => Some("movie"),
        "TVSeries" | "TVSeason" | "TVEpisode" => Some("series"),
        "Book" | "Audiobook" => Some("book"),
        "VideoGame" | "BoardGame" => Some("game"),
        "VideoObject" => Some("video"),
        _ => None,
    };
    if let Some(kind) = json_ld_type {
        if let Some(hint) = known(kind) {
            return Some(hint);
        }
    }
    let og = og_type?;
    match og {
        "video.movie" => Some("movie"),
        "video.tv_show" | "video.episode" | "tv_series" => Some("series"),
        "book" | "books.book" => Some("book"),
        "video.game" | "game" | "video.other" => {
            if og == "video.other" {
                None
            } else {
                Some("game")
            }
        }
        _ => None,
    }
}

/// Год из даты формата ISO или «2019» в начале строки.
fn year_from_date(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() == 4 {
        if let Ok(year) = digits.parse::<i64>() {
            if (1888..=2100).contains(&year) {
                return Some(year);
            }
        }
    }
    None
}

/// Содержимое <title>…</title> без вложенных тегов.
fn plain_title_tag(lower: &str, html: &str) -> Option<String> {
    let open_rel = lower.find("<title")?;
    let after_open = open_rel + "<title".len();
    let close_rel = lower[after_open..].find("</title>")?;
    let gt_rel = lower[after_open..after_open + close_rel].find('>')?;
    let body = &html[after_open + gt_rel + 1..after_open + close_rel];
    let stripped: String = strip_tags(body);
    let title = decode_entities(stripped.trim());
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for ch in text.chars() {
        if ch == '<' {
            depth += 1;
        } else if ch == '>' {
            depth = depth.saturating_sub(1);
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

/// HTML-сущности в обычный текст (обычные и числовые).
pub fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut text = raw.to_string();
    for _ in 0..2 {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        let mut replaced = false;
        while let Some(pos) = rest.find('&') {
            out.push_str(&rest[..pos]);
            let tail = &rest[pos..];
            let semicolon = tail.find(';');
            let entity = semicolon.map(|end| &tail[1..end]).unwrap_or("");
            let decoded: Option<String> = match entity {
                "amp" => Some("&".into()),
                "lt" => Some("<".into()),
                "gt" => Some(">".into()),
                "quot" => Some("\"".into()),
                "apos" => Some("'".into()),
                "nbsp" | "#160" | "#x00a0" | "#xA0" => Some(" ".into()),
                "#39" => Some("'".into()),
                other if other.starts_with("#x") || other.starts_with("#X") => {
                    u32::from_str_radix(&other[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                }
                other if other.starts_with('#') => other[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(String::from),
                _ => None,
            };
            match decoded {
                Some(value) => {
                    out.push_str(&value);
                    // Без точки с запятой сущность всё равно распознана —
                    // пропускаем только саму конструкцию "&entity".
                    rest = match semicolon {
                        Some(end) => &tail[end + 1..],
                        None => &tail[1..],
                    };
                    replaced = true;
                }
                None => {
                    out.push('&');
                    rest = &tail[1..];
                }
            }
        }
        out.push_str(rest);
        text = out;
        if !replaced {
            break;
        }
    }
    text
}

/// Очистка заголовка от «хвоста» сайта: последний сегмент после
/// разделителя (« | », « — », « - »), содержащий имя домена из ссылки,
/// убирается — но правило общее, без списков конкретных сайтов.
pub fn clean_title(raw_title: &str, host: &str) -> String {
    let mut title = raw_title.split_whitespace().collect::<Vec<_>>().join(" ");
    let domain_key = host
        .trim_start_matches("www.")
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if domain_key.len() >= 3 {
        for _ in 0..2 {
            let trimmed = title.trim_end();
            let mut cut = None;
            for separator in [" | ", " — ", " – ", " - "] {
                if let Some(pos) = trimmed.rfind(separator) {
                    let tail = trimmed[pos + separator.len()..].to_ascii_lowercase();
                    if tail.contains(&domain_key) {
                        cut = Some(pos);
                    }
                    break;
                }
            }
            match cut {
                Some(pos) => title = trimmed[..pos].trim_end().to_string(),
                None => break,
            }
        }
    }
    title.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_ipv4_ranges_cover_internal_networks() {
        for ip in [
            "10.1.2.3",
            "127.0.0.1",
            "127.255.255.254",
            "192.168.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "169.254.1.1",
            "0.0.0.0",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.5",
            "192.0.2.5",
            "198.18.0.1",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(forbidden_ip(&parsed), "адрес {ip} обязан быть запрещён");
        }
        for ip in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.32.0.1",
            "100.128.0.1",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(
                !forbidden_ip(&parsed),
                "публичный {ip} не должен запрещаться"
            );
        }
    }

    #[test]
    fn forbidden_ipv6_ranges_cover_internal_networks() {
        for ip in [
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(forbidden_ip(&parsed), "адрес {ip} обязан быть запрещён");
        }
        // IPv4, спрятанный в IPv6, проверяется теми же правилами.
        let mapped: IpAddr = "::ffff:192.168.1.5".parse().unwrap();
        assert!(forbidden_ip(&mapped), "мэпнутый приватный IPv4 запрещён");
        let mapped_public: IpAddr = "::ffff:8.8.8.8".parse().unwrap();
        assert!(!forbidden_ip(&mapped_public));
        let public: IpAddr = "2606:4700::1111".parse().unwrap();
        assert!(!forbidden_ip(&public));
    }

    #[test]
    fn forbidden_hostnames_cover_local_names() {
        for host in [
            "localhost",
            "PC.localhost",
            "router.local",
            "nas.home.arpa",
            "db.internal",
            "box.lan",
        ] {
            assert!(
                forbidden_hostname(host),
                "имя {host} обязано быть запрещено"
            );
        }
        assert!(!forbidden_hostname("imdb.com"));
        assert!(!forbidden_hostname("localhost.example.com"));
    }

    #[test]
    fn guard_rejects_private_hosts_before_any_connection() {
        let guard = UrlGuard::public();
        let url = reqwest::Url::parse("http://127.0.0.1:8765/page").unwrap();
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(guard.resolve(&url));
        assert!(
            result.is_err(),
            "loopback обязан запрещаться без соединения"
        );
    }

    #[test]
    fn normalize_adds_scheme_and_rejects_other_protocols() {
        let normalized = normalize_input_url("myanimelist.net/anime/16498").unwrap();
        assert_eq!(normalized.as_str(), "https://myanimelist.net/anime/16498");
        assert!(normalize_input_url("ftp://example.com/file").is_err());
        assert!(normalize_input_url("http://user:pass@example.com/").is_err());
        // Пустой хост отклоняется; «http:///path» по WHATWG получает хост
        // из пути — такой адрес отклонится позже на DNS-проверке.
        assert!(normalize_input_url("http://").is_err());
        assert!(normalize_input_url("http:///no-host").is_ok());
        // Порт проверяется не здесь, а в guard.resolve перед соединением.
        assert!(normalize_input_url("http://example.com:8080/page").is_ok());
        assert!(normalize_input_url("https://example.com/ok").is_ok());
    }

    #[test]
    fn entities_decode_numeric_and_named() {
        assert_eq!(decode_entities("Dune &amp; Sons"), "Dune & Sons");
        assert_eq!(decode_entities("Кино &#8212; ночь"), "Кино — ночь");
        assert_eq!(decode_entities("a&lt;b&gt;c"), "a<b>c");
        assert_eq!(decode_entities("Утро&nbsp;дня"), "Утро дня");
        assert_eq!(decode_entities("без сущностей"), "без сущностей");
        assert_eq!(
            decode_entities("мусор &unknown; остаётся"),
            "мусор &unknown; остаётся"
        );
    }

    #[test]
    fn clean_title_cuts_site_tail_derived_from_url_host() {
        assert_eq!(
            clean_title("Дюна | site.example", "www.site.example"),
            "Дюна"
        );
        assert_eq!(clean_title("Дюна — example.org", "example.org"), "Дюна");
        assert_eq!(
            // Хвост с именем домена — суффикс сайта (общее правило, без списков).
            clean_title("Дюна (2021) - Рецензии example.net", "example.net"),
            "Дюна (2021)"
        );
        // Хвост без упоминания домена не режется: название с дефисом цело.
        assert_eq!(
            clean_title("Человек-паук - Вдали от дома", "imdb.com"),
            "Человек-паук - Вдали от дома"
        );
        assert_eq!(
            clean_title("  Просто   пробелы  ", "example.com"),
            "Просто пробелы"
        );
    }

    #[test]
    fn type_hints_map_schema_and_og_types() {
        assert_eq!(item_type_hint(Some("Movie"), None), Some("movie"));
        assert_eq!(item_type_hint(Some("TVSeries"), None), Some("series"));
        assert_eq!(item_type_hint(Some("Book"), None), Some("book"));
        assert_eq!(item_type_hint(Some("VideoGame"), None), Some("game"));
        assert_eq!(item_type_hint(Some("BreadcrumbList"), None), None);
        assert_eq!(item_type_hint(None, Some("video.movie")), Some("movie"));
        assert_eq!(item_type_hint(None, Some("video.tv_show")), Some("series"));
        assert_eq!(item_type_hint(None, Some("book")), Some("book"));
        assert_eq!(item_type_hint(None, Some("website")), None);
    }

    #[test]
    fn year_extraction_from_iso_dates() {
        assert_eq!(year_from_date("2019-05-16"), Some(2019));
        assert_eq!(year_from_date("2019"), Some(2019));
        assert_eq!(year_from_date("16.05.2019"), None);
        assert_eq!(year_from_date("999"), None);
    }

    #[test]
    fn extract_og_page_with_attrs_in_any_order() {
        let html = "<html><head>\
            <meta charset=\"utf-8\">\
            <meta content=\"Интерстеллар\" property=\"og:title\">\
            <meta name=\"description\" content=\"Космическая экспедиция.\">\
            <meta property=\"og:image\" content='https://cdn.example/p.jpg'>\
            <meta property=\"og:type\" content=\"video.movie\">\
            <title>Какой-то сайт</title></head><body>текст</body></html>";
        let meta = extract_page_metadata(html, "https://example.com/page");
        assert_eq!(meta.title.as_deref(), Some("Интерстеллар"));
        assert_eq!(meta.description.as_deref(), Some("Космическая экспедиция."));
        assert_eq!(meta.image.as_deref(), Some("https://cdn.example/p.jpg"));
        assert_eq!(meta.item_type_hint, Some("movie"));
    }

    #[test]
    fn extract_json_ld_page_graph_and_types() {
        let html = "<html><head><title>SITE</title>\
            <script type=\"application/ld+json\">{\"@graph\":[\
              {\"@type\":\"BreadcrumbList\",\"itemListElement\":[]},\
              {\"@type\":\"TVSeries\",\"name\":\"Игра престолов\",\"datePublished\":\"2011-04-17\",\
               \"genre\":[\"Драма\",\"Фэнтези\"],\"image\":{\"url\":\"https://cdn/x.jpg\"}}]}</script>\
            </head><body></body></html>";
        let meta = extract_page_metadata(html, "https://example.com/show");
        assert_eq!(meta.title.as_deref(), Some("Игра престолов"));
        assert_eq!(meta.item_type_hint, Some("series"));
        assert_eq!(meta.year, Some(2011));
        assert_eq!(meta.image.as_deref(), Some("https://cdn/x.jpg"));
        assert_eq!(
            meta.genres,
            vec!["Драма".to_string(), "Фэнтези".to_string()]
        );
    }

    #[test]
    fn extract_page_without_any_metadata_yields_nothing() {
        let html = "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html\"></head><body>текст без метаданных</body></html>";
        let meta = extract_page_metadata(html, "https://example.com/x");
        assert!(meta.title.is_none());
        assert!(meta.description.is_none());
        assert!(meta.image.is_none());
        assert!(meta.item_type_hint.is_none());
    }

    #[test]
    fn broken_json_ld_does_not_break_extraction() {
        let html = "<html><head>\
            <script type=\"application/ld+json\">{\"@type\": broken</script>\
            <meta property=\"og:title\" content=\"Клаус\">\
            </head></html>";
        let meta = extract_page_metadata(html, "https://example.com/k");
        assert_eq!(meta.title.as_deref(), Some("Клаус"));
    }

    #[test]
    fn attr_value_supports_single_quotes_and_unquoted() {
        let tag = "<meta content='одинарные' property=og:title>";
        let lower = tag.to_ascii_lowercase();
        assert_eq!(attr_value(tag, &lower, "content"), Some("одинарные"));
        assert_eq!(attr_value(tag, &lower, "property"), Some("og:title"));
    }
}
