//! Тесты Этапа C: предпочтения по типам медиа, нежелательные жанры,
//! явная обратная связь (понравилось / не понравилось / хочу позже /
//! не предлагать подобное / скрыть), веса факторов.
//!
//! Ключевое правило ТЗ: вкусы по типам раздельны — алгоритм не переносит
//! жанровые предпочтения между категориями автоматически.

use myshelf_core::dto::{ItemPayload, RecommendationContext};
use myshelf_core::repository::Repository;
use serde_json::json;

fn repo() -> Repository {
    Repository::open_in_memory().unwrap()
}

fn item(title: &str, kind: &str, genres: &[&str]) -> ItemPayload {
    ItemPayload {
        title: Some(title.into()),
        item_type: Some(kind.into()),
        genres: Some(genres.iter().map(|s| s.to_string()).collect()),
        status: Some("want".into()),
        priority: Some(2),
        runtime: Some(Some(100)),
        ..Default::default()
    }
}

/// Per-type предпочтения не переносятся между типами: любимая «Драма»
/// в книгах поднимает книги, но не фильмы (если для кино задано другое).
#[test]
fn per_type_genres_override_global_only_for_their_type() {
    let r = repo();
    r.update_preferences(&json!({
        "typeGenres": {
            "book": { "liked": ["Драма"], "disliked": ["Комедия"] },
            "movie": { "liked": ["Комедия"], "disliked": ["Драма"] }
        }
    }))
    .unwrap();
    let book = r
        .create_item(&item("Тяжёлая книга", "book", &["Драма"]))
        .unwrap();
    let movie = r
        .create_item(&item("Лёгкий фильм", "movie", &["Комедия"]))
        .unwrap();
    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let book_rec = recs.iter().find(|x| x.id == book.id).unwrap();
    let movie_rec = recs.iter().find(|x| x.id == movie.id).unwrap();
    let book_score = book_rec.recommendation_score.unwrap();
    let movie_score = movie_rec.recommendation_score.unwrap();
    assert!(
        book_score >= 25.0,
        "книга получила жанровый бонус: {book_score}"
    );
    assert!(
        movie_score >= 25.0,
        "фильм получил жанровый бонус: {movie_score}"
    );

    // А фильм с жанром «Драма» получит штраф именно в кино.
    let drama_movie = r
        .create_item(&item("Серьёзный фильм", "movie", &["Драма"]))
        .unwrap();
    let recs2 = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let drama_rec = recs2.iter().find(|x| x.id == drama_movie.id).unwrap();
    assert!(
        drama_rec.recommendation_score.unwrap() + 18.0 <= movie_score + 0.5,
        "штраф за нежелательный жанр кино применился"
    );
}

