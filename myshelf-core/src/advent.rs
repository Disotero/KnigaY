//! Сезонная логика новогоднего календаря.
//!
//! С появлением универсальной системы событийных календарей (PROMPT §3)
//! вся логика живёт в `events.rs`: встроенное событие `new_year` —
//! то же самое, что прежний декабрьский адвент, но без жёсткой привязки
//! к декабрю и UTC. Этот модуль оставляет `is_seasonal` (используется
//! тестами и старым backup-контрактом) и метод-шлюх `open_advent_day`
//! для совместимости внешних вызовов.
//!
//! Устаревшие методы `Repository::seasonal_calendar`/`advent_days`
//! удалены: используйте `events::` API (`seasonal_calendar`,
//! `event_calendar`, `open_event_day`).

use crate::clock::Clock;
use crate::dto::MediaItem;
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;

/// Признак «новогодней» записи: тег или жанр события new_year
/// (см. `events::builtin_events`, определение new_year).
pub fn is_seasonal(item: &MediaItem) -> bool {
    let def = crate::events::builtin_events()
        .into_iter()
        .find(|d| d.id == "new_year")
        .expect("определение new_year встроено");
    def.matches(item)
}

impl Repository {
    /// Совместимый шлюз: открытие дня новогоднего календаря.
    /// Дата — локальная (Clock::Local), а не UTC (PROMPT §3.6).
    pub fn open_advent_day(&self, day: i64) -> Result<MediaItem> {
        if !(1..=31).contains(&day) {
            return Err(MyShelfError::Validation(
                "День должен быть от 1 до 31".into(),
            ));
        }
        // День 1..31 → слот 0..30 события new_year.
        self.open_event_day("new_year", day - 1, &Clock::Local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;

    fn seasonal_payload(title: &str) -> ItemPayload {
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

    #[test]
    fn is_seasonal_matches_tags_and_genres() {
        let seasonal = seasonal_payload("Клаус");
        let item = crate::repository::Repository::open_in_memory()
            .unwrap()
            .create_item(&seasonal)
            .unwrap();
        assert!(is_seasonal(&item));

        let plain = ItemPayload {
            title: Some("Обычный".into()),
            item_type: Some("movie".into()),
            genres: Some(vec!["Драма".into()]),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        };
        let other = Repository::open_in_memory()
            .unwrap()
            .create_item(&plain)
            .unwrap();
        assert!(!is_seasonal(&other));
    }

    #[test]
    fn open_advent_day_validates_range() {
        let repo = repo_with(|_| {});
        assert!(repo.open_advent_day(0).is_err());
        assert!(repo.open_advent_day(32).is_err());
        // Допустимый диапазон при неактивном событии — ошибка «не активно»,
        // а не паника или молчаливый успех.
        let result = repo.open_advent_day(5);
        assert!(matches!(result, Err(MyShelfError::Validation(_))));
    }
}
