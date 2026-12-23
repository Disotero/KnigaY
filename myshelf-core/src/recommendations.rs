//! Прозрачный локальный рекомендательный движок. Без ИИ и внешних сервисов:
//! каждая рекомендация — это взвешенная сумма факторов с объяснением.
//!
//! Стартовые веса (сумма ~100 + настроение):
//! - совпадение с любимыми жанрами        — до 30
//! - история оценок и завершений          — до 25
//! - соответствие свободному времени      — до 20
//! - предпочитаемый тип контента          — до 10
//! - пользовательский приоритет            — до 10
//! - время суток                           — до 5
//! - настроение: +14 за совпадение жанров, −6 за несовпадение
//!   (заметный фильтр, а не косметика: смена настроения реально
//!   меняет верх подборки)
//!
//! Разнообразие (PROMPT §2): показ подборки фиксируется событием
//! `recommendation_shown` (список ID), и повторно показанные недавно
//! записи получают временный штраф. «Обновить» фиксирует
//! `recommendations_refreshed` и дополнительно штрафует показанное.
//! Штрафы линейно затухают со временем и никогда не исключают запись
//! навсегда; при малой библиотеке подборка не пустеет (фолбэк).

use crate::actions::action_type;
use crate::clock::Clock;
use crate::dto::{MediaItem, Preferences, RecommendationContext, UserAction};
use crate::error::Result;
use crate::repository::Repository;
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};

const WEIGHT_FAVORITE_GENRE: f64 = 30.0;
const WEIGHT_HISTORY: f64 = 25.0;
const WEIGHT_TIME_FIT: f64 = 20.0;
const WEIGHT_FAVORITE_TYPE: f64 = 10.0;
const WEIGHT_PRIORITY: f64 = 10.0;
const WEIGHT_CONTEXT: f64 = 5.0;
// Настроение — отдельный заметный вес, а не +2.5 внутри контекста:
// прежде смена настроения почти не меняла подборку (жалоба №15).
const WEIGHT_MOOD: f64 = 14.0;
const MOOD_MISMATCH_PENALTY: f64 = 6.0;

const PENALTY_RECENT_SKIP: f64 = 22.0;
const PENALTY_RECENT_SNOOZE: f64 = 28.0;
const PENALTY_RECENTLY_CHOSEN: f64 = 35.0;
const PENALTY_RECENTLY_SHOWN: f64 = 12.0;
/// Дополнительный штраф после «Обновить» для показанного в прошлой выдаче.
const PENALTY_REFRESH_PUSHOUT: f64 = 18.0;
/// «Хочу позже» — мягкая отсрочка: заметный, но не жёсткий штраф.
const PENALTY_WANT_LATER: f64 = 16.0;
/// Совпадение с нежелательным жанром — прямой штраф (Этап C).
const PENALTY_DISLIKED_GENRE: f64 = 18.0;

const SKIP_WINDOW_DAYS: i64 = 7;
const SNOOZE_WINDOW_DAYS: i64 = 14;
const CHOSEN_WINDOW_DAYS: i64 = 10;
const SHOWN_WINDOW_DAYS: i64 = 3;
const WANT_LATER_WINDOW_DAYS: i64 = 10;

/// Жанры, обычно означающие лёгкий просмотр. Настроение сопоставляется
/// мягко: отсутствие совпадений лишь не даёт бонус, но не фильтрует.
const MOOD_GENRES: &[(&str, &[&str])] = &[
    (
        "light",
        &[
            "Комедия",
            "Комед",
            "Семейн",
            "Анимация",
            "Мюзикл",
            "Ситком",
            "Романтика",
            "Романтическая",
        ],
    ),
    (
        "intense",
        &[
            "Триллер",
            "Боевик",
            "Детектив",
            "Ужасы",
            "Криминал",
            "Саспенс",
            "Экшен",
        ],
    ),
    (
        "serious",
        &[
            "Драма",
            "Документальный",
            "История",
            "Биография",
            "Военн",
            "Научный",
        ],
    ),
    (
        "unusual",
        &[
            "Фантастика",
            "Фэнтези",
            "Артхаус",
            "Экспериментальн",
            "Сюрреализм",
            "Аниме",
        ],
    ),
];

const MORNINGS: &[&str] = &["утро", "день"];
const EVENINGS: &[&str] = &["вечер"];

pub struct ScoredItem {
    pub item: MediaItem,
    pub score: f64,
    pub reason: String,
    pub breakdown: Vec<(String, f64)>,
}

impl Repository {
    /// Главная точка входа: подборка 5–8 подходящих записей.
    /// Показ фиксируется событием `recommendation_shown` — благодаря этому
    /// «Обновить» и повторные показы учитываются алгоритмом (PROMPT §2).
    pub fn recommendations(
        &self,
        context: &RecommendationContext,
        limit: usize,
    ) -> Result<Vec<MediaItem>> {
        self.recommendations_with_clock(context, limit, &Clock::Local, true)
    }

