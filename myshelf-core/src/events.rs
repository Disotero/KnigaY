//! Универсальная система событийных календарей (PROMPT §3).
//!
//! Новый год — лишь одно из событий, а не единственный зашитый календарь.
//! Система по локальной дате определяет активные периоды (встроенные
//! определения + пользовательские события в БД), для каждого автоматически
//! подбирает произведения из личной библиотеки по тегам/жанрам/названию
//! и генерирует календарь на период события.
//!
//! Хранение: `event_calendar_entries` (миграция 3). Каждый экземпляр
//! календаря имеет ID события, ключ периода (год для ежегодных,
//! дата начала для разовых), слот и назначение. Старый новогодний
//! адвент из `advent_entries` переносится миграцией без потерь.

use crate::clock::Clock;
use crate::dto::{ActiveEventSummary, EventCalendar, EventDay, EventInfo, MediaItem};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use chrono::{Datelike, NaiveDate};
use rusqlite::params;

/// Максимальная длина календаря события (защита от опечаток в определениях).
const MAX_DAYS: i64 = 62;

/// Нормализованные критерии события: теги, жанры, ключевые слова, типы.
type NormalizedEventCriteria = (Vec<String>, Vec<String>, Vec<String>, Vec<String>);

/// Определение события: дата рассчитывается от локального года.
#[derive(Debug, Clone)]
pub struct EventDefinition {
    /// Уникальный ID («new_year», «halloween», «user_…»).
    pub id: String,
    pub name: String,
    pub description: String,
    /// (месяц, день) начала периода.
    pub start: (u32, u32),
    /// Длительность календаря в днях.
    pub days: i64,
    /// Ежегодное (true) или разовое (false).
    pub annual: bool,
    /// Приоритет: больше — первичнее на главной.
    pub priority: i64,
    /// Теги произведений.
    pub tags: Vec<String>,
    /// Подстроки жанров (регистронезависимо).
    pub genres: Vec<String>,
    /// Ключевые слова в названии/описании (регистронезависимо).
    pub keywords: Vec<String>,
    /// Допустимые типы произведений; пусто = любые.
    pub item_types: Vec<String>,
}

impl EventDefinition {
    /// Публичный матчер: используется и календарями, и `advent::is_seasonal`.
    ///
    /// Намеренно консервативен: теги — точное совпадение, жанры — полное
    /// название или его начало (для падежных форм), ключевые слова — только
    /// явные тематические слова. Пустые критерии не означают «подходит всё».
    /// Так календарь не захватывает всю библиотеку из-за общего жанра.
    pub fn matches(&self, item: &MediaItem) -> bool {
        // 1. Специальные теги — сильнейший сигнал.
        let tags_hit = item.tags.iter().any(|t| {
            self.tags
                .iter()
                .any(|tag| t.trim().eq_ignore_ascii_case(tag.trim()))
        });
        if tags_hit {
            return true;
        }
        // 2. Жанры: точное название или начало слова («романтическая» →
        // «романтическ»), без произвольной подстроки в середине.
        let genres_hit = item.genres.iter().any(|g| {
            let lower = g.trim().to_lowercase();
            if lower.is_empty() {
                return false;
            }
            self.genres.iter().any(|needle| {
                let needle = needle.trim().to_lowercase();
                !needle.is_empty() && (lower == needle || lower.starts_with(&needle))
            })
        });
        if genres_hit {
            return true;
        }
        // 3. Название/описание — только по явным ключевым словам события
        // («рождество», «хэллоуин»…); сомнительных совпадений не берём.
        let haystack = format!(
            "{} {}",
            item.title.to_lowercase(),
            item.description
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
        );
        self.keywords
            .iter()
            .map(|k| k.trim().to_lowercase())
            .any(|k| !k.is_empty() && haystack.contains(&k))
    }

    /// Есть ли у события содержательный критерий отбора. Событие без тегов,
    /// жанров и ключевых слов не должно подхватывать всю библиотеку.
    pub fn has_selection_criteria(&self) -> bool {
        self.tags.iter().any(|t| !t.trim().is_empty())
            || self.genres.iter().any(|g| !g.trim().is_empty())
            || self.keywords.iter().any(|k| !k.trim().is_empty())
    }

    /// Ключ конкретного экземпляра периода: год начала для ежегодных,
    /// полная дата начала для пользовательских разовых.
    fn period_key(&self, start_date: NaiveDate) -> String {
        if self.annual {
            format!("{}-{}", self.id, start_date.year())
        } else {
            format!("{}-{}", self.id, start_date)
        }
    }
}

/// Встроенные события. Список расширяется добавлением записи — основная
/// логика календаря при этом не меняется (PROMPT §3.1).
pub fn builtin_events() -> Vec<EventDefinition> {
    vec![
        EventDefinition {
            id: "new_year".into(),
            name: "Новогодний адвент".into(),
            description: "Новогодние и рождественские произведения твоей полки — по одному в день."
                .into(),
            start: (12, 1),
            days: 31,
            annual: true,
            priority: 100,
            tags: vec![
                "christmas".into(),
                "new-year".into(),
                "новый год".into(),
                "рождество".into(),
            ],
            genres: vec![
                "рождеств".into(),
                "рождественск".into(),
                "новогодн".into(),
                "новогодняя".into(),
            ],
            keywords: vec![
                "новый год".to_string(),
                "рождество".to_string(),
                "новогодн".to_string(),
            ],
            item_types: vec![],
        },
        EventDefinition {
            id: "halloween".into(),
            name: "Хэллоуин-календарь".into(),
            description:
                "Последняя неделя октября: хорроры, триллеры и мистика из твоей библиотеки.".into(),
            start: (10, 24),
            days: 8,
            annual: true,
            priority: 90,
            tags: vec!["halloween".into(), "хэллоуин".into(), "horror".into()],
            genres: vec![
                "ужасы".into(),
                "ужас".into(),
                "хоррор".into(),
                "мистика".into(),
                "триллер".into(),
            ],
            keywords: vec!["хэллоуин".to_string(), "halloween".to_string()],
            item_types: vec![],
        },
        EventDefinition {
            id: "valentine".into(),
            name: "Февраль романтики".into(),
            description: "14 дней до Дня святого Валентина: любовные истории из твоей коллекции."
                .into(),
            start: (2, 1),
            days: 14,
            annual: true,
            priority: 80,
            tags: vec!["valentine".into(), "romance".into(), "романтика".into()],
            genres: vec!["романт".into(), "любовн".into()],
            keywords: vec![],
            item_types: vec![],
        },
        EventDefinition {
            id: "summer".into(),
            name: "Летний сезон".into(),
            description: "Лёгкие летние приключения и путешествия всё лето.".into(),
            start: (6, 1),
            days: 62,
            annual: true,
            priority: 40,
            tags: vec!["summer".into(), "лето".into()],
            // Никаких общих «приключений» и «комедий»: летний календарь
            // должен собираться по явным тегам/словам, а не по половине полки.
            genres: vec![],
            keywords: vec![
                "летние каникулы".to_string(),
                "лето".to_string(),
                "пляж".to_string(),
                "отпуск".to_string(),
            ],
            item_types: vec![],
        },
        EventDefinition {
            id: "autumn".into(),
            name: "Осенняя атмосфера".into(),
            description: "Атмосферные детективы и мистика осени.".into(),
            start: (9, 15),
            days: 30,
            annual: true,
            priority: 40,
            tags: vec!["autumn".into(), "осень".into()],
            genres: vec!["детектив".into(), "нуар".into()],
            keywords: vec!["осень".to_string(), "дождлив".to_string()],
            item_types: vec![],
        },
        EventDefinition {
            id: "spring".into(),
            name: "Весеннее обновление".into(),
            description: "Весенние подборки на вашу полку.".into(),
            start: (3, 1),
            days: 21,
            annual: true,
            priority: 40,
            tags: vec!["spring".into(), "весна".into()],
            genres: vec![],
            keywords: vec!["весна".to_string(), "весенн".to_string()],
            item_types: vec![],
        },
    ]
}