/// Глобальные нежелательные жанры штрафуются во всех типах, где нет
/// собственных per-type настроек.
#[test]
fn global_disliked_genres_penalize() {
    let r = repo();
    r.update_preferences(&json!({ "dislikedGenres": ["Ужасы"] }))
        .unwrap();
    let horror = r.create_item(&item("Хоррор", "movie", &["Ужасы"])).unwrap();
    let drama = r.create_item(&item("Драма", "movie", &["Драма"])).unwrap();
    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let horror_score = recs
        .iter()
        .find(|x| x.id == horror.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    let drama_score = recs
        .iter()
        .find(|x| x.id == drama.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    assert!(
        drama_score > horror_score,
        "нежелательный жанр понижает запись"
    );
}

/// «Не показывать это произведение повторно» исключает запись из подборки;
/// возврат через unhide снова делает её кандидатом.
#[test]
fn hidden_item_excluded_until_unhidden() {
    let r = repo();
    let a = r
        .create_item(&item("Скрыть меня", "movie", &["Драма"]))
        .unwrap();
    let b = r
        .create_item(&item("Останусь", "movie", &["Драма"]))
        .unwrap();
    r.set_item_feedback(&a.id, "hidden").unwrap();
    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    assert!(recs.iter().all(|x| x.id != a.id), "скрытая не показывается");
    assert!(recs.iter().any(|x| x.id == b.id));
    assert!(r.hidden_item_ids().unwrap().contains(&a.id));
    r.unhide_item(&a.id).unwrap();
    let recs2 = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    assert!(
        recs2.iter().any(|x| x.id == a.id),
        "после снятия скрытия запись вернулась"
    );
}

/// «Не предлагать подобное» добавляет жанры записи в нежелательные —
/// жанр реально попадает в настройки, и подборка это учитывает.
#[test]
fn dislike_similar_adds_genres_to_disliked() {
    let r = repo();
    let a = r
        .create_item(&item("Слэшер", "movie", &["Ужасы", "Триллер"]))
        .unwrap();
    r.set_item_feedback(&a.id, "dislike_similar").unwrap();
    let prefs = r.get_preferences().unwrap();
    assert!(prefs.disliked_genres.iter().any(|g| g.as_str() == "Ужасы"));
    assert!(prefs
        .disliked_genres
        .iter()
        .any(|g| g.as_str() == "Триллер"));
    // Событие записано с дедупликацией: повторный жест не задваивает.
    r.set_item_feedback(&a.id, "dislike_similar").unwrap();
    let prefs2 = r.get_preferences().unwrap();
    assert_eq!(
        prefs2
            .disliked_genres
            .iter()
            .filter(|g| g.as_str() == "Ужасы")
            .count(),
        1,
        "жанр не задваивается"
    );
}

/// liked/disliked влияют на историю: похожие записи поднимаются/опускаются.
#[test]
fn feedback_likes_and_dislikes_affect_history() {
    let r = repo();
    let base = r
        .create_item(&item("База", "movie", &["Фантастика"]))
        .unwrap();
    r.set_item_feedback(&base.id, "liked").unwrap();
    let similar = r
        .create_item(&item("Похожее", "movie", &["Фантастика"]))
        .unwrap();
    let other = r.create_item(&item("Другое", "book", &["Ужасы"])).unwrap();
    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let similar_score = recs
        .iter()
        .find(|x| x.id == similar.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    let other_score = recs
        .iter()
        .find(|x| x.id == other.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    assert!(
        similar_score > other_score,
        "«понравилось» подняло жанрово похожую запись ({similar_score} vs {other_score})"
    );

    // «Не понравилось» опускает жанрово похожие.
    r.set_item_feedback(&similar.id, "disliked").unwrap();
    let disliked_similar = r
        .create_item(&item("Ещё похоже", "movie", &["Фантастика"]))
        .unwrap();
    let recs2 = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let disliked_score = recs2
        .iter()
        .find(|x| x.id == disliked_similar.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    assert!(
        disliked_score < similar_score,
        "«не понравилось» понизило похожую запись"
    );
}

/// «Хочу позже» — временный штраф без смены статуса, затухает со временем.
#[test]
fn want_later_defers_without_status_change() {
    let r = repo();
    let a = r.create_item(&item("Позже", "movie", &["Драма"])).unwrap();
    let before = r.get_item(&a.id).unwrap().status;
    r.set_item_feedback(&a.id, "want_later").unwrap();
    let after = r.get_item(&a.id).unwrap();
    assert_eq!(before, "want", "статус не меняется");
    assert_eq!(after.status, "want");
    // Событие want_later записано ровно один раз при повторе жеста.
    r.set_item_feedback(&a.id, "want_later").unwrap();
    let events = r
        .list_actions_for_item(&a.id)
        .unwrap()
        .into_iter()
        .filter(|a| a.action_type == "want_later")
        .count();
    assert_eq!(events, 1, "дедуп повторных нажатий");
}

/// Веса факторов: обнуление жанрового веса убирает жанровый бонус.
#[test]
fn weights_scale_factors() {
    let r = repo();
    r.update_preferences(&json!({ "favoriteGenres": ["Фантастика"] }))
        .unwrap();
    let sci = r
        .create_item(&item("Фантастика", "movie", &["Фантастика"]))
        .unwrap();
    let baseline = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap()
        .iter()
        .find(|x| x.id == sci.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    r.update_preferences(&json!({
        "recommendationWeights": { "genre": 0.0, "history": 1.0, "time": 1.0,
            "favoriteType": 1.0, "priority": 1.0, "mood": 1.0 }
    }))
    .unwrap();
    let zeroed = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap()
        .iter()
        .find(|x| x.id == sci.id)
        .unwrap()
        .recommendation_score
        .unwrap();
    assert!(
        zeroed < baseline,
        "вес жанра 0 убрал жанровый бонус ({baseline} → {zeroed})"
    );
    // Clamp: значения вне 0..2 приводятся к границе, а не ломают подборку.
    r.update_preferences(&json!({
        "recommendationWeights": { "genre": 99.0 }
    }))
    .unwrap();
    assert_eq!(
        r.get_preferences()
            .unwrap()
            .recommendation_weights
            .unwrap()
            .genre,
        2.0
    );
}

/// Причина «похоже на то, что ты высоко оценивал» появляется только когда
/// вклад истории реально высокий (не выдумывается).
#[test]
fn history_reason_only_from_real_breakdown() {
    let r = repo();
    for title in ["Первый", "Второй", "Третий"] {
        let rated = r.create_item(&item(title, "movie", &["Детектив"])).unwrap();
        r.rate_item(&rated.id, 10, None).unwrap();
    }
    let candidate = r
        .create_item(&ItemPayload {
            title: Some("Новый детектив".into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Детектив".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        })
        .unwrap();
    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let rec = recs.iter().find(|x| x.id == candidate.id).unwrap();
    assert_eq!(
        rec.reason.as_deref(),
        Some("Похоже на то, что ты высоко оценивал"),
        "причина подтверждена расчётом"
    );
}

/// Франшизный сигнал (Этап E): часть франшизы с начатой частью поднимается
/// с честной причиной «Продолжает начатую франшизу».
#[test]
fn franchise_continue_signal() {
    let r = repo();
    let part1 = r
        .create_item(&item("Цикл, часть 1", "movie", &["Фантастика"]))
        .unwrap();
    let part2 = r
        .create_item(&item("Цикл, часть 2", "movie", &["Фантастика"]))
        .unwrap();
    let franchise = r
        .create_franchise(&myshelf_core::dto::FranchiseInput {
            title: "Цикл".into(),
            description: None,
            cover: None,
            order_mode: None,
        })
        .unwrap();
    r.add_item_to_franchise(&franchise.id, &part1.id, None)
        .unwrap();
    r.add_item_to_franchise(&franchise.id, &part2.id, None)
        .unwrap();
    // Пользователь начал первую часть.
    r.start_item(&part1.id, None).unwrap();

    let recs = r
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let rec = recs.iter().find(|x| x.id == part2.id).unwrap();
    assert_eq!(
        rec.reason.as_deref(),
        Some("Продолжает начатую франшизу"),
        "причина из реального франшизного сигнала"
    );

    // Без начатых частей, но с высоко оценённой — другая причина.
    let r2 = repo();
    let a = r2
        .create_item(&item("Часть А", "movie", &["Драма"]))
        .unwrap();
    let b = r2
        .create_item(&item("Часть Б", "movie", &["Драма"]))
        .unwrap();
    let fr2 = r2
        .create_franchise(&myshelf_core::dto::FranchiseInput {
            title: "Дилогия".into(),
            description: None,
            cover: None,
            order_mode: None,
        })
        .unwrap();
    r2.add_item_to_franchise(&fr2.id, &a.id, None).unwrap();
    r2.add_item_to_franchise(&fr2.id, &b.id, None).unwrap();
    r2.complete_item(&a.id).unwrap();
    r2.rate_item(&a.id, 9, None).unwrap();
    let recs2 = r2
        .recommendations(&RecommendationContext::default(), 8)
        .unwrap();
    let rec2 = recs2.iter().find(|x| x.id == b.id).unwrap();
    assert_eq!(
        rec2.reason.as_deref(),
        Some("Часть франшизы, которая тебе понравилась")
    );
}