    /// Тестовая вариация: фиксированные часы и отключённая фиксация показа.
    pub fn recommendations_with_clock(
        &self,
        context: &RecommendationContext,
        limit: usize,
        clock: &Clock,
        record_shown: bool,
    ) -> Result<Vec<MediaItem>> {
        let prefs = self.get_preferences()?;
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let actions = self.list_actions(2000)?;

        // Контекст валидируется мягко: неизвестное настроение/время — без бонуса.
        let time_minutes = if context.time_minutes > 0 {
            context.time_minutes
        } else {
            120
        };
        let time_of_day = context
            .time_of_day
            .as_deref()
            .filter(|t| crate::dto::is_valid_time_of_day(t))
            .filter(|_| prefs.use_time_of_day);

        // Франшизные сигналы (Этап E): части начатых/понравившихся франшиз.
        let franchise_signals = self.franchise_signals().unwrap_or_default();
        let scored = score_items_with_franchises(
            &items,
            &actions,
            &prefs,
            time_minutes,
            context.mood.as_deref(),
            time_of_day,
            clock.now_utc(),
            &franchise_signals,
            false,
        );

        let mut sorted: Vec<ScoredItem> = scored.into_iter().filter(|s| s.score >= 0.0).collect();
        // Стабильная сортировка: по убыванию очков, затем по добавлению (старее выше).
        sorted.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.item.added_at.cmp(&a.item.added_at))
        });

        // Фолбэк разнообразия (PROMPT §2): если штрафы уронили всё ниже нуля,
        // но кандидаты существуют — возвращаем лучших из всех с флагом
        // «повторный показ», а не пустую подборку. Отрицательный score здесь
        // допустим: пустая выдача при наличии кандидатов запрещена.
        let target = limit.clamp(1, 8);
        if sorted.len() < target {
            let hidden_candidates = score_items_with_franchises(
                &items,
                &actions,
                &prefs,
                time_minutes,
                context.mood.as_deref(),
                time_of_day,
                clock.now_utc(),
                &franchise_signals,
                true,
            );
            let mut fallback: Vec<ScoredItem> = hidden_candidates;
            fallback.sort_by(|a, b| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.item.added_at.cmp(&a.item.added_at))
            });
            let shown_ids: Vec<String> = sorted.iter().map(|s| s.item.id.clone()).collect();
            fallback.retain(|s| !shown_ids.contains(&s.item.id));
            sorted.extend(fallback);
        }
        sorted.truncate(target);

        // «Обновить» обязан менять выдачу, если в библиотеке есть альтернативы.
        // Штрафы уже выталкивают показанное, но при равенстве очков набор мог
        // бы остаться прежним; принудительно заменяем последнюю запись лучшей
        // из непоказанных.
        let last_shown = last_shown_ids(&actions);
        let refreshed_after_shown = match (last_refresh_at(&actions), last_shown_at(&actions)) {
            (Some(refresh), Some(shown)) => refresh > shown,
            // Показов ещё не было, но пользователь уже нажал «Обновить».
            (Some(_), None) => true,
            _ => false,
        };
        let current_ids: Vec<String> = sorted.iter().map(|s| s.item.id.clone()).collect();
        if refreshed_after_shown && !last_shown.is_empty() && current_ids == last_shown {
            if let Some(replacement) = score_items_with_franchises(
                &items,
                &actions,
                &prefs,
                time_minutes,
                context.mood.as_deref(),
                time_of_day,
                clock.now_utc(),
                &franchise_signals,
                true,
            )
            .into_iter()
            .filter(|candidate| !current_ids.contains(&candidate.item.id))
            .max_by(|a, b| {
                a.score
                    .partial_cmp(&b.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.item.added_at.cmp(&b.item.added_at))
            }) {
                if sorted.len() >= 2 {
                    sorted.pop();
                }
                sorted.push(replacement);
            }
        }

        let result: Vec<MediaItem> = sorted
            .into_iter()
            .map(|s| {
                let mut item = s.item;
                item.recommendation_score = Some((s.score.round()).clamp(0.0, 100.0));
                item.reason = Some(s.reason);
                item
            })
            .collect();
        let mut result = result;
        result.truncate(8);

        // Фиксация показа — одна запись со списком ID, причинами и очками
        // (история рекомендаций показывает их без выдумывания), rate-limited
        // внутри.
        if record_shown && !result.is_empty() {
            let shown: Vec<(String, String, f64)> = result
                .iter()
                .map(|item| {
                    (
                        item.id.clone(),
                        item.reason.clone().unwrap_or_default(),
                        item.recommendation_score.unwrap_or(0.0),
                    )
                })
                .collect();
            self.record_shown_items_with_reasons(&shown)?;
        }
        Ok(result)
    }

    /// Собирает стартовые данные для frontend: элементы, настройки, статистику,
    /// событийные календари (главный + список всех активных).
    pub fn bootstrap(&self) -> Result<crate::dto::Bootstrap> {
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let preferences = self.get_preferences()?;
        // Срок хранения истории рекомендаций: старые показы/обновления
        // убираются при старте. Ошибка чистки не мешает запуску.
        let _ = self.prune_recommendation_history(preferences.recommendation_history_days);
        let stats = self.stats()?;
        let clock = Clock::Local;
        let events = self.active_events_with_clock(&clock)?;
        let seasonal = self.seasonal_calendar_with_clock(&clock, &events)?;

        // Календарь каждого активного события (для страницы событий).
        let mut calendars: Vec<crate::dto::ActiveEventSummary> = Vec::new();
        let mut built: Vec<crate::dto::EventCalendar> = Vec::new();
        for event in &events {
            if let Ok(calendar) = self.build_event_calendar(event, &clock) {
                if calendar.active {
                    calendars.push(crate::dto::ActiveEventSummary {
                        event_id: calendar.event_id.clone(),
                        name: calendar.event_name.clone(),
                        description: calendar.description.clone(),
                        start_date: calendar.start_date.clone(),
                        end_date: calendar.end_date.clone(),
                        days: calendar.days.len() as i64,
                        today_slot: calendar.today_slot,
                        priority: calendar.priority,
                    });
                    built.push(calendar);
                }
            }
        }
        // Детали всех активных календарей frontend получает по команде
        // get_event_calendar; в bootstrap достаточно списка.
        let user_events = self.list_user_events()?;
        Ok(crate::dto::Bootstrap {
            items,
            preferences,
            stats,
            seasonal,
            active_events: calendars,
            user_events,
            is_demo: false,
        })
    }
}

/// Отбирает кандидатов и считает очки. Кандидаты: `want`, а также `deferred`,
/// у которых `snoozedUntil` истёк или отсутствует. Начатые, завершённые,
/// брошенные и удалённые записи новыми рекомендациями не становятся.
/// Полные очки — со штрафами разнообразия.
#[allow(clippy::too_many_arguments)]
pub fn score_items(
    items: &[MediaItem],
    actions: &[UserAction],
    prefs: &Preferences,
    time_minutes: i64,
    mood: Option<&str>,
    time_of_day: Option<&str>,
    now: DateTime<Utc>,
) -> Vec<ScoredItem> {
    score_items_with_franchises(
        items,
        actions,
        prefs,
        time_minutes,
        mood,
        time_of_day,
        now,
        &HashMap::new(),
        false,
    )
}

