//! Сетевые ошибки не должны раскрывать параметры запроса (api_key TMDB)
//! в сообщениях для интерфейса: reqwest включает полный URL в текст
//! ошибки, поэтому конвертация обязана использовать without_url().

use myshelf_core::error::MyShelfError;

#[tokio::test]
async fn connect_error_does_not_leak_api_key() {
    // Порт 1 практически всегда закрыт: connection refused без сети наружу.
    let client = reqwest::Client::new();
    let err = client
        .get("http://127.0.0.1:1/search/movie?api_key=SECRET_KEY_123&query=test")
        .send()
        .await
        .expect_err("соединение с закрытым портом должно оборваться");
    let mapped: MyShelfError = err.into();
    let message = mapped.to_string();
    assert!(!message.contains("SECRET_KEY_123"), "ключ утёк: {message}");
    assert!(!message.is_empty());
}

#[tokio::test]
async fn broken_response_error_does_not_leak_api_key() {
    // Локальный сервер принимает соединение и закрывает его без ответа:
    // reqwest возвращает ошибку разбора, содержащую полный URL.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            drop(stream);
        }
    });
    let client = reqwest::Client::new();
    let url = format!("http://{addr}/search/movie?api_key=SECRET_KEY_456&query=test");
    let err = client
        .get(&url)
        .send()
        .await
        .expect_err("ответа нет — запрос должен завершиться ошибкой");
    let mapped: MyShelfError = err.into();
    let message = mapped.to_string();
    assert!(!message.contains("SECRET_KEY_456"), "ключ утёк: {message}");
    assert!(!message.is_empty());
    server.join().unwrap();
}