/// Кука событий для сессии: активен ли период на дату.
pub struct ActiveEvent {
    pub definition: EventDefinition,
    /// Реальная локальная дата начала периода в этом году.
    pub start_date: NaiveDate,
    /// Номер дня 0..days-1 (сегодняшний слот), если период активен.
    pub today_slot: i64,
}

/// Ежегодное событие: start (month, day) пересчитывается на текущий год.
/// Если дата начала уже прошла, а период ещё идёт — тоже активен.
pub fn resolve_annual(def: &EventDefinition, today: NaiveDate) -> Option<ActiveEvent> {
    let year = today.year();
    let start_date = NaiveDate::from_ymd_opt(year, def.start.0, def.start.1)?;
    let end_date = start_date
        .checked_add_signed(chrono::Duration::days(def.days))
        .unwrap_or(start_date);
    if today < start_date {
        // Период ещё не начался в этом году. Важно: событие, начинающееся
        // в конце года (например, летнее 1 июня), не активируется задним
        // числом прошлой даты; а начавшееся в декабре прошлого года
        // (новый год с 1 декабря) на январе уже завершено — не активно.
        return None;
    }
    if today >= end_date {
        return None;
    }
    let slot = (today - start_date).num_days();
    Some(ActiveEvent {
        definition: def.clone(),
        start_date,
        today_slot: slot,
    })
}

/// Нормализует критерии пользовательского события и требует хотя бы один
/// содержательный сигнал. Без него событие совпало бы со всей библиотекой,
/// поэтому создание/редактирование такого события отклоняется.
fn normalize_event_criteria(
    tags: &[String],
    genres: &[String],
    keywords: &[String],
    item_types: &[String],
) -> Result<NormalizedEventCriteria> {
    let tags = crate::tags::normalize_tags(tags)?;
    let genres = crate::tags::normalize_tags(genres)?;
    let keywords = crate::tags::normalize_tags(keywords)?;
    if tags.is_empty() && genres.is_empty() && keywords.is_empty() {
        return Err(MyShelfError::Validation(
            "У события должен быть хотя бы один тег, жанр или ключевое слово".into(),
        ));
    }
    let mut normalized_types: Vec<String> = Vec::new();
    for raw in item_types {
        let item_type = raw.trim();
        if item_type.is_empty() {
            continue;
        }
        if !crate::dto::is_valid_item_type(item_type) {
            return Err(MyShelfError::Validation(format!(
                "Неизвестный тип произведения в событии: {item_type}"
            )));
        }
        if !normalized_types
            .iter()
            .any(|existing| existing == item_type)
        {
            normalized_types.push(item_type.to_string());
        }
    }
    Ok((tags, genres, keywords, normalized_types))
}

impl Repository {
    /// Все события, активные на локальную дату: встроенные + пользовательские.
    /// Пользовательские события хранятся в БД и добавляются без изменений
    /// основной логики (PROMPT §3.1: «день рождения», «марафон», …).
    pub fn active_events(&self) -> Result<Vec<ActiveEvent>> {
        self.active_events_with_clock(&Clock::Local)
    }

    pub fn active_events_with_clock(&self, clock: &Clock) -> Result<Vec<ActiveEvent>> {
        let today = clock.local_date();
        let mut result: Vec<ActiveEvent> = Vec::new();
        for def in builtin_events() {
            if let Some(active) = resolve_annual(&def, today) {
                result.push(active);
            }
        }
        // Пользовательские события.
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, start_date, end_date, days, annual, priority,
                    tags, genres, keywords, item_types
             FROM user_events ORDER BY priority DESC",
        )?;
        let rows = stmt
            .query_map([], user_event_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for def in rows {
            let start = NaiveDate::parse_from_str(&def.start_iso, "%Y-%m-%d")
                .or_else(|_| NaiveDate::parse_from_str(&def.start_iso, "%Y-%m-%dT%H:%M:%S%.f"))
                .map_err(|e| {
                    MyShelfError::Database(format!("повреждена дата события {}: {e}", def.id))
                })?;
            let days = def.days;
            if days <= 0 || days > MAX_DAYS {
                continue;
            }
            if def.annual {
                let annual_def = EventDefinition {
                    id: def.id.clone(),
                    name: def.name.clone(),
                    description: def.description.clone(),
                    start: (start.month(), start.day()),
                    days,
                    annual: true,
                    priority: def.priority,
                    tags: def.tags.clone(),
                    genres: def.genres.clone(),
                    keywords: def.keywords.clone(),
                    item_types: def.item_types.clone(),
                };
                if let Some(active) = resolve_annual(&annual_def, today) {
                    result.push(active);
                }
            } else if today >= start {
                let end = start
                    .checked_add_signed(chrono::Duration::days(days))
                    .unwrap_or(start);
                if today < end {
                    let slot = (today - start).num_days();
                    result.push(ActiveEvent {
                        definition: EventDefinition {
                            id: def.id.clone(),
                            name: def.name.clone(),
                            description: def.description.clone(),
                            start: (start.month(), start.day()),
                            days,
                            annual: false,
                            priority: def.priority,
                            tags: def.tags.clone(),
                            genres: def.genres.clone(),
                            keywords: def.keywords.clone(),
                            item_types: def.item_types.clone(),
                        },
                        start_date: start,
                        today_slot: slot,
                    });
                }
            }
        }
        // Сортировка по приоритету (главный кандидат — первым).
        result.sort_by(|a, b| {
            b.definition
                .priority
                .cmp(&a.definition.priority)
                .then_with(|| a.definition.id.cmp(&b.definition.id))
        });
        Ok(result)
    }

