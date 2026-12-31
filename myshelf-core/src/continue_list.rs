//! Раздел «Продолжить» (Этап B): незавершённые произведения всех типов
//! с актуальным прогрессом и датой последнего взаимодействия.
//!
//! В список попадают записи в статусах `in_progress` и `paused`, а также
//! игры с незавершённым статусом прохождения. Завершённые, брошенные
//! и отложенные в обычный список продолжения не включаются (брошенные —
//! через раздел библиотеки, отложенные вернутся рекомендации).

use crate::dto::{ContinueEntry, MediaItem};
use crate::error::Result;
use crate::repository::Repository;

impl Repository {
    /// Незавершённые произведения, новые по взаимодействию сверху.
    /// Сортировка: последнее взаимодействие раньше — выше (пользователь
    /// продолжает то, с чем недавно работал).
    pub fn continue_items(&self) -> Result<Vec<ContinueEntry>> {
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let mut entries: Vec<ContinueEntry> = items
            .iter()
            .filter(|item| continue_worthy(item))
            .map(|item| ContinueEntry {
                item: item.clone(),
                progress_percent: progress_percent(item),
                progress_summary: progress_summary(item),
                last_interaction_at: item
                    .last_interaction_at
                    .clone()
                    .or_else(|| item.updated_at.clone())
                    .or_else(|| Some(item.added_at.clone())),
            })
            .collect();
        entries.sort_by(|a, b| {
            b.last_interaction_at
                .cmp(&a.last_interaction_at)
                .then_with(|| a.item.title.cmp(&b.item.title))
        });
        Ok(entries)
    }
}

/// Статус библиотеки важнее старого прогресса. Для игр из «Хочу»
/// также учитываем уже начатое прохождение.
fn continue_worthy(item: &MediaItem) -> bool {
    match item.status.as_str() {
        "in_progress" | "paused" => true,
        "want" if item.item_type == "game" => matches!(
            item.progress
                .as_ref()
                .and_then(|p| p.get("playStatus"))
                .and_then(|v| v.as_str()),
            Some("playing") | Some("on_hold")
        ),
        _ => false,
    }
}