/// Вариация с франшизными сигналами (Этап E): бонусы частям франшиз,
/// которые пользователь начал или высоко оценил.
#[allow(clippy::too_many_arguments)]
pub fn score_items_with_franchises(
    items: &[MediaItem],
    actions: &[UserAction],
    prefs: &Preferences,
    time_minutes: i64,
    mood: Option<&str>,
    time_of_day: Option<&str>,
    now: DateTime<Utc>,
    franchise_signals: &HashMap<String, (f64, String)>,
    relaxed: bool,
) -> Vec<ScoredItem> {
    score_with_relaxed(
        items,
        actions,
        prefs,
        time_minutes,
        mood,
        time_of_day,
        now,
        franchise_signals,
        relaxed,
    )
}

/// Ослабленные очки (фолбэк): штрафы показа игнорируются, чтобы малая
/// библиотека не оставалась без подборки (PROMPT §2).
pub fn score_items_relaxed(
    items: &[MediaItem],
    actions: &[UserAction],
    prefs: &Preferences,
    time_minutes: i64,
    mood: Option<&str>,
    time_of_day: Option<&str>,
    now: DateTime<Utc>,
) -> Vec<ScoredItem> {
    score_with_relaxed(
        items,
        actions,
        prefs,
        time_minutes,
        mood,
        time_of_day,
        now,
        &HashMap::new(),
        true,
    )
}

/// Ядро скоринга: параметры контекста соответствуют контракту
/// score_items/score_items_relaxed; группировка в структуру усложнила бы
/// читаемость формулы весов.
#[allow(clippy::too_many_arguments)]
fn score_with_relaxed(
    items: &[MediaItem],
    actions: &[UserAction],
    prefs: &Preferences,
    time_minutes: i64,
    mood: Option<&str>,
    time_of_day: Option<&str>,
    now: DateTime<Utc>,
    franchise_signals: &HashMap<String, (f64, String)>,
    relaxed: bool,
) -> Vec<ScoredItem> {
    let catalog: HashMap<String, &MediaItem> = items.iter().map(|i| (i.id.clone(), i)).collect();

    // «Не показывать это произведение повторно» (Этап C): события hidden
    // исключают запись из кандидатов рекомендаций навсегда.
    let hidden_ids: HashSet<String> = actions
        .iter()
        .filter(|a| a.action_type == crate::actions::action_type::HIDDEN)
        .filter_map(|a| a.item_id.clone())
        .collect();

    items
        .iter()
        .filter(|item| eligible_for_recommendation(item, now))
        .filter(|item| !hidden_ids.contains(&item.id))
        .map(|item| {
            let breakdown = score_one(
                item,
                &catalog,
                prefs,
                time_minutes,
                mood,
                time_of_day,
                actions,
                now,
                franchise_signals,
                relaxed,
            );
            let score: f64 = breakdown.iter().map(|(_, v)| *v).sum();
            ScoredItem {
                item: item.clone(),
                score,
                reason: reason_from(&breakdown, item, prefs, time_minutes),
                breakdown,
            }
        })
        .collect()
}

fn eligible_for_recommendation(item: &MediaItem, now: DateTime<Utc>) -> bool {
    match item.status.as_str() {
        "want" => true,
        "deferred" => match &item.snoozed_until {
            None => true,
            Some(until) => parse_ts(until).map(|t| t <= now).unwrap_or(true),
        },
        _ => false,
    }
}

/// Эффективные жанровые предпочтения для типа медиа записи (Этап C):
/// per-type предпочтения перекрывают глобальные, если заданы.
fn genre_prefs_for_type<'a>(
    prefs: &'a Preferences,
    item_type: &str,
) -> (Vec<&'a String>, Vec<&'a String>) {
    let type_prefs = prefs.type_genres.get(item_type);
    let liked: Vec<&String> = match type_prefs {
        Some(t) if !t.liked.is_empty() => t.liked.iter().collect(),
        _ => prefs.favorite_genres.iter().collect(),
    };
    let disliked: Vec<&String> = match type_prefs {
        Some(t) if !t.disliked.is_empty() => t.disliked.iter().collect(),
        _ => prefs.disliked_genres.iter().collect(),
    };
    (liked, disliked)
}

