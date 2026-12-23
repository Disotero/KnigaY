//! Личная статистика (Этап F): честные показатели за периоды
//! месяц / квартал / год / всё время + годовой итог.
//!
//! Правило ТЗ: никаких фиктивных часов и выдуманных значений. Время считается
//! только из действительно известных данных — runtime просмотренных фильмов
//! и видео, пользовательские часы игр; книги и манга без пользовательской
//! оценки длительности время не порождают. Число глав манги — честная
//! аппроксимация последовательного чтения по максимальной достигнутой главе
//! (в интерфейсе подписана как таковая).

use crate::actions::action_type;
use crate::dto::{MediaItem, StatsDetailed, StatsGenreCount, StatsMonthPoint};
use crate::error::Result;
use crate::repository::Repository;
use chrono::{Datelike, NaiveDate, Utc};
use std::collections::HashMap;

/// Границы периода: [включительно, исключительно).
pub struct PeriodRange {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Метка периода для UI.
    pub label: String,
}

/// Диапазон периода по метке и опорной дате (по умолчанию — сегодня UTC).
pub fn period_range(kind: &str, reference: Option<NaiveDate>) -> Result<PeriodRange> {
    let today = reference.unwrap_or_else(|| Utc::now().date_naive());
    match kind {
        "month" => {
            let from = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            let (next_year, next_month) = if today.month() == 12 {
                (today.year() + 1, 1)
            } else {
                (today.year(), today.month() + 1)
            };
            let to = NaiveDate::from_ymd_opt(next_year, next_month, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            Ok(PeriodRange {
                from,
                to,
                label: format!("{:02}.{}", today.month(), today.year()),
            })
        }
        "quarter" => {
            let quarter_start_month = (today.month0() / 3) * 3 + 1;
            let from = NaiveDate::from_ymd_opt(today.year(), quarter_start_month, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            let (next_year, next_month) = if quarter_start_month == 10 {
                (today.year() + 1, 1)
            } else {
                (today.year(), quarter_start_month + 3)
            };
            let to = NaiveDate::from_ymd_opt(next_year, next_month, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            Ok(PeriodRange {
                from,
                to,
                label: format!("Q{} {}", (today.month0() / 3) + 1, today.year()),
            })
        }
        "year" => {
            let from = NaiveDate::from_ymd_opt(today.year(), 1, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            let to = NaiveDate::from_ymd_opt(today.year() + 1, 1, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            Ok(PeriodRange {
                from,
                to,
                label: format!("{}", today.year()),
            })
        }
        "all" => {
            let from = NaiveDate::from_ymd_opt(2000, 1, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            let to = NaiveDate::from_ymd_opt(today.year() + 1, 1, 1)
                .ok_or_else(|| crate::error::MyShelfError::Validation("битая дата".into()))?;
            Ok(PeriodRange {
                from,
                to,
                label: "Всё время".into(),
            })
        }
        _ => Err(crate::error::MyShelfError::Validation(format!(
            "Неизвестный период: {kind} (month/quarter/year/all)"
        ))),
    }
}

fn ts_in_range(ts: &str, range: &PeriodRange) -> Option<NaiveDate> {
    let date = chrono::DateTime::parse_from_rfc3339(ts).ok()?.date_naive();
    if date >= range.from && date < range.to {
        Some(date)
    } else {
        None
    }
}

impl Repository {
    /// Развёрнутая статистика за период (Этап F).
    pub fn stats_detailed(&self, period: &str) -> Result<StatsDetailed> {
        let range = period_range(period, None)?;
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let actions = self.list_actions(50_000)?;
        let by_id: HashMap<&str, &MediaItem> = items.iter().map(|i| (i.id.as_str(), i)).collect();

        // --- Завершения в периоде: событие `completed` по каждой записи ---
        let mut completed_by_type: HashMap<String, i64> = HashMap::new();
        let mut completed_ids: Vec<&str> = Vec::new();
        let mut completion_months: HashMap<String, i64> = HashMap::new();
        for action in &actions {
            if action.action_type != action_type::COMPLETED {
                continue;
            }
            let Some(item_id) = action.item_id.as_deref() else {
                continue;
            };
            let Some(day) = ts_in_range(&action.created_at, &range) else {
                continue;
            };
            let Some(item) = by_id.get(item_id) else {
                continue;
            };
            *completed_by_type.entry(item.item_type.clone()).or_insert(0) += 1;
            *completion_months
                .entry(format!("{:04}-{:02}", day.year(), day.month()))
                .or_insert(0) += 1;
            if !completed_ids.contains(&item_id) {
                completed_ids.push(item_id);
            }
        }

        // --- Просмотренные фильмы (watched) и их известное время ---
        let mut watched_movies = 0i64;
        let mut movie_minutes = 0i64;
        for item in &items {
            if item.item_type != "movie" {
                continue;
            }
            let watched = item
                .progress
                .as_ref()
                .and_then(|p| p.get("watched"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || item.status == "completed";
            if !watched {
                continue;
            }
            // Фильм попадает в период по completed_at (или watchedAt, если он есть).
            let ts = item
                .completed_at
                .as_deref()
                .or_else(|| {
                    item.progress
                        .as_ref()
                        .and_then(|p| p.get("watchedAt"))
                        .and_then(|v| v.as_str())
                })
                .unwrap_or(item.added_at.as_str());
            if ts_in_range(ts, &range).is_some() {
                watched_movies += 1;
                let replays = item
                    .progress
                    .as_ref()
                    .and_then(|p| p.get("replays"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if let Some(runtime) = item.runtime.filter(|r| *r > 0) {
                    movie_minutes += runtime * (1 + replays);
                }
            }
        }

        // --- Видео: просмотрено в периоде, известное время ---
        let mut watched_videos = 0i64;
        let mut video_minutes = 0i64;
        for item in &items {
            if item.item_type != "video" {
                continue;
            }
            let watched = item
                .progress
                .as_ref()
                .and_then(|p| p.get("watched"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || item.status == "completed";
            if !watched {
                continue;
            }
            let ts = item
                .completed_at
                .as_deref()
                .or_else(|| {
                    item.progress
                        .as_ref()
                        .and_then(|p| p.get("watchedAt"))
                        .and_then(|v| v.as_str())
                })
                .unwrap_or(item.added_at.as_str());
            if ts_in_range(ts, &range).is_some() {
                watched_videos += 1;
                if let Some(runtime) = item.runtime.filter(|r| *r > 0) {
                    video_minutes += runtime;
                }
            }
        }

        // --- Игры: завершения в периоде и известные пользовательские часы ---
        let mut games_completed = 0i64;
        let mut game_hours = 0.0f64;
        for item in &items {
            if item.item_type != "game" {
                continue;
            }
            let play_status = item
                .progress
                .as_ref()
                .and_then(|p| p.get("playStatus"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let finished =
                item.status == "completed" || matches!(play_status, "completed" | "completed_100");
            if finished {
                let ts = item
                    .completed_at
                    .as_deref()
                    .or_else(|| {
                        item.progress
                            .as_ref()
                            .and_then(|p| p.get("completedAt"))
                            .and_then(|v| v.as_str())
                    })
                    .unwrap_or(item.added_at.as_str());
                if ts_in_range(ts, &range).is_some() {
                    games_completed += 1;
                }
            }
            // Часы считаются только указанные пользователем.
            if let Some(hours) = item
                .progress
                .as_ref()
                .and_then(|p| p.get("hoursPlayed"))
                .and_then(|v| v.as_f64())
            {
                // В период — игры, завершённые в нём (их часы относятся к периоду),
                // либо для периода "all" — все часы всех игр.
                let ts = item
                    .completed_at
                    .as_deref()
                    .unwrap_or(item.added_at.as_str());
                if period == "all" || ts_in_range(ts, &range).is_some() {
                    game_hours += hours;
                }
            }
        }

        // --- Главы манги: честная аппроксимация по максимальной достигнутой главе ---
        let manga_chapters = self.manga_chapters_in_range(&range, &by_id)?;

        // --- Книги: завершённые в периоде ---
        let books_finished = *completed_by_type.get("book").unwrap_or(&0);

        // --- Распределение по жанрам: по завершениям периода и по библиотеке ---
        let mut genre_in_period: HashMap<String, i64> = HashMap::new();
        for id in &completed_ids {
            if let Some(item) = by_id.get(id) {
                for genre in &item.genres {
                    *genre_in_period.entry(genre.clone()).or_insert(0) += 1;
                }
            }
        }
        let mut genre_distribution: Vec<StatsGenreCount> = genre_in_period
            .into_iter()
            .map(|(genre, count)| StatsGenreCount { genre, count })
            .collect();
        genre_distribution
            .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.genre.cmp(&b.genre)));

        // --- Динамика оценок: события `rated` по месяцам ---
        let mut ratings: HashMap<String, Vec<i64>> = HashMap::new();
        for action in &actions {
            if action.action_type != action_type::RATED {
                continue;
            }
            let Some(day) = ts_in_range(&action.created_at, &range) else {
                continue;
            };
            let Some(rating) = action
                .value
                .as_ref()
                .and_then(|v| v.get("rating"))
                .and_then(|r| r.as_i64())
            else {
                continue;
            };
            ratings
                .entry(format!("{:04}-{:02}", day.year(), day.month()))
                .or_default()
                .push(rating);
        }
        let rating_values: Vec<i64> = ratings.values().flatten().copied().collect();
        let mut rating_dynamics: Vec<StatsMonthPoint> = ratings
            .into_iter()
            .map(|(month, values)| StatsMonthPoint {
                month,
                count: values.len() as i64,
                average: Some(values.iter().sum::<i64>() as f64 / values.len() as f64),
                completions: None,
            })
            .collect();
        // Активность завершений в те же точки месяцев.
        for point in &mut rating_dynamics {
            point.completions = completion_months.get(&point.month).copied();
        }
        for (month, count) in &completion_months {
            if !rating_dynamics.iter().any(|p| &p.month == month) {
                rating_dynamics.push(StatsMonthPoint {
                    month: month.clone(),
                    count: 0,
                    average: None,
                    completions: Some(*count),
                });
            }
        }
        rating_dynamics.sort_by(|a, b| a.month.cmp(&b.month));

        // --- Известное время по типам ---
        let mut time_by_type: HashMap<String, i64> = HashMap::new();
        if movie_minutes > 0 {
            time_by_type.insert("movie".into(), movie_minutes);
        }
        if video_minutes > 0 {
            time_by_type.insert("video".into(), video_minutes);
        }
        if game_hours > 0.0 {
            time_by_type.insert("game".into(), (game_hours * 60.0).round() as i64);
        }

        // --- Годовой итог: любимый жанр и тип периода ---
        let top_genre = genre_distribution.first().map(|g| g.genre.clone());
        let top_type = completed_by_type
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
            .map(|(t, _)| t.clone());
        let total_completed: i64 = completed_by_type.values().sum();
        let rated_in_period: Vec<i64> = rating_values.clone();
        let average_rating = if rated_in_period.is_empty() {
            None
        } else {
            Some(rated_in_period.iter().copied().sum::<i64>() as f64 / rated_in_period.len() as f64)
        };

        let completed_by_type: std::collections::BTreeMap<String, i64> =
            completed_by_type.into_iter().collect();
        let time_by_type: std::collections::BTreeMap<String, i64> =
            time_by_type.into_iter().collect();
        Ok(StatsDetailed {
            period: range.label,
            completed_by_type,
            watched_movies,
            watched_videos,
            games_completed,
            books_finished,
            manga_chapters,
            genre_distribution,
            rating_dynamics,
            time_by_type,
            total_completed,
            top_genre,
            top_type,
            average_rating,
        })
    }

    /// Главы манги за период: по каждой манге — рост максимальной достигнутой
    /// главы от базового значения до периода. Честная аппроксимация
    /// последовательного чтения; базой служит прогресс до начала периода.
    fn manga_chapters_in_range(
        &self,
        range: &PeriodRange,
        by_id: &HashMap<&str, &MediaItem>,
    ) -> Result<i64> {
        let mut stmt = self.conn().prepare(
            "SELECT item_id, to_json, changed_at FROM progress_history ORDER BY changed_at ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut peak_before: HashMap<String, i64> = HashMap::new();
        let mut peak_in: HashMap<String, i64> = HashMap::new();
        for (item_id, to_json, changed_at) in rows {
            let value: serde_json::Value = serde_json::from_str(&to_json).unwrap_or_default();
            let Some(chapter) = value.get("chapter").and_then(|c| c.as_i64()) else {
                continue;
            };
            if ts_in_range(&changed_at, range).is_some() {
                let entry = peak_in.entry(item_id).or_insert(0);
                if chapter > *entry {
                    *entry = chapter;
                }
            } else if chrono::DateTime::parse_from_rfc3339(&changed_at)
                .map(|t| t.date_naive() < range.from)
                .unwrap_or(false)
            {
                let entry = peak_before.entry(item_id).or_insert(0);
                if chapter > *entry {
                    *entry = chapter;
                }
            }
        }
        let mut total = 0i64;
        for (item_id, peak) in peak_in {
            // Только реально существующая манга.
            if by_id.get(item_id.as_str()).map(|i| i.item_type.as_str()) != Some("manga") {
                continue;
            }
            let base = peak_before.get(&item_id).copied().unwrap_or(0);
            total += (peak - base).max(0);
        }
        Ok(total)
    }
}

#[cfg(test)]
pub mod tests {
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;
    use serde_json::json;

    fn payload(title: &str, kind: &str, runtime: Option<i64>) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some(kind.into()),
            genres: Some(vec!["Драма".into()]),
            status: Some("want".into()),
            priority: Some(2),
            runtime: Some(runtime),
            ..Default::default()
        }
    }

    /// Завершения по типам за период; книги/фильмы/игры считаются раздельно.
    #[test]
    fn stats_detailed_counts_by_type() {
        let repo = repo_with(|repo| {
            let movie = repo
                .create_item(&payload("Фильм", "movie", Some(100)))
                .unwrap();
            repo.complete_item(&movie.id).unwrap();
            let book = repo.create_item(&payload("Книга", "book", None)).unwrap();
            repo.complete_item(&book.id).unwrap();
            let dropped = repo
                .create_item(&payload("Брошено", "movie", None))
                .unwrap();
            repo.set_item_status(&dropped.id, "dropped", None).unwrap();
        });
        let stats = repo.stats_detailed("all").unwrap();
        assert_eq!(stats.completed_by_type.get("movie"), Some(&1));
        assert_eq!(stats.completed_by_type.get("book"), Some(&1));
        assert_eq!(stats.total_completed, 2);
        // Брошенное не считается завершённым.
        assert_eq!(stats.completed_by_type.get("dropped"), None);
        assert!(stats
            .genre_distribution
            .iter()
            .any(|g| g.genre == "Драма" && g.count == 2));
    }

    /// Время только из известных данных: фильм с runtime считается,
    /// книга время не порождает.
    #[test]
    fn stats_time_only_from_known_data() {
        let repo = repo_with(|repo| {
            let movie = repo
                .create_item(&payload("Фильм", "movie", Some(120)))
                .unwrap();
            repo.update_progress(&movie.id, json!({"watched": true, "replays": 1}))
                .unwrap();
            repo.create_item(&payload("Книга", "book", None)).unwrap();
        });
        let stats = repo.stats_detailed("all").unwrap();
        assert_eq!(stats.watched_movies, 1);
        assert_eq!(
            stats.time_by_type.get("movie"),
            Some(&(120 * 2)),
            "просмотр + 1 повтор"
        );
        assert!(
            stats.time_by_type.get("book").is_none(),
            "книгам время не выдумывается"
        );
        assert!(stats.manga_chapters >= 0);
    }

    /// Часы игр — только указанные пользователем; завершение игры считается.
    #[test]
    fn stats_games_hours_and_completion() {
        let repo = repo_with(|repo| {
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
                json!({"playStatus": "completed", "hoursPlayed": 42.5, "completedAt": chrono::Utc::now().to_rfc3339()}),
            )
            .unwrap();
            repo.complete_item(&game.id).unwrap();
        });
        let stats = repo.stats_detailed("month").unwrap();
        assert_eq!(stats.games_completed, 1);
        assert_eq!(
            stats.time_by_type.get("game"),
            Some(&((42.5_f64 * 60.0).round() as i64))
        );
    }

    /// Главы манги: рост максимальной достигнутой главы; повторные записи
    /// с тем же значением и уменьшение не завышают счётчик.
    #[test]
    fn stats_manga_chapters_approximation() {
        let repo = repo_with(|repo| {
            let manga = repo
                .create_item(&ItemPayload {
                    title: Some("Манга".into()),
                    item_type: Some("manga".into()),
                    status: Some("in_progress".into()),
                    priority: Some(2),
                    ..Default::default()
                })
                .unwrap();
            repo.update_progress(&manga.id, json!({"chapter": 10}))
                .unwrap();
            repo.update_progress(&manga.id, json!({"chapter": 25}))
                .unwrap();
            // Ошибочное значение ниже максимума — не должно уменьшить счётчик
            // (последовательное чтение считается по максимуму).
            repo.update_progress(&manga.id, json!({"chapter": 20}))
                .unwrap();
            // Повтор той же главы — нулевой вклад.
            repo.update_progress(&manga.id, json!({"chapter": 25}))
                .unwrap();
        });
        let stats = repo.stats_detailed("all").unwrap();
        assert_eq!(stats.manga_chapters, 25, "максимум достигнутой главы");
    }

    /// Динамика оценок по месяцам и период-границы.
    #[test]
    fn stats_rating_dynamics_and_periods() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&payload("А", "movie", None)).unwrap();
            repo.rate_item(&a.id, 8, None).unwrap();
        });
        let stats = repo.stats_detailed("month").unwrap();
        assert_eq!(stats.rating_dynamics.len(), 1);
        assert_eq!(stats.rating_dynamics[0].average, Some(8.0));
        assert_eq!(stats.rating_dynamics[0].count, 1);

        // Неизвестный период отклоняется.
        assert!(repo.stats_detailed("week").is_err());

        // Год = сумме месяцев того же года.
        let year = repo.stats_detailed("year").unwrap();
        assert_eq!(year.total_completed, stats.total_completed);
    }

    /// Годовой итог: любимый жанр и тип периода из реальных данных.
    #[test]
    fn stats_year_highlights() {
        let repo = repo_with(|repo| {
            for title in ["К1", "К2", "К3"] {
                let book = repo
                    .create_item(&ItemPayload {
                        title: Some(title.into()),
                        item_type: Some("book".into()),
                        genres: Some(vec!["Фантастика".into()]),
                        status: Some("want".into()),
                        priority: Some(2),
                        ..Default::default()
                    })
                    .unwrap();
                repo.complete_item(&book.id).unwrap();
            }
        });
        let stats = repo.stats_detailed("year").unwrap();
        assert_eq!(stats.total_completed, 3);
        assert_eq!(stats.top_genre.as_deref(), Some("Фантастика"));
        assert_eq!(stats.top_type.as_deref(), Some("book"));
    }
}