/// Честный процент прогресса: только из реально известных данных.
/// Не выдумываем процент для игр и фильмов.
fn progress_percent(item: &MediaItem) -> Option<i64> {
    let progress = item.progress.as_ref()?;
    match item.item_type.as_str() {
        "book" => progress
            .get("percent")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                let page = progress.get("page").and_then(|v| v.as_i64())?;
                let total = item.pages?;
                if total > 0 {
                    Some(((page * 100) / total).clamp(0, 100))
                } else {
                    None
                }
            }),
        "manga" => {
            let chapter = progress.get("chapter").and_then(|v| v.as_i64())?;
            let total = item.total_chapters?;
            if total > 0 {
                Some(((chapter * 100) / total).clamp(0, 100))
            } else {
                None
            }
        }
        "series" | "anime" => {
            let episode = progress.get("episode").and_then(|v| v.as_i64())?;
            let total = item.total_episodes?;
            if total > 0 {
                Some(((episode * 100) / total).clamp(0, 100))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Краткая человекочитаемая сводка прогресса по типу медиа.
/// Числа — только фактически сохранённые значения.
fn progress_summary(item: &MediaItem) -> String {
    let progress = item.progress.clone().unwrap_or_default();
    let field = |key: &str| progress.get(key).and_then(|v| v.as_i64());
    let text = |key: &str| {
        progress
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    match item.item_type.as_str() {
        "movie" => {
            if progress.get("watched").and_then(|v| v.as_bool()) == Some(true) {
                let replays = field("replays").unwrap_or(0);
                if replays > 0 {
                    format!("Просмотрен · +{} повторов", replays)
                } else {
                    "Просмотрен".into()
                }
            } else {
                "Не просмотрен".into()
            }
        }
        "series" => {
            let season = field("season").unwrap_or(1);
            let episode = field("episode").unwrap_or(1);
            match (field("episodesWatched"), item.total_episodes) {
                (Some(watched), Some(total)) => {
                    format!(
                        "Сезон {} · серия {} · всего серий {}/{}",
                        season, episode, watched, total
                    )
                }
                _ => format!("Сезон {} · серия {}", season, episode),
            }
        }
        "anime" => {
            let season = field("season").unwrap_or(1);
            let episode = field("episode").unwrap_or(1);
            let tail = if progress.get("seasonCompleted").and_then(|v| v.as_bool()) == Some(true) {
                " · сезон завершён"
            } else {
                ""
            };
            format!("Сезон {} · серия {}{}", season, episode, tail)
        }
        "manga" => {
            let chapter = field("chapter");
            let volume = field("volume");
            match (chapter, volume) {
                (Some(c), Some(v)) => format!("Том {} · глава {}", v, c),
                (Some(c), None) => format!("Глава {}", c),
                (None, Some(v)) => format!("Том {}", v),
                (None, None) => "Читается".into(),
            }
        }
        "book" => {
            if let Some(page) = field("page") {
                match item.pages {
                    Some(total) => format!("Страница {} из {}", page, total),
                    None => format!("Страница {}", page),
                }
            } else if let Some(percent) = field("percent") {
                format!("{}% прочитано", percent)
            } else {
                "Читается".into()
            }
        }
        "game" => {
            let status = text("playStatus").unwrap_or_else(|| "playing".into());
            let label = match status.as_str() {
                "playing" => "Проходится",
                "on_hold" => "Приостановлена",
                "completed" => "Пройдена",
                "completed_100" => "Пройдена на 100%",
                "abandoned" => "Заброшена",
                _ => "Не начата",
            };
            match text("note") {
                Some(note) if !note.trim().is_empty() => format!("{} · {}", label, note),
                _ => label.into(),
            }
        }
        "video" => {
            if progress.get("watched").and_then(|v| v.as_bool()) == Some(true) {
                "Просмотрено".into()
            } else {
                "Не просмотрено".into()
            }
        }
        _ => "В процессе".into(),
    }
}

#[cfg(test)]
pub mod tests {
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;
    use serde_json::json;

    fn payload(title: &str, kind: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some(kind.into()),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    #[test]
    fn old_game_progress_does_not_override_library_status() {
        let repo = repo_with(|_| {});
        let mut game = repo.create_item(&payload("Игра", "game")).unwrap();
        for progress in ["playing", "on_hold"] {
            game.progress = Some(json!({"playStatus": progress}));
            for status in ["completed", "dropped", "deferred"] {
                game.status = status.into();
                assert!(!super::continue_worthy(&game), "{status} / {progress}");
            }
            game.status = "want".into();
            assert!(super::continue_worthy(&game));
        }
    }

    /// Этап B: список продолжения содержит незавершённое по всем типам
    /// и не содержит завершённое/брошенное/отложенное.
    #[test]
    fn continue_list_includes_unfinished_excludes_finished() {
        let repo = repo_with(|repo| {
            let series = repo.create_item(&payload("Сериал", "series")).unwrap();
            repo.start_item(&series.id, None).unwrap();
            repo.update_progress(&series.id, json!({"season": 1, "episode": 4}))
                .unwrap();

            let book = repo.create_item(&payload("Книга", "book")).unwrap();
            repo.start_item(&book.id, None).unwrap();
            repo.update_progress(&book.id, json!({"page": 42})).unwrap();

            let game = repo.create_item(&payload("Игра", "game")).unwrap();
            repo.update_progress(
                &game.id,
                json!({"playStatus": "playing", "hoursPlayed": 3.0}),
            )
            .unwrap();
            repo.set_item_status(&game.id, "in_progress", None).unwrap();

            let done = repo.create_item(&payload("Завершён", "movie")).unwrap();
            repo.complete_item(&done.id).unwrap();

            let dropped = repo.create_item(&payload("Брошен", "manga")).unwrap();
            repo.set_item_status(&dropped.id, "dropped", None).unwrap();

            let snoozed = repo.create_item(&payload("Отложен", "movie")).unwrap();
            repo.snooze_item(&snoozed.id, None).unwrap();

            let paused = repo.create_item(&payload("На паузе", "anime")).unwrap();
            repo.set_item_status(&paused.id, "in_progress", None)
                .unwrap();
            repo.set_item_status(&paused.id, "paused", None).unwrap();
        });
        let entries = repo.continue_items().unwrap();
        let titles: Vec<&str> = entries.iter().map(|e| e.item.title.as_str()).collect();
        assert!(titles.contains(&"Сериал"));
        assert!(titles.contains(&"Книга"));
        assert!(titles.contains(&"Игра"));
        assert!(titles.contains(&"На паузе"), "paused тоже продолжается");
        assert!(!titles.contains(&"Завершён"), "завершённые не включаются");
        assert!(!titles.contains(&"Брошен"), "брошенные не включаются");
        assert!(!titles.contains(&"Отложен"), "отложенные не включаются");
    }

    /// Этап B: сводка прогресса честная — только известные значения;
    /// процент считается только когда есть знаменатель.
    #[test]
    fn continue_entries_summaries_and_percent() {
        let repo = repo_with(|repo| {
            let series = repo
                .create_item(&ItemPayload {
                    title: Some("Сериал".into()),
                    item_type: Some("series".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    total_episodes: Some(Some(10)),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(
                &series.id,
                json!({"season": 1, "episode": 4, "episodesWatched": 4}),
            )
            .unwrap();

            let book = repo
                .create_item(&ItemPayload {
                    title: Some("Книга".into()),
                    item_type: Some("book".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    pages: Some(Some(200)),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(&book.id, json!({"page": 100}))
                .unwrap();

            let game = repo
                .create_item(&ItemPayload {
                    title: Some("Игра".into()),
                    item_type: Some("game".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(
                &game.id,
                json!({"playStatus": "playing", "note": "Второй акт"}),
            )
            .unwrap();
        });
        let entries = repo.continue_items().unwrap();
        let by_title = |t: &str| {
            entries
                .iter()
                .find(|e| e.item.title == t)
                .unwrap_or_else(|| panic!("нет {}", t))
        };
        let series = by_title("Сериал");
        assert_eq!(series.progress_percent, Some(40));
        assert!(series.progress_summary.contains("серия 4"));
        assert!(series.progress_summary.contains("4/10"));

        let book = by_title("Книга");
        assert_eq!(book.progress_percent, Some(50));
        assert!(book.progress_summary.contains("100 из 200"));

        let game = by_title("Игра");
        assert_eq!(
            game.progress_percent, None,
            "у игры процент не выдумывается"
        );
        assert!(game.progress_summary.contains("Проходится"));
        assert!(game.progress_summary.contains("Второй акт"));
    }

    /// Этап B: сортировка по последнему взаимодействию — недавнее сверху.
    #[test]
    fn continue_entries_sorted_by_last_interaction() {
        let repo = repo_with(|repo| {
            let older = repo.create_item(&payload("Старее", "book")).unwrap();
            repo.start_item(&older.id, None).unwrap();
            repo.update_progress(&older.id, json!({"page": 5})).unwrap();
            // Состариваем взаимодействие.
            repo.conn()
                .execute(
                    "UPDATE media_items SET last_interaction_at = '2026-01-01T00:00:00Z'
                     WHERE id = ?1",
                    [&older.id],
                )
                .unwrap();
            let newer = repo.create_item(&payload("Новее", "book")).unwrap();
            repo.start_item(&newer.id, None).unwrap();
        });
        let entries = repo.continue_items().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].item.title, "Новее");
        assert!(entries[0].last_interaction_at >= entries[1].last_interaction_at);
    }
}