    /// Календарь для конкретного события (генерация при необходимости).
    pub fn event_calendar(&self, event_id: &str, clock: &Clock) -> Result<EventCalendar> {
        let events = self.active_events_with_clock(clock)?;
        let Some(active) = events.iter().find(|e| e.definition.id == event_id) else {
            return Err(MyShelfError::Validation("Событие сейчас не активно".into()));
        };
        self.build_event_calendar(active, clock)
    }

    /// Главный календарь (для bootstrap): приоритетное событие с валидной
    /// подборкой. Событие без подходящих произведений не показывается
    /// (PROMPT §3.3: пустой/фиктивный календарь запрещён).
    pub fn seasonal_calendar_with_clock(
        &self,
        clock: &Clock,
        events: &[ActiveEvent],
    ) -> Result<EventCalendar> {
        let prefs = self.get_preferences()?;
        if !prefs.seasonal_calendar {
            return Ok(EventCalendar::inactive(clock.local_date()));
        }
        for event in events {
            let calendar = self.build_event_calendar(event, clock)?;
            if calendar.active {
                return Ok(calendar);
            }
        }
        Ok(EventCalendar::inactive(clock.local_date()))
    }

    pub fn seasonal_calendar(&self) -> Result<EventCalendar> {
        let clock = Clock::Local;
        let events = self.active_events_with_clock(&clock)?;
        self.seasonal_calendar_with_clock(&clock, &events)
    }

    /// Краткие описания активных событий для экрана «События».
    /// Календарь без подходящих произведений сюда не попадает.
    pub fn active_event_summaries(&self) -> Result<Vec<ActiveEventSummary>> {
        self.active_event_summaries_with_clock(&Clock::Local)
    }

