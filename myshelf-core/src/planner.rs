//! Планировщик досуга (Этап D): готовая последовательность занятий из личной
//! библиотеки под доступное время, дату, настроение и типы.
//!
//! Правила ТЗ:
//! - суммарная длительность не превышает доступное время;
//! - неизвестная длительность не выдумывается — учитывается отдельно
//!   (максимум одно «неизвестное» занятие, если время уже занято — не добавляем);
//! - пользовательская оценка `estimated_minutes` делает длительность известной;
//! - незавершённые произведения предлагаются с бонусом «продолжить»;
//! - план не меняет статусы произведений — отметка занятия в плане и статус
//!   записи независимы;
//! - планировщик использует рекомендательный движок, а не случайный набор.

use crate::clock::Clock;
use crate::dto::{
    ItemFilters, MediaItem, Plan, PlanEntry, PlanGenerateInput, PlanSuggestion, ScoredCandidate,
};
use crate::error::{MyShelfError, Result};
use crate::recommendations::score_items_with_franchises;
use crate::repository::Repository;
use chrono::{Datelike, Utc};
use rusqlite::params;
use std::collections::HashSet;

/// Максимум занятий в одном плане.
const MAX_PLAN_ENTRIES: usize = 8;
/// Сколько записей с неизвестной длительностью допустимо в плане.
const MAX_UNKNOWN_DURATION: usize = 1;
/// Бонус «продолжить начатое» — подтверждённая причина из факта статуса.
const CONTINUE_BOOST: f64 = 25.0;

impl Repository {
    /// Генерирует план: кандидаты из рекомендательного движка + продолжения.
    /// Показ НЕ фиксируется (план — не подборка рекомендаций).
    pub fn generate_plan(&self, input: &PlanGenerateInput) -> Result<Vec<PlanSuggestion>> {
        let clock = Clock::Local;
        self.generate_plan_with_clock(input, &clock)
    }