#[allow(clippy::too_many_arguments)]
fn score_one(
    item: &MediaItem,
    catalog: &HashMap<String, &MediaItem>,
    prefs: &Preferences,
    time_minutes: i64,
    mood: Option<&str>,
    time_of_day: Option<&str>,
    actions: &[UserAction],
    now: DateTime<Utc>,
    franchise_signals: &HashMap<String, (f64, String)>,
    relaxed: bool,
) -> Vec<(String, f64)> {
    let mut parts: Vec<(String, f64)> = Vec::new();
    let weights = prefs.recommendation_weights.clone().unwrap_or_default();

    // 1. Любимые жанры (per-type перекрывают глобальные): до 30, по 10 за совпадение.
    let (liked_genres, disliked_genres) = genre_prefs_for_type(prefs, &item.item_type);
    let liked_lower: std::collections::HashSet<String> =
        liked_genres.iter().map(|g| g.to_lowercase()).collect();
    let genre_matches = item
        .genres
        .iter()
        .filter(|g| liked_lower.contains(&g.to_lowercase()))
        .count() as f64;
    parts.push((
        "favorite_genre".into(),
        ((genre_matches * 10.0).min(WEIGHT_FAVORITE_GENRE)) * weights.genre,
    ));

    // 1b. Нежелательные жанры (per-type или глобальные): штраф за каждое совпадение.
    let disliked_lower: std::collections::HashSet<String> =
        disliked_genres.iter().map(|g| g.to_lowercase()).collect();
    let disliked_matches = item
        .genres
        .iter()
        .filter(|g| disliked_lower.contains(&g.to_lowercase()))
        .count() as f64;
    if disliked_matches > 0.0 {
        parts.push((
            "disliked_genre".into(),
            -(disliked_matches * PENALTY_DISLIKED_GENRE),
        ));
    }

    // 2. История оценок по жанрам и типам этой записи: до 25.
    parts.push((
        "history".into(),
        history_score(item, catalog, actions) * weights.history,
    ));

    // 3. Свободное время: точное попадание — полный вес, перебор — плавный штраф.
    parts.push((
        "time_fit".into(),
        time_fit_score(item, time_minutes) * weights.time,
    ));

    // 4. Любимый тип: до 10.
    let type_bonus = if prefs.favorite_types.iter().any(|t| t == &item.item_type) {
        WEIGHT_FAVORITE_TYPE * weights.favorite_type
    } else {
        0.0
    };
    parts.push(("favorite_type".into(), type_bonus));

    // 5. Приоритет: до 10 (приоритет 3 — «очень хочу»).
    let priority_score = match item.priority {
        3 => WEIGHT_PRIORITY,
        2 => WEIGHT_PRIORITY * 0.6,
        _ => WEIGHT_PRIORITY * 0.3,
    } * weights.priority;
    parts.push(("priority".into(), priority_score));

    // 6. Время суток: до 5. Настроение — отдельным весом ниже.
    let mut context_score: f64 = 0.0;
    if let Some(tod) = time_of_day {
        let heavy_evening = matches!(
            item.item_type.as_str(),
            "movie" | "series" | "anime" | "video" | "game"
        );
        if (EVENINGS.contains(&tod) && heavy_evening)
            || (MORNINGS.contains(&tod) && item.item_type == "book")
        {
            context_score += 2.5;
        }
    }
    parts.push(("context".into(), context_score.min(WEIGHT_CONTEXT)));

    // 7. Настроение: +14 за совпадение жанров, −6 за несовпадение.
    // Максимальный вес жанров — 30, поэтому +14 реально переворачивает
    // верх списка: «серьёзное» поднимает драмы, «лёгкое» — комедии.
    let mut mood_score: f64 = 0.0;
    if let Some(mood) = mood.filter(|m| crate::dto::is_valid_mood(m)) {
        if mood_matches(item, mood) {
            mood_score += WEIGHT_MOOD * weights.mood;
        } else {
            mood_score -= MOOD_MISMATCH_PENALTY * weights.mood;
        }
    }
    parts.push(("mood".into(), mood_score));

    // 7b. Франшизный сигнал (Этап E): часть франшизы, которую пользователь
    // начал или высоко оценил, получает подтверждённый расчётом бонус.
    if let Some((boost, _reason)) = franchise_signals.get(&item.id) {
        parts.push(("franchise".into(), *boost));
    }

    // Штрафы разнообразия (могут опустить score ниже нуля → запись не показывается).
    if let Some(penalty) = recency_penalty(item, actions, now, relaxed) {
        parts.push(penalty);
    }

    parts
}

/// История: высокая оценка (8–10), завершение и «начал» — положительный сигнал
/// по жанрам/типам; низкая оценка (1–4) — отрицательный. Оценки 5–7 почти
/// не учитываются. Вклад каждого действия убывает с их количеством, поэтому
/// несколько кликов не меняют профиль радикально.
fn history_score(
    item: &MediaItem,
    catalog: &std::collections::HashMap<String, &MediaItem>,
    actions: &[UserAction],
) -> f64 {
    let item_genres: HashSet<String> = item.genres.iter().map(|g| g.to_lowercase()).collect();
    let mut positive = 0.0_f64;
    let mut negative = 0.0_f64;
    let mut type_pos = 0.0_f64;
    let mut type_neg = 0.0_f64;

    for action in actions {
        let Some(action_item_id) = &action.item_id else {
            continue;
        };
        if action_item_id == &item.id {
            continue; // действия по самой записи не накачивают её же оценку
        }
        let Some(action_item) = catalog.get(action_item_id) else {
            continue;
        };
        let rating_value = action.value.as_ref().and_then(|v| v.as_i64()).or_else(|| {
            action
                .value
                .as_ref()
                .and_then(|v| v.get("rating"))
                .and_then(|r| r.as_i64())
        });
        let is_positive = match (action.action_type.as_str(), rating_value) {
            ("rated", Some(r)) => (8..=10).contains(&r),
            ("started", _) | ("completed", _) | ("chosen", _) => true,
            // Явная обратная связь «понравилось» (Этап C) — сильный сигнал.
            ("liked", _) => true,
            _ => false,
        };
        let is_negative = matches!(
            (action.action_type.as_str(), rating_value),
            ("rated", Some(r)) if (1..=4).contains(&r)
        ) || action.action_type.as_str() == "disliked";
        if !is_positive && !is_negative {
            continue;
        }
        let same_genres = item_genres.iter().any(|g| {
            action_item
                .genres
                .iter()
                .map(|x| x.to_lowercase())
                .any(|x| x == *g)
        });
        let same_type = action_item.item_type == item.item_type;
        if same_genres || same_type {
            if is_positive {
                positive += 1.0;
            } else {
                negative += 1.0;
            }
            if same_type {
                if is_positive {
                    type_pos += 1.0;
                } else {
                    type_neg += 1.0;
                }
            }
        }
    }

    // Сглаживание (Bayesian shrinkage): знаменитель растёт с количеством,
    // поэтому 1–2 действия дают малый сдвиг, устойчивый профиль — только
    // после накопленной истории. Отрицательный сигнал информативнее
    // (оценка 1–4 — осознанное недовольство), его знаменатель меньше.
    let genre_component =
        14.0 * (positive / (positive + 3.0)) - 14.0 * (negative / (negative + 1.0));
    let type_component =
        11.0 * (type_pos / (type_pos + 4.0)) - 11.0 * (type_neg / (type_neg + 1.0));
    (genre_component + type_component).clamp(-WEIGHT_HISTORY, WEIGHT_HISTORY)
}