    pub fn active_event_summaries_with_clock(
        &self,
        clock: &Clock,
    ) -> Result<Vec<ActiveEventSummary>> {
        let events = self.active_events_with_clock(clock)?;
        let mut result = Vec::new();
        for event in &events {
            if let Ok(calendar) = self.build_event_calendar(event, clock) {
                if calendar.active {
                    result.push(ActiveEventSummary {
                        event_id: calendar.event_id,
                        name: calendar.event_name,
                        description: calendar.description,
                        start_date: calendar.start_date,
                        end_date: calendar.end_date,
                        days: calendar.days.len() as i64,
                        today_slot: calendar.today_slot,
                        priority: calendar.priority,
                    });
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn build_event_calendar(
        &self,
        event: &ActiveEvent,
        clock: &Clock,
    ) -> Result<EventCalendar> {
        let today = clock.local_date();
        let def = &event.definition;
        let days = def.days;
        // Событие без тегов/жанров/ключевых слов не подхватывает всю полку:
        // пустой критерий — это отсутствие календаря, а не «подходит всё».
        if !def.has_selection_criteria() {
            return Ok(EventCalendar::inactive(today));
        }
        // Подбор произведений события (PROMPT §3.3).
        let all_items = self.list_items(&crate::dto::ItemFilters::default())?;
        let eligible: Vec<MediaItem> = all_items
            .iter()
            .filter(|item| def.item_types.is_empty() || def.item_types.contains(&item.item_type))
            .filter(|item| def.matches(item))
            .cloned()
            .collect();
        if eligible.is_empty() {
            return Ok(EventCalendar::inactive(today));
        }

        let period_key = def.period_key(event.start_date);

        // Открытые назначения читаем до пересоздания:
        // открытые дни неприкосновенны (PROMPT §3.4).
        let existing = self.read_entries(&period_key)?;
        let today_slot = event.today_slot;

        // Дозаполнение: удалённые записи заменяются; позднее добавленные
        // произведения попадают в ещё не открытые слоты (PROMPT §3.4).
        // Неприкосновенны: открытые слоты и слоты уже прошедших дней.
        let live_ids: std::collections::HashSet<&str> =
            all_items.iter().map(|i| i.id.as_str()).collect();
        let keep: Vec<&EntryRow> = existing
            .iter()
            .filter(|e| {
                let intact = live_ids.contains(e.item_id.as_str());
                intact && (e.opened_at.is_some() || e.slot <= today_slot)
            })
            .collect();

        let missing_slots: Vec<i64> = (0..days)
            .filter(|slot| !keep.iter().any(|e| e.slot == *slot))
            .collect();
        if !missing_slots.is_empty() {
            self.fill_slots(
                &period_key,
                event,
                &eligible,
                &keep,
                &missing_slots,
                today_slot,
            )?;
        }

        // Читаем итоговые назначения.
        let rows = self.read_entries(&period_key)?;
        let by_slot: Vec<EntryRow> = rows;
        let item_by_id: Vec<(String, MediaItem)> = all_items
            .iter()
            .map(|i| (i.id.clone(), i.clone()))
            .collect();
        let find_item = |id: &str| -> Option<MediaItem> {
            item_by_id
                .iter()
                .find(|(iid, _)| iid == id)
                .map(|(_, item)| item.clone())
        };

        let day_list: Vec<EventDay> = (0..days)
            .map(|slot| {
                let entry = by_slot.iter().find(|e| e.slot == slot);
                let item = entry.and_then(|e| find_item(&e.item_id));
                let opened =
                    entry.map(|e| e.opened_at.is_some()).unwrap_or(false) || slot < today_slot;
                EventDay {
                    slot,
                    item,
                    locked: slot > today_slot,
                    opened,
                    is_today: slot == today_slot,
                }
            })
            .collect();

        Ok(EventCalendar {
            active: true,
            event_id: def.id.clone(),
            event_name: def.name.clone(),
            description: def.description.clone(),
            start_date: event.start_date.to_string(),
            end_date: event
                .start_date
                .checked_add_signed(chrono::Duration::days(days - 1))
                .unwrap_or(event.start_date)
                .to_string(),
            days: day_list,
            eligible_count: eligible.len() as i64,
            today_slot,
            period_key,
            priority: def.priority,
        })
    }

    /// Открытие слота: будущие запрещены; сегодняшний и прошедшие — можно.
    pub fn open_event_day(&self, event_id: &str, slot: i64, clock: &Clock) -> Result<MediaItem> {
        let events = self.active_events_with_clock(clock)?;
        let Some(event) = events.iter().find(|e| e.definition.id == event_id) else {
            return Err(MyShelfError::Validation("Событие сейчас не активно".into()));
        };
        if slot < 0 || slot >= event.definition.days {
            return Err(MyShelfError::Validation(format!(
                "День вне диапазона события (1..={})",
                event.definition.days
            )));
        }
        if slot > event.today_slot {
            return Err(MyShelfError::Validation(
                "Этот день ещё закрыт — откроется позже".into(),
            ));
        }
        // Календарь должен существовать (bootstrap/страница события его
        // строят; открытие валидирует и лениво генерирует).
        let calendar = self.build_event_calendar(event, clock)?;
        if !calendar.active {
            // Подходящих произведений нет — открытых дней тоже нет.
            return Err(MyShelfError::Validation(
                "Нет подходящих произведений для этого события".into(),
            ));
        }
        let period_key = calendar.period_key;
        let entry = self
            .read_entries(&period_key)?
            .into_iter()
            .find(|e| e.slot == slot)
            .ok_or(MyShelfError::AdventAssignment)?;
        let item = self.get_item(&entry.item_id)?;
        if entry.opened_at.is_none() {
            self.conn().execute(
                "UPDATE event_calendar_entries SET opened_at = ?3
                 WHERE period_key = ?1 AND slot = ?2",
                params![period_key, slot, clock.now_rfc3339()],
            )?;
        }
        Ok(item)
    }

    fn read_entries(&self, period_key: &str) -> Result<Vec<EntryRow>> {
        let mut stmt = self.conn().prepare(
            "SELECT slot, item_id, opened_at
             FROM event_calendar_entries WHERE period_key = ?1 ORDER BY slot",
        )?;
        let rows = stmt
            .query_map(params![period_key], |row| {
                Ok(EntryRow {
                    slot: row.get(0)?,
                    item_id: row.get(1)?,
                    opened_at: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Детерминированная раскладка: seed = период; повторы не в соседних
    /// слотах; позднее добавленные записи приоритетнее для незакрытых дней.
    fn fill_slots(
        &self,
        period_key: &str,
        event: &ActiveEvent,
        eligible: &[MediaItem],
        keep: &[&EntryRow],
        missing: &[i64],
        _today_slot: i64,
    ) -> Result<()> {
        let n = eligible.len().max(1);
        // Порядок: позднее добавленные первыми (их ещё не видели в календаре),
        // затем остальные; перемешивание детерминированное по периоду.
        let mut pool: Vec<&MediaItem> = eligible.iter().collect();
        pool.sort_by(|a, b| b.added_at.cmp(&a.added_at).then_with(|| a.id.cmp(&b.id)));

        let mut seed: u64 = period_key
            .bytes()
            .map(|b| (seed_shift(b) as u64).wrapping_mul(0x100000001b3))
            .fold(0x9E3779B97F4A7C15u64, |acc, x| acc ^ x)
            | 1;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let order: Vec<usize> = {
            let mut idx: Vec<usize> = (0..pool.len()).collect();
            for i in (1..idx.len()).rev() {
                let j = (next() % (i as u64 + 1)) as usize;
                idx.swap(i, j);
            }
            idx
        };

        // План строится для ВСЕХ слотов периода от одного seed: и заполненных
        // (keep), и отсутствующих. Тогда дозаполнение недостающих слотов
        // детерминированно и не зависит от того, какие слоты уже есть.
        let mut planned: Vec<Option<String>> = vec![None; event.definition.days as usize];
        {
            let mut prev: Option<String> = None;
            let mut cursor = 0usize;
            for slot in 0..event.definition.days {
                let mut chosen = pool[order[cursor % order.len()]].id.clone();
                if n > 1 {
                    let mut tries = 0;
                    while Some(chosen.clone()) == prev && tries < n {
                        cursor += 1;
                        chosen = pool[order[cursor % order.len()]].id.clone();
                        tries += 1;
                    }
                }
                prev = Some(chosen.clone());
                planned[slot as usize] = Some(chosen);
                cursor += 1;
            }
        }
        // keep-слоты сохраняют прежние назначения (открытые дни, история).
        for entry in keep {
            if (0..event.definition.days).contains(&entry.slot) {
                planned[entry.slot as usize] = Some(entry.item_id.clone());
            }
        }

        let tx = self.conn().unchecked_transaction()?;
        for &slot in missing {
            let item_id = planned[slot as usize]
                .clone()
                .unwrap_or_else(|| pool[order[(slot as usize) % order.len()]].id.clone());
            tx.execute(
                "INSERT INTO event_calendar_entries
                    (id, event_id, period_key, start_date, end_date, slot, item_id,
                     opened_at, generated_from)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 'auto')
                 ON CONFLICT(period_key, slot) DO UPDATE SET item_id = excluded.item_id",
                params![
                    crate::repository::new_id(&format!("ev_{period_key}")),
                    event.definition.id,
                    period_key,
                    event.start_date.to_string(),
                    event
                        .start_date
                        .checked_add_signed(chrono::Duration::days(event.definition.days - 1))
                        .unwrap_or(event.start_date)
                        .to_string(),
                    slot,
                    item_id
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Создание пользовательского события (день рождения, марафон, …).
    /// Валидирует даты и длину; после этого событие автоматически
    /// подхватывается активными календарями без изменения логики.
    /// Много аргументов — плоский контракт Tauri-команды; группировка
    /// в структуру скрывала бы поля от serde-контракта frontend.
    #[allow(clippy::too_many_arguments)]
    pub fn create_user_event(
        &self,
        name: &str,
        description: &str,
        start_date: &str,
        days: i64,
        annual: bool,
        priority: i64,
        tags: &[String],
        genres: &[String],
        keywords: &[String],
        item_types: &[String],
    ) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(MyShelfError::Validation(
                "Название события обязательно (до 80 символов)".into(),
            ));
        }
        if !(1..=MAX_DAYS).contains(&days) {
            return Err(MyShelfError::Validation(format!(
                "Длина календаря — от 1 до {MAX_DAYS} дней"
            )));
        }
        let start = NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
            .map_err(|_| MyShelfError::Validation("Дата начала должна быть ГГГГ-ММ-ДД".into()))?;
        let (tags, genres, keywords, item_types) =
            normalize_event_criteria(tags, genres, keywords, item_types)?;
        let id = crate::repository::new_id("uev");
        self.conn().execute(
            "INSERT INTO user_events
                (id, name, description, start_date, end_date, days, annual, priority,
                 tags, genres, keywords, item_types, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                id,
                name,
                description.trim(),
                start.to_string(),
                start
                    .checked_add_signed(chrono::Duration::days(days - 1))
                    .unwrap_or(start)
                    .to_string(),
                days,
                annual,
                priority,
                serde_json::to_string(&tags)?,
                serde_json::to_string(&genres)?,
                serde_json::to_string(&keywords)?,
                serde_json::to_string(&item_types)?,
                chrono::Utc::now().to_rfc3339()
            ],
        )?;
        Ok(id)
    }

    /// Список пользовательских событий (для раздела событий).
    pub fn list_user_events(&self) -> Result<Vec<EventInfo>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, description, start_date, end_date, days, annual, priority,
                    tags, genres, keywords, item_types
             FROM user_events ORDER BY priority DESC, start_date",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let tags: String = row.get(8)?;
                let genres: String = row.get(9)?;
                let keywords: String = row.get(10)?;
                let item_types: String = row.get(11)?;
                Ok(EventInfo {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    start_date: row.get(3)?,
                    end_date: row.get(4)?,
                    days: row.get(5)?,
                    annual: row.get(6)?,
                    priority: row.get(7)?,
                    custom: true,
                    tags: serde_json::from_str(&tags).unwrap_or_default(),
                    genres: serde_json::from_str(&genres).unwrap_or_default(),
                    keywords: serde_json::from_str(&keywords).unwrap_or_default(),
                    item_types: serde_json::from_str(&item_types).unwrap_or_default(),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Редактирование пользовательского события. Назначения календаря
    /// (включая открытые дни) не удаляются: при следующей генерации
    /// сохраняются существующие слоты, а новые произведения добавляются
    /// только в свободные/будущие дни.
    #[allow(clippy::too_many_arguments)]
    pub fn update_user_event(
        &self,
        id: &str,
        name: &str,
        description: &str,
        start_date: &str,
        days: i64,
        annual: bool,
        priority: i64,
        tags: &[String],
        genres: &[String],
        keywords: &[String],
        item_types: &[String],
    ) -> Result<EventInfo> {
        if builtin_events().iter().any(|d| d.id == id) {
            return Err(MyShelfError::Validation(
                "встроенное событие изменить нельзя".into(),
            ));
        }
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(MyShelfError::Validation(
                "Название события обязательно (до 80 символов)".into(),
            ));
        }
        if !(1..=MAX_DAYS).contains(&days) {
            return Err(MyShelfError::Validation(format!(
                "Длина календаря — от 1 до {MAX_DAYS} дней"
            )));
        }
        let start = NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
            .map_err(|_| MyShelfError::Validation("Дата начала должна быть ГГГГ-ММ-ДД".into()))?;
        let (tags, genres, keywords, item_types) =
            normalize_event_criteria(tags, genres, keywords, item_types)?;
        let end = start
            .checked_add_signed(chrono::Duration::days(days - 1))
            .unwrap_or(start);

        // Старые значения нужны, чтобы перенести назначения календаря на
        // новый период (включая открытые дни) при смене даты/повторяемости.
        let old: Option<(String, bool)> = self
            .conn()
            .query_row(
                "SELECT start_date, annual FROM user_events WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        let Some((old_start_raw, old_annual)) = old else {
            return Err(MyShelfError::NotFound);
        };
        let old_start = NaiveDate::parse_from_str(&old_start_raw, "%Y-%m-%d").map_err(|_| {
            MyShelfError::Database(format!("повреждена дата события {id}: {old_start_raw}"))
        })?;

        let today = Clock::Local.local_date();
        let new_period = if annual {
            format!("{}-{}", id, today.year())
        } else {
            format!("{}-{}", id, start)
        };
        // Для ежегодного события текущий период — год локальной даты;
        // назначения прошлого года не должны перетирать текущие.
        let old_period = if old_annual {
            let current = format!("{}-{}", id, today.year());
            let exists: i64 = self.conn().query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE event_id = ?1 AND period_key = ?2",
                params![id, current],
                |row| row.get(0),
            )?;
            if exists > 0 {
                current
            } else {
                format!("{}-{}", id, old_start.year())
            }
        } else {
            format!("{}-{}", id, old_start)
        };

        let tx = self.conn().unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE user_events SET name=?2, description=?3, start_date=?4, end_date=?5,
                days=?6, annual=?7, priority=?8, tags=?9, genres=?10, keywords=?11,
                item_types=?12 WHERE id=?1",
            params![
                id,
                name,
                description.trim(),
                start.to_string(),
                end.to_string(),
                days,
                annual,
                priority,
                serde_json::to_string(&tags)?,
                serde_json::to_string(&genres)?,
                serde_json::to_string(&keywords)?,
                serde_json::to_string(&item_types)?,
            ],
        )?;
        if changed == 0 {
            return Err(MyShelfError::NotFound);
        }
        if old_period != new_period {
            // Новый период мог существовать при предыдущих правках: старые
            // назначения текущего события считаем актуальнее.
            tx.execute(
                "DELETE FROM event_calendar_entries WHERE event_id = ?1 AND period_key = ?2",
                params![id, new_period],
            )?;
            tx.execute(
                "UPDATE event_calendar_entries
                    SET event_id = ?1, period_key = ?2, start_date = ?3, end_date = ?4
                  WHERE event_id = ?1 AND period_key = ?5",
                params![
                    id,
                    new_period,
                    start.to_string(),
                    end.to_string(),
                    old_period
                ],
            )?;
        }
        // Укороченный календарь не оставляет слотов за пределами периода.
        tx.execute(
            "DELETE FROM event_calendar_entries
              WHERE event_id = ?1 AND (slot < 0 OR slot >= ?2)",
            params![id, days],
        )?;
        tx.commit()?;
        self.list_user_events()?
            .into_iter()
            .find(|event| event.id == id)
            .ok_or(MyShelfError::NotFound)
    }

    /// Удаление пользовательского события. Встроенные удалить нельзя.
    /// Назначения удалённого события также убираются, чтобы не оставлять
    /// осиротевшие календари в базе.
    pub fn delete_user_event(&self, id: &str) -> Result<bool> {
        if builtin_events().iter().any(|d| d.id == id) {
            return Err(MyShelfError::Validation(
                "встроенное событие удалить нельзя".into(),
            ));
        }
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "DELETE FROM event_calendar_entries WHERE event_id = ?1",
            params![id],
        )?;
        let changed = tx.execute("DELETE FROM user_events WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(changed > 0)
    }
}

fn seed_shift(b: u8) -> u8 {
    b.rotate_left(3) ^ 0x5A
}

struct EntryRow {
    slot: i64,
    item_id: String,
    opened_at: Option<String>,
}

struct UserEventRaw {
    id: String,
    name: String,
    description: String,
    start_iso: String,
    days: i64,
    annual: bool,
    priority: i64,
    tags: Vec<String>,
    genres: Vec<String>,
    keywords: Vec<String>,
    item_types: Vec<String>,
}

fn user_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<UserEventRaw> {
    let tags: String = row.get(8)?;
    let genres: String = row.get(9)?;
    let keywords: String = row.get(10)?;
    let item_types: String = row.get(11)?;
    Ok(UserEventRaw {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        start_iso: row.get(3)?,
        days: row.get(5)?,
        annual: row.get(6)?,
        priority: row.get(7)?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        genres: serde_json::from_str(&genres).unwrap_or_default(),
        keywords: serde_json::from_str(&keywords).unwrap_or_default(),
        item_types: serde_json::from_str(&item_types).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;

    fn seasonal_movie(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Рождество".into()]),
            tags: Some(vec!["christmas".into(), "new-year".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    fn horror_movie(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Ужасы".into()]),
            tags: Some(vec!["halloween".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    fn romance(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("book".into()),
            genres: Some(vec!["Романтика".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    fn plain(title: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Драма".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    #[test]
    fn new_year_active_dec_5() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Клаус")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active, "5 декабря новогодний календарь активен");
        assert_eq!(cal.event_id, "new_year");
        assert_eq!(cal.days.len(), 31);
        assert_eq!(cal.today_slot, 4, "слот = день − 1");
        // Будущие дни закрыты.
        assert!(cal.days[10].locked);
        assert!(!cal.days[2].locked);
        assert!(cal.days[4].is_today);
    }

    #[test]
    fn new_year_still_active_dec_25() {
        let clock = Clock::fixed_utc(2026, 12, 25);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Один дома")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active, "25 декабря календарь продолжает работать");
        assert_eq!(cal.today_slot, 24);
    }

    #[test]
    fn new_year_inactive_feb_15() {
        let clock = Clock::fixed_utc(2027, 2, 15);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Клаус")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(!cal.active, "15 февраля новогоднего календаря нет");
        assert!(cal.days.is_empty());
    }

    #[test]
    fn halloween_activates_oct_25() {
        let clock = Clock::fixed_utc(2026, 10, 25);
        let repo = repo_with(|repo| {
            repo.create_item(&horror_movie("Хэллоуин")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active, "25 октября работает хэллоуин-календарь");
        assert_eq!(cal.event_id, "halloween");
        assert_eq!(cal.days.len(), 8);
    }

    #[test]
    fn valentine_activates_feb_5() {
        let clock = Clock::fixed_utc(2027, 2, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&romance("Гордость и предубеждение"))
                .unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(
            cal.active,
            "5 февраля активен календарь ко Дню святого Валентина"
        );
        assert_eq!(cal.event_id, "valentine");
    }

    #[test]
    fn summer_event_in_july() {
        let clock = Clock::fixed_utc(2026, 7, 10);
        let repo = repo_with(|repo| {
            let summer = ItemPayload {
                title: Some("Летние каникулы".into()),
                item_type: Some("movie".into()),
                genres: Some(vec!["Приключения".into()]),
                tags: Some(vec!["summer".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&summer).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active, "в июле работает летнее событие");
        assert_eq!(cal.event_id, "summer");
    }

    #[test]
    fn no_eligible_items_means_inactive() {
        // 5 декабря, но в библиотеке только драма без сезонных признаков —
        // календарь не активен, фиктивных назначений нет.
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&plain("Обычный фильм")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(!cal.active);
        assert!(cal.days.is_empty(), "пустой календарь не генерируется");
    }

    #[test]
    fn two_events_active_simultaneously() {
        // 15 декабря — активен новый год; создадим пользовательское событие
        // «Зимний марафон» на тот же период — активны оба.
        let clock = Clock::fixed_utc(2026, 12, 15);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Клаус")).unwrap();
            let custom = ItemPayload {
                title: Some("Марафон-фильм".into()),
                item_type: Some("movie".into()),
                genres: Some(vec!["Драма".into()]),
                tags: Some(vec!["marathon".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&custom).unwrap();
            repo.create_user_event(
                "Зимний марафон",
                "Личный марафон",
                "2026-12-10",
                12,
                false,
                150,
                &["marathon".to_string()],
                &[],
                &[],
                &[],
            )
            .unwrap();
        });
        let events = repo.active_events_with_clock(&clock).unwrap();
        let ids: Vec<&str> = events.iter().map(|e| e.definition.id.as_str()).collect();
        assert!(
            ids.len() >= 2,
            "новый год и пользовательский марафон активны одновременно"
        );
        // Приоритет 150 выводит пользовательское событие на первое место.
        assert!(ids.iter().any(|i| i.starts_with("uev_")));

        // Оба календаря строятся независимо.
        let custom_id = events[0].definition.id.clone();
        let custom_cal = repo.event_calendar(&custom_id, &clock).unwrap();
        assert!(custom_cal.active);
        assert_eq!(custom_cal.days.len(), 12);
        let ny = repo.event_calendar("new_year", &clock).unwrap();
        assert!(ny.active, "новогодний календарь тоже строится");
    }

    #[test]
    fn assignments_stable_across_restarts() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
            repo.create_item(&seasonal_movie("B")).unwrap();
            repo.create_item(&seasonal_movie("C")).unwrap();
        });
        let events = repo.active_events_with_clock(&clock).unwrap();
        let first = repo.seasonal_calendar_with_clock(&clock, &events).unwrap();
        // Перезапуск (те же данные) — раскладка не меняется.
        let events2 = repo.active_events_with_clock(&clock).unwrap();
        let second = repo.seasonal_calendar_with_clock(&clock, &events2).unwrap();
        let key = |c: &EventCalendar| {
            c.days
                .iter()
                .map(|d| (d.slot, d.item.as_ref().map(|i| i.title.clone())))
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&first), key(&second));
    }

    #[test]
    fn few_items_repeat_without_neighbors() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
            repo.create_item(&seasonal_movie("B")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert_eq!(cal.days.len(), 31);
        for window in cal.days.windows(2) {
            let a = window[0].item.as_ref().map(|i| i.id.clone());
            let b = window[1].item.as_ref().map(|i| i.id.clone());
            assert_ne!(a, b, "соседние слоты не должны повторяться при n > 1");
        }
    }

    #[test]
    fn single_item_calendar_fills_all_slots() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Единственное")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active);
        assert!(cal.days.iter().all(|d| d.item.is_some()));
    }

    #[test]
    fn open_today_and_past_but_not_future() {
        let clock = Clock::fixed_utc(2026, 12, 5); // слот 4
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
            repo.create_item(&seasonal_movie("B")).unwrap();
        });
        let item = repo.open_event_day("new_year", 2, &clock).unwrap();
        assert!(!item.title.is_empty(), "прошлый день открывается");
        let item = repo.open_event_day("new_year", 4, &clock).unwrap();
        assert!(!item.title.is_empty(), "сегодняшний день открывается");
        let future = repo.open_event_day("new_year", 10, &clock);
        assert!(future.is_err(), "будущий день закрыт");
    }

    #[test]
    fn reopen_past_day_keeps_opened_at() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
        });
        repo.open_event_day("new_year", 1, &clock).unwrap();
        repo.open_event_day("new_year", 1, &clock).unwrap();
        let count: i64 = repo
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries
                 WHERE period_key LIKE 'new_year-%' AND slot = 1 AND opened_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "повторное открытие не дублирует запись");
    }

    #[test]
    fn deleted_item_replaced_with_eligible() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            let a = repo.create_item(&seasonal_movie("A")).unwrap();
            repo.create_item(&seasonal_movie("B")).unwrap();
            let _ = repo.seasonal_calendar_with_clock(
                &clock,
                &repo.active_events_with_clock(&clock).unwrap(),
            );
            repo.delete_item(&a.id).unwrap();
        });
        // После удаления назначение заменяется другим подходящим.
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(cal.active);
        for day in &cal.days {
            if let Some(item) = &day.item {
                assert_eq!(
                    item.title, "B",
                    "удалённое не должно оставаться в календаре"
                );
            }
        }
    }

    #[test]
    fn late_added_items_fill_unopened_slots() {
        let clock = Clock::fixed_utc(2026, 12, 20); // слот 19
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Ранняя A")).unwrap();
            let _ = repo.seasonal_calendar_with_clock(
                &clock,
                &repo.active_events_with_clock(&clock).unwrap(),
            );
            // После генерации добавлена новая сезонная запись.
            let late = ItemPayload {
                title: Some("Поздняя новинка".into()),
                item_type: Some("movie".into()),
                genres: Some(vec!["Рождество".into()]),
                tags: Some(vec!["christmas".into()]),
                status: Some("want".into()),
                priority: Some(3),
                ..Default::default()
            };
            repo.create_item(&late).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        // Открытые слоты (0..19) могли быть назначены до добавления; поздняя
        // запись обязана попасть в будущее или уже быть в календаре — главное,
        // календарь валиден и полон.
        assert!(cal.active);
        assert!(cal.days.iter().all(|d| d.item.is_some()));
        // Проверим через прямой поиск: новая запись появилась в назначениях.
        let used: Vec<String> = cal
            .days
            .iter()
            .filter_map(|d| d.item.as_ref().map(|i| i.title.clone()))
            .collect();
        assert!(
            used.contains(&"Поздняя новинка".to_string()),
            "позднее добавленное произведение должно попадать в календарь"
        );
    }

    #[test]
    fn local_timezone_boundary_no_false_day() {
        // 30 ноября 23:30 UTC = 1 декабря 02:30 по UTC+3:
        // календарь должен активироваться, потому что дата ЛОКАЛЬНАЯ.
        let clock = Clock::fixed_utc_at_with_offset(2026, 11, 30, 23, 30, 180);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("Клаус")).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(
            cal.active,
            "локальная дата уже 1 декабря — календарь активен"
        );
        assert_eq!(cal.today_slot, 0);

        // А 30 ноября 23:30 UTC = 30 ноября 18:30 по UTC−5 — не активен.
        let west = Clock::fixed_utc_at_with_offset(2026, 11, 30, 23, 30, -300);
        let cal2 = repo
            .seasonal_calendar_with_clock(&west, &repo.active_events_with_clock(&west).unwrap())
            .unwrap();
        assert!(!cal2.active, "локально ещё ноябрь — календарь не активен");
    }

    #[test]
    fn annual_event_recurs_next_year() {
        let clock_2026 = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
        });
        let cal_2026 = repo
            .seasonal_calendar_with_clock(
                &clock_2026,
                &repo.active_events_with_clock(&clock_2026).unwrap(),
            )
            .unwrap();
        assert!(cal_2026.active);
        let clock_2027 = Clock::fixed_utc(2027, 12, 5);
        let cal_2027 = repo
            .seasonal_calendar_with_clock(
                &clock_2027,
                &repo.active_events_with_clock(&clock_2027).unwrap(),
            )
            .unwrap();
        assert!(cal_2027.active, "ежегодное событие повторяется каждый год");
        assert_ne!(
            cal_2026.period_key, cal_2027.period_key,
            "периоды разных лет различаются"
        );
    }

    #[test]
    fn user_event_full_lifecycle() {
        let clock = Clock::fixed_utc(2026, 12, 15);
        let repo = repo_with(|repo| {
            let birthday = ItemPayload {
                title: Some("Любимый фильм".into()),
                item_type: Some("movie".into()),
                genres: Some(vec!["Комедия".into()]),
                tags: Some(vec!["birthday".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&birthday).unwrap();
            let id = repo
                .create_user_event(
                    "Мой день рождения",
                    "Личный календарь",
                    "2026-12-14",
                    3,
                    false,
                    200,
                    &["birthday".to_string()],
                    &[],
                    &[],
                    &[],
                )
                .unwrap();
            let listed = repo.list_user_events().unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].name, "Мой день рождения");

            let events = repo.active_events_with_clock(&clock).unwrap();
            let top = events
                .iter()
                .find(|e| e.definition.id == id)
                .expect("событие активно в свои даты");
            assert_eq!(top.today_slot, 1, "15 декабря = слот 1 события с 14-го");
            let cal = repo.event_calendar(&id, &clock).unwrap();
            assert!(cal.active);
            assert_eq!(cal.days.len(), 3);
            assert!(cal.days.iter().all(|d| d.item.is_some()));

            assert!(repo.delete_user_event(&id).unwrap());
            assert!(repo.list_user_events().unwrap().is_empty());
        });
        let _ = repo;
    }

    #[test]
    fn setting_disabled_hides_calendars() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        let repo = repo_with(|repo| {
            repo.create_item(&seasonal_movie("A")).unwrap();
            let mut prefs = repo.get_preferences().unwrap();
            prefs.seasonal_calendar = false;
            repo.save_preferences(&prefs).unwrap();
        });
        let cal = repo
            .seasonal_calendar_with_clock(&clock, &repo.active_events_with_clock(&clock).unwrap())
            .unwrap();
        assert!(!cal.active, "выключенная настройка скрывает календари");
    }

    #[test]
    fn builtin_event_cannot_be_deleted() {
        let repo = repo_with(|_| {});
        assert!(repo.delete_user_event("new_year").is_err());
    }

    #[test]
    fn user_event_validation() {
        let repo = repo_with(|_| {});
        assert!(repo
            .create_user_event("", "", "2026-12-01", 5, false, 50, &[], &[], &[], &[])
            .is_err());
        assert!(repo
            .create_user_event("X", "", "2026-12-01", 0, false, 50, &[], &[], &[], &[])
            .is_err());
        assert!(repo
            .create_user_event("X", "", "31.12.2026", 5, false, 50, &[], &[], &[], &[])
            .is_err());
        // Событие без тегов/жанров/слов подхватило бы всю библиотеку.
        assert!(repo
            .create_user_event("Пустое", "", "2026-12-01", 5, false, 50, &[], &[], &[], &[])
            .is_err());
        assert!(repo
            .create_user_event(
                "Только тип",
                "",
                "2026-12-01",
                5,
                false,
                50,
                &[],
                &[],
                &[],
                &["movie".to_string()]
            )
            .is_err());
        assert!(repo
            .create_user_event(
                "Пробелы",
                "",
                "2026-12-01",
                5,
                false,
                50,
                &["   ".to_string()],
                &[],
                &[],
                &[]
            )
            .is_err());
        assert!(repo
            .create_user_event(
                "Неизвестный тип",
                "",
                "2026-12-01",
                5,
                false,
                50,
                &["birthday".to_string()],
                &[],
                &[],
                &["unknown".to_string()]
            )
            .is_err());
    }

    #[test]
    fn event_matching_is_precise_not_broad() {
        let repo = repo_with(|repo| {
            repo.create_item(&plain("Обычная драма")).unwrap();
            let mut holiday = seasonal_movie("Рождественская комедия");
            holiday.genres = Some(vec!["Рождественская комедия".into()]);
            repo.create_item(&holiday).unwrap();
            let mut tagged = plain("Фильм с тегом");
            tagged.tags = Some(vec!["Christmas".into()]);
            repo.create_item(&tagged).unwrap();
            let mut keyword = plain("История");
            keyword.description = Some(Some("Тёплое рождество в деревне".into()));
            repo.create_item(&keyword).unwrap();
        });
        let new_year = builtin_events()
            .into_iter()
            .find(|def| def.id == "new_year")
            .unwrap();
        let items = repo
            .list_items(&crate::dto::ItemFilters::default())
            .unwrap();
        let by_title = |title: &str| items.iter().find(|item| item.title == title).unwrap();
        assert!(
            !new_year.matches(by_title("Обычная драма")),
            "обычная драма не должна попадать в новогодний календарь"
        );
        assert!(
            new_year.matches(by_title("Рождественская комедия")),
            "жанр с падежной формой относится к событию"
        );
        assert!(
            new_year.matches(by_title("Фильм с тегом")),
            "тег сравнивается без учёта регистра"
        );
        assert!(
            new_year.matches(by_title("История")),
            "явное ключевое слово в описании допустимо"
        );

        let custom = EventDefinition {
            id: "custom".into(),
            name: "Кастом".into(),
            description: String::new(),
            start: (1, 1),
            days: 3,
            annual: true,
            priority: 10,
            tags: vec!["marathon".into()],
            genres: vec![],
            keywords: vec![],
            item_types: vec![],
        };
        assert!(!custom.matches(by_title("Обычная драма")));
    }

    #[test]
    fn custom_event_requires_selection_criteria_and_matches_genres() {
        let clock = Clock::fixed_utc(2026, 12, 15);
        let repo = repo_with(|repo| {
            let item = ItemPayload {
                title: Some("Романтический фильм".into()),
                item_type: Some("movie".into()),
                genres: Some(vec!["Романтика".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&item).unwrap();
            repo.create_user_event(
                "Романтическая неделя",
                "",
                "2026-12-14",
                3,
                false,
                60,
                &[],
                &["романт".to_string()],
                &[],
                &[],
            )
            .unwrap();
        });
        let events = repo.active_events_with_clock(&clock).unwrap();
        let custom = events
            .iter()
            .find(|event| event.definition.name == "Романтическая неделя")
            .expect("событие с жанровым критерием активно");
        let calendar = repo.build_event_calendar(custom, &clock).unwrap();
        assert!(calendar.active);
        assert_eq!(calendar.eligible_count, 1);
    }

    #[test]
    fn update_event_preserves_open_days_and_assignments() {
        let clock = Clock::fixed_utc(2026, 12, 15);
        let repo = repo_with(|repo| {
            let item = ItemPayload {
                title: Some("Любимый фильм".into()),
                item_type: Some("movie".into()),
                tags: Some(vec!["birthday".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&item).unwrap();
            repo.create_user_event(
                "День рождения",
                "",
                "2026-12-14",
                3,
                false,
                200,
                &["birthday".to_string()],
                &[],
                &[],
                &[],
            )
            .unwrap();
        });
        let id = repo.list_user_events().unwrap()[0].id.clone();
        let initial = repo.event_calendar(&id, &clock).unwrap();
        let opened_item = repo.open_event_day(&id, 0, &clock).unwrap();

        // Меняем дату начала и имя: открытый слот должен переехать
        // в новый период вместе с отметкой открытия.
        let updated = repo
            .update_user_event(
                &id,
                "День рождения (изменено)",
                "Новое описание",
                "2026-12-15",
                3,
                false,
                200,
                &["birthday".to_string()],
                &[],
                &[],
                &[],
            )
            .unwrap();
        assert_eq!(updated.name, "День рождения (изменено)");
        assert_eq!(updated.start_date, "2026-12-15");
        assert_eq!(repo.list_user_events().unwrap().len(), 1);

        let moved = repo.event_calendar(&id, &clock).unwrap();
        assert!(moved.active);
        assert_ne!(moved.period_key, initial.period_key);
        assert_eq!(moved.today_slot, 0);
        let day = &moved.days[0];
        assert!(day.opened, "отметка открытия сохраняется при переносе");
        assert_eq!(
            day.item.as_ref().map(|item| item.id.clone()),
            Some(opened_item.id),
            "назначение открытого дня не меняется"
        );
        assert!(moved.days.iter().all(|d| d.item.is_some()));
        // Смено даты не плодит дубли назначений.
        let count: i64 = repo
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE event_id = ?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 3, "три слота нового периода, без дублей");
    }

    #[test]
    fn deleting_user_event_removes_calendar_entries() {
        let clock = Clock::fixed_utc(2026, 12, 15);
        let repo = repo_with(|repo| {
            let item = ItemPayload {
                title: Some("Марафон".into()),
                item_type: Some("movie".into()),
                tags: Some(vec!["marathon".into()]),
                status: Some("want".into()),
                priority: Some(2),
                ..Default::default()
            };
            repo.create_item(&item).unwrap();
            repo.create_user_event(
                "Марафон",
                "",
                "2026-12-14",
                3,
                false,
                60,
                &["marathon".to_string()],
                &[],
                &[],
                &[],
            )
            .unwrap();
        });
        let id = repo.list_user_events().unwrap()[0].id.clone();
        let calendar = repo.event_calendar(&id, &clock).unwrap();
        assert!(calendar.active);
        assert!(repo.delete_user_event(&id).unwrap());
        let count: i64 = repo
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE event_id = ?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "удалённое событие не оставляет календарь");
    }
}