    /// Тестовая вариация с фиксированными часами.
    pub fn generate_plan_with_clock(
        &self,
        input: &PlanGenerateInput,
        clock: &Clock,
    ) -> Result<Vec<PlanSuggestion>> {
        let prefs = self.get_preferences()?;
        let items = self.list_items(&ItemFilters::default())?;
        let actions = self.list_actions(2000)?;
        let time_minutes = input.time_minutes.clamp(15, 24 * 60);
        let wanted_types: Option<HashSet<&str>> = if input.types.is_empty() {
            None
        } else {
            Some(input.types.iter().map(String::as_str).collect())
        };
        let target_count = input.count.clamp(1, MAX_PLAN_ENTRIES as i64) as usize;

        let context_mood = input.mood.as_deref();
        let now = clock.now_utc();

        // 1. Оцениваем все записи рекомендательным движком (веса, настроение,
        // штрафы разнообразия и франшизные сигналы).
        let franchise_signals = self.franchise_signals().unwrap_or_default();
        let scored = score_items_with_franchises(
            &items,
            &actions,
            &prefs,
            time_minutes,
            context_mood,
            None,
            now,
            &franchise_signals,
            false,
        );
        let mut candidates: Vec<ScoredCandidate> = scored
            .into_iter()
            .filter(|s| match wanted_types.as_ref() {
                Some(types) => types.contains(&s.item.item_type.as_str()),
                None => true,
            })
            .map(|s| ScoredCandidate {
                item: s.item.clone(),
                score: s.score,
                reason: Some(s.reason),
            })
            .collect();

        // 2. Продолжения: начатое и приостановленное получает бонус и честную
        // причину «Продолжение начатого» (если ещё не в кандидатах — добавляем).
        let candidate_ids: HashSet<String> = candidates.iter().map(|c| c.item.id.clone()).collect();
        for item in &items {
            if !matches!(item.status.as_str(), "in_progress" | "paused") {
                continue;
            }
            if let Some(types) = &wanted_types {
                if !types.contains(&item.item_type.as_str()) {
                    continue;
                }
            }
            if candidate_ids.contains(&item.id) {
                continue;
            }
            candidates.push(ScoredCandidate {
                item: item.clone(),
                score: CONTINUE_BOOST,
                reason: Some("Продолжение начатого".into()),
            });
        }

        // Сортировка: очки → старее добавление (как в рекомендациях).
        candidates.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.item.added_at.cmp(&b.item.added_at))
        });

        // 3. Жадный отбор с бюджетом времени.
        let mut used_minutes = 0i64;
        let mut unknown_used = 0usize;
        let mut taken: HashSet<String> = HashSet::new();
        let mut plan: Vec<PlanSuggestion> = Vec::new();
        for candidate in candidates {
            if plan.len() >= target_count {
                break;
            }
            if taken.contains(&candidate.item.id) {
                continue;
            }
            let duration = plan_duration_minutes(&candidate.item);
            match duration {
                Some(minutes) => {
                    if minutes > 0 && used_minutes + minutes > time_minutes {
                        continue; // не превышаем доступное время
                    }
                    used_minutes += minutes.max(0);
                }
                None => {
                    // Неизвестная длительность: не выдумываем; берём не больше
                    // MAX_UNKNOWN_DURATION и только если бюджет ещё не исчерпан.
                    if unknown_used >= MAX_UNKNOWN_DURATION || used_minutes >= time_minutes {
                        continue;
                    }
                    unknown_used += 1;
                }
            }
            taken.insert(candidate.item.id.clone());
            plan.push(PlanSuggestion {
                item: candidate.item.clone(),
                estimated_minutes: duration,
                duration_known: duration.is_some(),
                reason: candidate
                    .reason
                    .clone()
                    .unwrap_or_else(|| "Подходит под твои предпочтения".into()),
                score: candidate.score.round().clamp(0.0, 100.0),
            });
        }
        Ok(plan)
    }

    // ---- хранение планов ----

    /// Сохраняет сгенерированный (или собранный вручную) план.
    pub fn save_plan(
        &self,
        title: &str,
        plan_date: &str,
        input: &PlanGenerateInput,
        entries: &[PlanEntry],
    ) -> Result<Plan> {
        let title = title.trim();
        if title.is_empty() {
            return Err(MyShelfError::Validation(
                "Название плана обязательно".into(),
            ));
        }
        if chrono::NaiveDate::parse_from_str(plan_date, "%Y-%m-%d").is_err() {
            return Err(MyShelfError::Validation(
                "Дата плана — в формате ГГГГ-ММ-ДД".into(),
            ));
        }
        // Каждая запись должна ссылаться на существующее произведение.
        for entry in entries {
            self.get_item(&entry.item_id)?;
        }
        let now_ts = Utc::now().to_rfc3339();
        let plan = Plan {
            id: crate::repository::new_id("plan"),
            title: title.to_string(),
            plan_date: plan_date.to_string(),
            time_minutes: input.time_minutes,
            mood: input.mood.clone(),
            types: input.types.clone(),
            entries: entries.to_vec(),
            created_at: now_ts.clone(),
            updated_at: now_ts,
        };
        self.insert_plan(&plan)?;
        Ok(plan)
    }

    fn insert_plan(&self, plan: &Plan) -> Result<()> {
        let context = serde_json::json!({
            "timeMinutes": plan.time_minutes,
            "mood": plan.mood,
            "types": plan.types,
        });
        let entries = serde_json::to_string(&plan.entries)?;
        self.conn().execute(
            "INSERT INTO plans (id, title, plan_date, context_json, entries_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                plan.id,
                plan.title,
                plan.plan_date,
                context.to_string(),
                entries,
                plan.created_at,
                plan.updated_at
            ],
        )?;
        Ok(())
    }

    /// Список планов, новые по дате плана сверху.
    pub fn list_plans(&self) -> Result<Vec<Plan>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, title, plan_date, context_json, entries_json, created_at, updated_at
             FROM plans ORDER BY plan_date DESC, created_at DESC",
        )?;
        let rows = stmt
            .query_map([], plan_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_plan(&self, id: &str) -> Result<Plan> {
        let mut stmt = self.conn().prepare(
            "SELECT id, title, plan_date, context_json, entries_json, created_at, updated_at
             FROM plans WHERE id = ?1",
        )?;
        let plan = stmt
            .query_row(params![id], plan_from_row)
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })?;
        Ok(plan)
    }

    /// Полное обновление плана: порядок, замены, исключения, отметки.
    /// Атомарно: либо весь новый список, либо старый.
    pub fn update_plan(&self, id: &str, entries: &[PlanEntry]) -> Result<Plan> {
        let plan = self.get_plan(id)?;
        for entry in entries {
            self.get_item(&entry.item_id)?;
        }
        let entries_json = serde_json::to_string(&entries)?;
        let now_ts = Utc::now().to_rfc3339();
        self.conn().execute(
            "UPDATE plans SET entries_json = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, entries_json, now_ts],
        )?;
        let mut updated = plan;
        updated.entries = entries.to_vec();
        updated.updated_at = now_ts;
        Ok(updated)
    }

    pub fn delete_plan(&self, id: &str) -> Result<bool> {
        let changed = self
            .conn()
            .execute("DELETE FROM plans WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }
}

fn plan_from_row(row: &rusqlite::Row) -> rusqlite::Result<Plan> {
    let context: String = row.get("context_json")?;
    let entries_json: String = row.get("entries_json")?;
    let context_value: serde_json::Value = serde_json::from_str(&context).unwrap_or_default();
    Ok(Plan {
        id: row.get("id")?,
        title: row.get("title")?,
        plan_date: row.get("plan_date")?,
        time_minutes: context_value
            .get("timeMinutes")
            .and_then(|v| v.as_i64())
            .unwrap_or(120),
        mood: context_value
            .get("mood")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        types: context_value
            .get("types")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        entries: serde_json::from_str(&entries_json).unwrap_or_default(),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

/// Длительность занятия в минутах — только фактически известная:
/// runtime (фильм/видео/игра/эпизод), пользовательская оценка estimated_minutes.
/// Книги и манга без пользовательской оценки длительности НЕ оцениваются.
pub fn plan_duration_minutes(item: &MediaItem) -> Option<i64> {
    if let Some(estimated) = item.estimated_minutes.filter(|m| *m > 0) {
        return Some(estimated);
    }
    match item.item_type.as_str() {
        "movie" | "video" | "game" => item.runtime.filter(|m| *m > 0),
        // Сериал/аниме: берётся длительность одного эпизода — занятие = серия.
        "series" | "anime" => item.runtime.filter(|m| *m > 0),
        // Книги/манга: без оценки пользователя длительность неизвестна.
        _ => None,
    }
}

/// Название месяца для заголовков (локально).
pub fn month_label(date: chrono::NaiveDate) -> String {
    let months = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    format!("{} {}", date.day(), months[date.month0() as usize])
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

    fn input(time: i64, count: usize) -> crate::dto::PlanGenerateInput {
        crate::dto::PlanGenerateInput {
            time_minutes: time,
            date: "2026-12-24".into(),
            mood: None,
            types: Vec::new(),
            count: count as i64,
        }
    }

    /// План соблюдает доступное время: два фильма по 90 не влезают в 120.
    #[test]
    fn plan_respects_time_budget() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Длинный", "movie", Some(90)))
                .unwrap();
            repo.create_item(&payload("Средний", "movie", Some(90)))
                .unwrap();
            repo.create_item(&payload("Короткий", "video", Some(20)))
                .unwrap();
        });
        let plan = repo.generate_plan(&input(120, 3)).unwrap();
        let total: i64 = plan.iter().map(|s| s.estimated_minutes.unwrap_or(0)).sum();
        assert!(total <= 120, "суммарная длительность {total} превышает 120");
        assert!(!plan.is_empty());
        assert_eq!(plan[0].item.title, "Длинный");
        assert_eq!(plan[1].item.title, "Короткий");
        assert!(
            !plan.iter().any(|s| s.item.title == "Средний"),
            "второй фильм не поместился"
        );
    }

    /// Неизвестная длительность не выдумывается: книги без оценки попадают
    /// максимум одной и с duration_known = false.
    #[test]
    fn plan_does_not_invent_durations() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Книга А", "book", None)).unwrap();
            repo.create_item(&payload("Книга Б", "book", None)).unwrap();
        });
        let plan = repo.generate_plan(&input(120, 4)).unwrap();
        assert_eq!(
            plan.len(),
            1,
            "только одна запись с неизвестной длительностью"
        );
        assert!(!plan[0].duration_known);
        assert_eq!(plan[0].estimated_minutes, None);
    }

    /// Пользовательская оценка длительности делает книгу «известной».
    #[test]
    fn user_estimated_duration_counts() {
        let repo = repo_with(|repo| {
            let book = repo.create_item(&payload("Книга", "book", None)).unwrap();
            repo.update_item(
                &book.id,
                &ItemPayload {
                    estimated_minutes: Some(Some(40)),
                    ..Default::default()
                },
            )
            .unwrap();
            repo.create_item(&payload("Фильм", "movie", Some(60)))
                .unwrap();
        });
        let plan = repo.generate_plan(&input(120, 3)).unwrap();
        assert_eq!(plan.len(), 2, "оба занятия вошли: 40 + 60 = 100 ≤ 120");
        let book = plan.iter().find(|s| s.item.item_type == "book").unwrap();
        assert_eq!(book.estimated_minutes, Some(40));
        assert!(book.duration_known);
    }

    /// Незавершённые произведения попадают в план с причиной продолжения.
    #[test]
    fn plan_includes_continue_items_with_reason() {
        let repo = repo_with(|repo| {
            let series = repo
                .create_item(&payload("Сериал", "series", Some(45)))
                .unwrap();
            repo.start_item(&series.id, None).unwrap();
            repo.update_progress(&series.id, json!({"season": 1, "episode": 3}))
                .unwrap();
            repo.create_item(&payload("Новое", "movie", Some(60)))
                .unwrap();
        });
        let plan = repo.generate_plan(&input(120, 4)).unwrap();
        let cont = plan.iter().find(|s| s.item.item_type == "series").unwrap();
        assert_eq!(cont.reason, "Продолжение начатого");
    }

    /// Сохранение, чтение, обновление и удаление планов; отметки занятий
    /// не меняют статусы произведений.
    #[test]
    fn plans_crud_and_entry_marks_do_not_touch_items() {
        repo_with(|repo| {
            let movie = repo
                .create_item(&payload("Фильм", "movie", Some(90)))
                .unwrap();
            let entry = crate::dto::PlanEntry {
                item_id: movie.id.clone(),
                status: "planned".into(),
                position: 0,
                actual_minutes: None,
            };
            let plan = repo
                .save_plan("Вечер пятницы", "2026-12-25", &input(120, 2), &[entry])
                .unwrap();
            assert_eq!(plan.title, "Вечер пятницы");
            assert_eq!(plan.entries.len(), 1);

            let listed = repo.list_plans().unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].time_minutes, 120);

            // Отметка выполнения занятия в плане.
            let mut entries = plan.entries.clone();
            entries[0].status = "done".into();
            entries[0].actual_minutes = Some(95);
            let updated = repo.update_plan(&plan.id, &entries).unwrap();
            assert_eq!(updated.entries[0].status, "done");
            assert_eq!(updated.entries[0].actual_minutes, Some(95));

            // Статус произведения не изменился автоматически.
            let item = repo.get_item(&movie.id).unwrap();
            assert_eq!(item.status, "want", "план не меняет статус произведения");

            assert!(repo.delete_plan(&plan.id).unwrap());
            assert!(repo.list_plans().unwrap().is_empty());
        });
    }

    /// План уважает выбранные типы занятий.
    #[test]
    fn plan_filters_by_types() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Фильм", "movie", Some(90)))
                .unwrap();
            repo.create_item(&payload("Книга", "book", None)).unwrap();
        });
        let typed = crate::dto::PlanGenerateInput {
            time_minutes: 120,
            date: "2026-12-24".into(),
            mood: None,
            types: vec!["movie".into()],
            count: 4,
        };
        let plan = repo.generate_plan(&typed).unwrap();
        assert!(plan.iter().all(|s| s.item.item_type == "movie"));
    }
}