/// Соответствие времени: фильм/видео с runtime <= времени — полный вес;
/// превышение — пропорциональный штраф. Книги и манга без runtime
/// получают нейтральный средний балл (не исключаются).
fn time_fit_score(item: &MediaItem, time_minutes: i64) -> f64 {
    match (item.item_type.as_str(), item.runtime) {
        ("movie" | "video" | "game", Some(runtime)) if runtime > 0 => {
            if runtime <= time_minutes {
                WEIGHT_TIME_FIT
            } else {
                let over_ratio = (runtime - time_minutes) as f64 / runtime.max(1) as f64;
                (WEIGHT_TIME_FIT * (1.0 - over_ratio * 1.6)).max(0.0)
            }
        }
        ("series" | "anime", Some(runtime)) if runtime > 0 => {
            // Один эпизод должен укладываться в свободное время.
            if runtime <= time_minutes {
                WEIGHT_TIME_FIT * 0.9
            } else {
                let over_ratio = (runtime - time_minutes) as f64 / runtime.max(1) as f64;
                (WEIGHT_TIME_FIT * 0.9 * (1.0 - over_ratio * 1.6)).max(0.0)
            }
        }
        ("book" | "manga", _) => WEIGHT_TIME_FIT * 0.55, // без runtime — нейтрально
        _ => WEIGHT_TIME_FIT * 0.55,
    }
}

fn mood_matches(item: &MediaItem, mood: &str) -> bool {
    let Some(patterns) = MOOD_GENRES.iter().find(|(m, _)| *m == mood) else {
        return false;
    };
    item.genres.iter().any(|g| {
        let g_lower = g.to_lowercase();
        patterns
            .1
            .iter()
            .any(|p| g_lower.contains(&p.to_lowercase()))
    })
}

fn last_shown_action(actions: &[UserAction]) -> Option<&UserAction> {
    actions
        .iter()
        .filter(|action| action.action_type == action_type::RECOMMENDATION_SHOWN)
        .max_by(|a, b| a.created_at.cmp(&b.created_at))
}

fn last_shown_ids(actions: &[UserAction]) -> Vec<String> {
    last_shown_action(actions)
        .and_then(|action| action.value.as_ref())
        .and_then(|value| value.get("itemIds"))
        .and_then(|ids| ids.as_array())
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn last_shown_at(actions: &[UserAction]) -> Option<DateTime<Utc>> {
    last_shown_action(actions).and_then(|action| parse_ts(&action.created_at))
}

fn last_refresh_at(actions: &[UserAction]) -> Option<DateTime<Utc>> {
    actions
        .iter()
        .filter(|action| action.action_type == action_type::RECOMMENDATIONS_REFRESHED)
        .filter_map(|action| parse_ts(&action.created_at))
        .max()
}

/// Штраф за недавние показы/пропуски. «Не сейчас» — временный пропуск записи,
/// а не неприязнь к жанру: штраф короткий (7 дней).
/// Показ фиксируется событием `recommendation_shown` (список ID в value);
/// `recommendations_refreshed` временно выталкивает показанное из новой
/// выдачи. Учитывается самое свежее событие каждого типа, чтобы повторные
/// рендеры не суммировали штраф бесконечно; все штрафы линейно затухают.
fn recency_penalty(
    item: &MediaItem,
    actions: &[UserAction],
    now: DateTime<Utc>,
    relaxed: bool,
) -> Option<(String, f64)> {
    let mut latest_skip: Option<DateTime<Utc>> = None;
    let mut latest_snooze: Option<DateTime<Utc>> = None;
    let mut latest_chosen: Option<DateTime<Utc>> = None;
    let mut latest_shown: Option<DateTime<Utc>> = None;
    let mut latest_refresh: Option<DateTime<Utc>> = None;
    let mut latest_refresh_for_item: Option<DateTime<Utc>> = None;
    let mut latest_want_later: Option<DateTime<Utc>> = None;

    for action in actions {
        let Some(created) = parse_ts(&action.created_at) else {
            continue;
        };
        let in_item_list = |field: &str| {
            action
                .value
                .as_ref()
                .and_then(|value| value.get(field))
                .and_then(|ids| ids.as_array())
                .map(|ids| ids.iter().any(|x| x.as_str() == Some(item.id.as_str())))
                .unwrap_or(false)
        };
        let refers_to_item = match action.item_id.as_deref() {
            Some(id) => id == item.id,
            None => in_item_list("itemIds") || in_item_list("previousItemIds"),
        };
        match action.action_type.as_str() {
            action_type::SKIPPED if refers_to_item => {
                latest_skip = latest_skip.max(Some(created));
            }
            action_type::SNOOZED if refers_to_item => {
                latest_snooze = latest_snooze.max(Some(created));
            }
            action_type::WANT_LATER if refers_to_item => {
                latest_want_later = latest_want_later.max(Some(created));
            }
            action_type::CHOSEN if refers_to_item => {
                latest_chosen = latest_chosen.max(Some(created));
            }
            action_type::RECOMMENDATION_SHOWN => {
                if in_item_list("itemIds") {
                    latest_shown = latest_shown.max(Some(created));
                }
            }
            action_type::RECOMMENDATIONS_REFRESHED => {
                latest_refresh = latest_refresh.max(Some(created));
                if in_item_list("previousItemIds") {
                    latest_refresh_for_item = latest_refresh_for_item.max(Some(created));
                }
            }
            _ => {}
        }
    }

    let decay = |at: Option<DateTime<Utc>>, window_days: i64| -> f64 {
        match at {
            Some(at) => {
                let age_days = (now - at).num_days();
                if age_days < 0 || age_days >= window_days {
                    0.0
                } else {
                    1.0 - age_days as f64 / window_days as f64
                }
            }
            None => 0.0,
        }
    };

    let mut penalty = 0.0;
    penalty -= PENALTY_RECENT_SKIP * decay(latest_skip, SKIP_WINDOW_DAYS);
    penalty -= PENALTY_RECENT_SNOOZE * decay(latest_snooze, SNOOZE_WINDOW_DAYS);
    penalty -= PENALTY_WANT_LATER * decay(latest_want_later, WANT_LATER_WINDOW_DAYS);
    penalty -= PENALTY_RECENTLY_CHOSEN * decay(latest_chosen, CHOSEN_WINDOW_DAYS);
    if !relaxed {
        penalty -= PENALTY_RECENTLY_SHOWN * decay(latest_shown, SHOWN_WINDOW_DAYS);
        // «Обновить» наказывает недавно показанное сильнее. Если frontend
        // прислал previousItemIds — берём точный список прошлой выдачи;
        // иначе достаточно самого факта недавнего показа.
        let refresh_reference = latest_refresh_for_item.or(latest_shown);
        if latest_refresh.is_some() && refresh_reference.is_some() {
            penalty -= PENALTY_REFRESH_PUSHOUT * decay(latest_refresh, SHOWN_WINDOW_DAYS);
        }
    }
    if penalty < 0.0 {
        Some(("diversity_penalty".into(), penalty))
    } else {
        None
    }
}

fn reason_from(
    breakdown: &[(String, f64)],
    item: &MediaItem,
    prefs: &Preferences,
    time_minutes: i64,
) -> String {
    let favorite: std::collections::HashSet<&str> =
        prefs.favorite_genres.iter().map(String::as_str).collect();
    let matched: Vec<&str> = item
        .genres
        .iter()
        .filter(|g| favorite.contains(g.as_str()))
        .map(String::as_str)
        .collect();
    let time_part = breakdown
        .iter()
        .find(|(k, _)| k == "time_fit")
        .map(|(_, v)| *v)
        .unwrap_or(0.0);
    let mood_part = breakdown
        .iter()
        .find(|(k, _)| k == "mood")
        .map(|(_, v)| *v)
        .unwrap_or(0.0);

    // Франшизный сигнал — подтверждённая расчётом причина (Этап E).
    let franchise_part = breakdown
        .iter()
        .find(|(k, _)| k == "franchise")
        .map(|(_, v)| *v)
        .unwrap_or(0.0);

    let history_part = breakdown
        .iter()
        .find(|(k, _)| k == "history")
        .map(|(_, v)| *v)
        .unwrap_or(0.0);

    if franchise_part >= 12.0 {
        return "Продолжает начатую франшизу".into();
    }
    if franchise_part >= 8.0 {
        return "Часть франшизы, которая тебе понравилась".into();
    }

    // Настроение заявлено и совпало — это первая причина в объяснении:
    // пользователь должен видеть, что выбор настроения влияет на подборку.
    if mood_part >= WEIGHT_MOOD * 0.9 {
        return "Подобрано под настроение".into();
    }
    if time_part >= 15.0 && item.runtime.is_some() {
        return "Подходит под выбранное время".into();
    }
    // Причина подтверждается расчётом: вклад истории действительно высокий.
    if history_part >= 10.0 && matched.is_empty() {
        return "Похоже на то, что ты высоко оценивал".into();
    }
    if !matched.is_empty() {
        return format!(
            "Твои жанры: {}",
            matched
                .iter()
                .take(2)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if item.priority >= 3 {
        return "Высокий приоритет в твоём списке".into();
    }
    if time_part >= 10.0 {
        return format!("Укладывается в {} мин.", time_minutes);
    }
    "Подходит под твои предпочтения".into()
}

pub fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|t| t.with_timezone(&Utc))
        .ok()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;
    use chrono::Duration;
    use serde_json::json;
    use std::collections::HashSet;

    fn payload(title: &str, kind: &str, genres: &[&str], runtime: Option<i64>) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some(kind.into()),
            genres: Some(genres.iter().map(|s| s.to_string()).collect()),
            runtime: Some(runtime),
            priority: Some(2),
            status: Some("want".into()),
            ..Default::default()
        }
    }

    fn ctx(time: i64) -> RecommendationContext {
        RecommendationContext {
            time_minutes: time,
            mood: None,
            local_time: None,
            time_of_day: None,
        }
    }

    #[test]
    fn completed_and_dropped_not_recommended() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Хочу", "movie", &["Драма"], Some(100)))
                .unwrap();
            let finished = repo
                .create_item(&payload("Завершено", "movie", &["Драма"], Some(100)))
                .unwrap();
            repo.complete_item(&finished.id).unwrap();
            let dropped = repo
                .create_item(&payload("Брошено", "movie", &["Драма"], Some(100)))
                .unwrap();
            repo.set_item_status(&dropped.id, "dropped", None).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        assert!(recs.iter().all(|r| r.status == "want"));
        assert!(recs
            .iter()
            .all(|r| r.title != "Завершено" && r.title != "Брошено"));
    }

    #[test]
    fn deferred_hidden_until_snoozed_until() {
        let repo = repo_with(|repo| {
            let item = repo
                .create_item(&payload("Отложенное", "movie", &["Драма"], Some(100)))
                .unwrap();
            let future = (Utc::now() + Duration::days(14)).to_rfc3339();
            repo.set_item_status(
                &item.id,
                "deferred",
                Some(&ItemPayload {
                    snoozed_until: Some(Some(future)),
                    ..Default::default()
                }),
            )
            .unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        assert!(recs.iter().all(|r| r.title != "Отложенное"));

        let repo2 = repo_with(|repo| {
            let item = repo
                .create_item(&payload("Отложенное", "movie", &["Драма"], Some(100)))
                .unwrap();
            let past = (Utc::now() - Duration::days(1)).to_rfc3339();
            repo.set_item_status(
                &item.id,
                "deferred",
                Some(&ItemPayload {
                    snoozed_until: Some(Some(past)),
                    ..Default::default()
                }),
            )
            .unwrap();
        });
        let recs2 = repo2.recommendations(&ctx(120), 8).unwrap();
        assert!(
            recs2.iter().any(|r| r.title == "Отложенное"),
            "после истечения snoozedUntil запись должна вернуться"
        );
    }

    #[test]
    fn favorite_genre_gives_measurable_bonus() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Фантастика", "movie", &["Фантастика"], Some(100)))
                .unwrap();
            repo.create_item(&payload("Другое", "movie", &["Комедия"], Some(100)))
                .unwrap();
            let mut prefs = repo.get_preferences().unwrap();
            prefs.favorite_genres = vec!["Фантастика".into()];
            repo.save_preferences(&prefs).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        let sci = recs.iter().find(|r| r.title == "Фантастика").unwrap();
        let other = recs.iter().find(|r| r.title == "Другое").unwrap();
        assert!(
            sci.recommendation_score.unwrap() > other.recommendation_score.unwrap(),
            "любимый жанр должен давать измеримый бонус"
        );
    }

    #[test]
    fn high_rating_boosts_genre_preferences() {
        // Оцениваем одну фантастику на 9 — другая фантастика должна подрасти.
        let repo = repo_with(|repo| {
            let liked = repo
                .create_item(&payload("Лайкнутый", "movie", &["Фантастика"], Some(100)))
                .unwrap();
            repo.create_item(&payload(
                "Фантастика 2",
                "movie",
                &["Фантастика"],
                Some(100),
            ))
            .unwrap();
            repo.create_item(&payload("Комедия", "movie", &["Комедия"], Some(100)))
                .unwrap();
            // rate_item — транзакционная операция: оценка + событие rated.
            repo.rate_item(&liked.id, 9, None).unwrap();
            repo.complete_item(&liked.id).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        let sci2 = recs.iter().find(|r| r.title == "Фантастика 2").unwrap();
        let comedy = recs.iter().find(|r| r.title == "Комедия").unwrap();
        assert!(
            sci2.recommendation_score.unwrap() >= comedy.recommendation_score.unwrap(),
            "высокая оценка должна повышать интерес к жанру"
        );
    }

    #[test]
    fn low_rating_lowers_interest() {
        let repo = repo_with(|repo| {
            let disliked = repo
                .create_item(&payload("Не понравился", "movie", &["Ужасы"], Some(100)))
                .unwrap();
            repo.create_item(&payload("Ужас 2", "movie", &["Ужасы"], Some(100)))
                .unwrap();
            repo.create_item(&payload("Нейтрал", "series", &["Драма"], Some(40)))
                .unwrap();
            repo.rate_item(&disliked.id, 2, None).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        let horror = recs.iter().find(|r| r.title == "Ужас 2");
        let neutral = recs.iter().find(|r| r.title == "Нейтрал");
        let h = horror
            .map(|r| r.recommendation_score.unwrap())
            .unwrap_or(0.0);
        let n = neutral
            .map(|r| r.recommendation_score.unwrap())
            .unwrap_or(0.0);
        assert!(h < n, "низкая оценка должна снижать интерес ({h} vs {n})");
    }

    #[test]
    fn skip_lowers_item_but_not_genre() {
        let repo = repo_with(|repo| {
            let a = repo
                .create_item(&payload("Пропущенное", "movie", &["Фантастика"], Some(100)))
                .unwrap();
            repo.create_item(&payload(
                "Фантастика 2",
                "movie",
                &["Фантастика"],
                Some(100),
            ))
            .unwrap();
            repo.create_item(&payload(
                "Другая фантастика",
                "movie",
                &["Фантастика"],
                Some(100),
            ))
            .unwrap();
            repo.skip_item(&a.id).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        let skipped = recs.iter().find(|r| r.title == "Пропущенное");
        let other = recs.iter().find(|r| r.title == "Фантастика 2").unwrap();
        let s = skipped
            .map(|r| r.recommendation_score.unwrap())
            .unwrap_or(0.0);
        assert!(
            s < other.recommendation_score.unwrap(),
            "«Не сейчас» должен снижать повторный показ записи, но не убирать её жанр из выдачи"
        );
        assert!(recs.iter().any(|r| r.title == "Фантастика 2"));
    }

    #[test]
    fn time_does_not_exclude_books() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Книга", "book", &["Фэнтези"], None))
                .unwrap();
            repo.create_item(&payload("Манга", "manga", &["Фэнтези"], None))
                .unwrap();
        });
        let recs = repo.recommendations(&ctx(30), 8).unwrap();
        assert!(
            recs.iter().any(|r| r.title == "Книга"),
            "книга без runtime не должна исключаться из-за времени"
        );
        assert!(recs.iter().any(|r| r.title == "Манга"));
    }

    #[test]
    fn no_history_no_panic_neutral_recommendations() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Одинокое", "movie", &["Драма"], Some(90)))
                .unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        assert_eq!(recs.len(), 1);
        assert!(recs[0].recommendation_score.unwrap() > 0.0);
        assert!(!recs[0].reason.clone().unwrap_or_default().is_empty());
    }

    #[test]
    fn deterministic_same_data_same_context() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("A", "movie", &["Драма"], Some(90)))
                .unwrap();
            repo.create_item(&payload("B", "series", &["Детектив"], Some(45)))
                .unwrap();
            repo.create_item(&payload("C", "book", &["Фэнтези"], None))
                .unwrap();
        });
        // Чистый скоринг без записи показа: запись показа — осознанное
        // изменение истории (после него подборка закономерно меняется),
        // поэтому детерминизм проверяется на одном и том же состоянии БД.
        let first = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, false)
            .unwrap();
        let second = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, false)
            .unwrap();
        let key = |items: &Vec<MediaItem>| {
            items
                .iter()
                .map(|i| (i.title.clone(), i.recommendation_score))
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&first), key(&second));
    }

    #[test]
    fn short_time_prefers_short_movie() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("Короткий", "movie", &["Драма"], Some(25)))
                .unwrap();
            repo.create_item(&payload("Длинный", "movie", &["Драма"], Some(200)))
                .unwrap();
        });
        let recs = repo.recommendations(&ctx(30), 8).unwrap();
        let short = recs.iter().find(|r| r.title == "Короткий").unwrap();
        let long = recs.iter().find(|r| r.title == "Длинный").unwrap();
        assert!(short.recommendation_score.unwrap() > long.recommendation_score.unwrap());
    }

    // ---- Разнообразие и показы (PROMPT §2) ----

    #[test]
    fn shown_items_get_diversity_penalty_and_refresh_pushes_out() {
        // Две записи; первая выдача показывает обе. Второй вызов (после
        // «Обновить») должен активно вытеснять недавно показанных.
        let repo = repo_with(|repo| {
            for title in ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"] {
                repo.create_item(&payload(title, "movie", &["Драма"], Some(90)))
                    .unwrap();
            }
        });
        let first = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, true)
            .unwrap();
        assert_eq!(first.len(), 8);
        // Событие показа записано со списком ID.
        let shown_actions: Vec<_> = repo
            .list_actions(100)
            .unwrap()
            .into_iter()
            .filter(|a| a.action_type == "recommendation_shown")
            .collect();
        assert_eq!(shown_actions.len(), 1);
        let ids = shown_actions[0].value.as_ref().unwrap()["itemIds"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(ids, 8);

        // «Обновить»: фиксируем refresh и считаем новую выдачу.
        repo.record_action(
            None,
            crate::actions::action_type::RECOMMENDATIONS_REFRESHED,
            Some(json!({ "context": { "timeMinutes": 120 } })),
        )
        .unwrap();
        let second = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, true)
            .unwrap();
        // Библиотека из 10 записей, лимит 8: показанные вытеснены — выдача
        // должна заметно отличаться (вошли непоказанные I/J).
        let first_ids: HashSet<String> = first.iter().map(|i| i.id.clone()).collect();
        let new_entries = second.iter().filter(|i| !first_ids.contains(&i.id)).count();
        assert!(
            new_entries >= 2,
            "после обновления должны появиться новые записи, новых: {new_entries}"
        );
    }

    #[test]
    fn small_library_never_empty_because_of_penalties() {
        // Единственная запись недавно показана и «обновлена» — тем не менее
        // подборка не должна быть пустой (PROMPT §2: повторы допустимы).
        let repo = repo_with(|repo| {
            let only = repo
                .create_item(&payload("Единственное", "movie", &["Драма"], Some(90)))
                .unwrap();
            repo.record_action(Some(&only.id), crate::actions::action_type::SKIPPED, None)
                .unwrap();
            repo.record_action(
                None,
                crate::actions::action_type::RECOMMENDATIONS_REFRESHED,
                None,
            )
            .unwrap();
            repo.record_shown_items(std::slice::from_ref(&only.id))
                .unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        assert!(
            !recs.is_empty(),
            "при существующих кандидатах подборка не пустеет из-за штрафов"
        );
    }

    #[test]
    fn fallback_returns_item_even_when_penalty_drops_score_below_zero() {
        let repo = repo_with(|repo| {
            let weak = repo
                .create_item(&ItemPayload {
                    title: Some("Слабая запись".into()),
                    item_type: Some("video".into()),
                    status: Some("want".into()),
                    priority: Some(1),
                    ..Default::default()
                })
                .unwrap();
            repo.skip_item(&weak.id).unwrap();
        });
        let recs = repo.recommendations(&ctx(120), 8).unwrap();
        assert_eq!(recs.len(), 1, "кандидат не исчезает из-за штрафа");
        assert_eq!(recs[0].title, "Слабая запись");
    }

    #[test]
    fn refresh_penalty_decays_and_uses_previous_item_ids() {
        let repo = repo_with(|repo| {
            repo.create_item(&payload("A", "movie", &["Драма"], Some(90)))
                .unwrap();
        });
        let item = repo.list_items(&Default::default()).unwrap().remove(0);
        let now = Utc::now();
        let shown = |days_ago: i64| UserAction {
            id: "shown".into(),
            item_id: None,
            action_type: "recommendation_shown".into(),
            value: Some(json!({"itemIds": [item.id]})),
            created_at: (now - Duration::days(days_ago)).to_rfc3339(),
        };
        let refresh = |value: serde_json::Value, days_ago: i64| UserAction {
            id: "refresh".into(),
            item_id: None,
            action_type: "recommendations_refreshed".into(),
            value: Some(value),
            created_at: (now - Duration::days(days_ago)).to_rfc3339(),
        };

        // Свежий показ — штраф есть; старый (4 дня) — уже нет.
        let fresh = recency_penalty(&item, &[shown(0)], now, false).unwrap().1;
        assert!(fresh < 0.0);
        assert!(recency_penalty(&item, &[shown(4)], now, false).is_none());
        // Штраф затухает: 2 дня слабее, чем 0.
        let older = recency_penalty(&item, &[shown(2)], now, false).unwrap().1;
        assert!(older > fresh, "штраф должен постепенно затухать");

        // «Обновить» с exact previousItemIds штрафует сильнее обычного показа.
        let with_refresh = recency_penalty(
            &item,
            &[shown(0), refresh(json!({"previousItemIds": [item.id]}), 0)],
            now,
            false,
        )
        .unwrap()
        .1;
        assert!(
            with_refresh < fresh,
            "refresh выталкивает показанное сильнее ({with_refresh} vs {fresh})"
        );
        // Без previousItemIds и без показа refresh сам по себе не наказывает.
        assert!(recency_penalty(&item, &[refresh(json!({}), 0)], now, false).is_none());
    }

    #[test]
    fn refresh_never_returns_identical_set_when_alternatives_exist() {
        let repo = repo_with(|repo| {
            for title in ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"] {
                repo.create_item(&payload(title, "movie", &["Драма"], Some(90)))
                    .unwrap();
            }
        });
        let first = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, true)
            .unwrap();
        let first_ids: Vec<String> = first.iter().map(|item| item.id.clone()).collect();
        repo.record_action(
            None,
            crate::actions::action_type::RECOMMENDATIONS_REFRESHED,
            Some(json!({"previousItemIds": first_ids})),
        )
        .unwrap();
        let second = repo
            .recommendations_with_clock(&ctx(120), 8, &Clock::Local, true)
            .unwrap();
        let second_ids: Vec<String> = second.iter().map(|item| item.id.clone()).collect();
        assert_ne!(first_ids, second_ids, "обновление меняет состав подборки");
        assert_eq!(second.len(), 8);
        assert!(
            second_ids.iter().any(|id| !first_ids.contains(id)),
            "после refresh появляется хотя бы одна новая запись"
        );
    }

    #[test]
    fn shown_event_not_duplicated_on_rapid_renders() {
        // Два подряд идущих вызова рекомендаций (переключение фильтров)
        // не должны плодить события показа.
        let repo = repo_with(|repo| {
            repo.create_item(&payload("A", "movie", &["Драма"], Some(90)))
                .unwrap();
        });
        repo.recommendations(&ctx(120), 8).unwrap();
        repo.recommendations(&ctx(120), 8).unwrap();
        let shown_count = repo
            .list_actions(100)
            .unwrap()
            .into_iter()
            .filter(|a| a.action_type == "recommendation_shown")
            .count();
        assert_eq!(
            shown_count, 1,
            "rate-limit показов: частые рендеры не пишут новые события"
        );
    }
}
