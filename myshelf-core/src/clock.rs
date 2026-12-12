//! Локальные часы с возможностью подмены для тестов.
//!
//! Календари обязаны использовать локальную дату компьютера пользователя
//! (PROMPT §3.6), а не UTC. Продакшн-код использует `Local`, тесты —
//! фиксированную дату через `Clock::fixed`, что делает проверку
//! сезонных периодов детерминированной и независимой от реального дня.

use chrono::{DateTime, Local, NaiveDate, TimeZone};

/// Источник «текущего момента». В проде — системные часы в локальной зоне.
#[derive(Clone, Default)]
pub enum Clock {
    #[default]
    Local,
    /// Фиксированный момент в указанной зоне: для тестов календарей.
    Fixed(DateTime<chrono::FixedOffset>),
}

impl Clock {
    /// Часы, замороженные на конкретной дате в зоне UTC.
    /// Для тестовых сценариев «5 декабря», «25 октября» и т.д.
    pub fn fixed_utc(year: i32, month: u32, day: u32) -> Clock {
        Clock::Fixed(
            chrono::FixedOffset::east_opt(0)
                .unwrap()
                .with_ymd_and_hms(year, month, day, 12, 0, 0)
                .unwrap(),
        )
    }

    /// UTC-момент с указанным «локальным» смещением зоны в минутах:
    /// local_date() вернёт дату в этой зоне. Для проверки полночных
    /// переходов и DST.
    pub fn fixed_utc_at_with_offset(
        utc_year: i32,
        utc_month: u32,
        utc_day: u32,
        utc_hour: u32,
        utc_minute: u32,
        offset_minutes: i32,
    ) -> Clock {
        let utc_moment = chrono::FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(utc_year, utc_month, utc_day, utc_hour, utc_minute, 0)
            .unwrap();
        let offset = chrono::FixedOffset::east_opt(offset_minutes * 60).unwrap();
        Clock::Fixed(utc_moment.with_timezone(&offset))
    }

    /// Локальная дата компьютера пользователя (не UTC-дата!).
    pub fn local_date(&self) -> NaiveDate {
        match self {
            Clock::Local => Local::now().date_naive(),
            Clock::Fixed(moment) => moment.date_naive(),
        }
    }

    /// Текущий момент для меток времени в БД (RFC3339, со смещением зоны).
    pub fn now_rfc3339(&self) -> String {
        match self {
            Clock::Local => Local::now().to_rfc3339(),
            Clock::Fixed(moment) => moment.to_rfc3339(),
        }
    }

    /// Текущий момент в UTC — для универсальных сравнений.
    pub fn now_utc(&self) -> DateTime<chrono::Utc> {
        match self {
            Clock::Local => Local::now().with_timezone(&chrono::Utc),
            Clock::Fixed(moment) => moment.with_timezone(&chrono::Utc),
        }
    }
}

/// Продакшн-часы: локальная зона пользователя.
pub fn local_clock() -> Clock {
    Clock::Local
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    #[test]
    fn fixed_clock_date_matches_scenario() {
        let clock = Clock::fixed_utc(2026, 12, 5);
        assert_eq!(clock.local_date().to_string(), "2026-12-05");
        let feb = Clock::fixed_utc(2027, 2, 15);
        assert_eq!(feb.local_date().to_string(), "2027-02-15");
    }

    #[test]
    fn fixed_offset_clock_respects_zone() {
        // 30 ноября 23:30 UTC = 1 декабря 02:30 в зоне UTC+3:
        // локальная дата «перешла» полночь.
        let clock = Clock::fixed_utc_at_with_offset(2026, 11, 30, 23, 30, 180);
        assert_eq!(clock.local_date().to_string(), "2026-12-01");
        // 30 ноября 23:30 UTC = 30 ноября 18:30 в зоне UTC−5.
        let west = Clock::fixed_utc_at_with_offset(2026, 11, 30, 23, 30, -300);
        assert_eq!(west.local_date().to_string(), "2026-11-30");
    }

    #[test]
    fn local_clock_returns_sane_date() {
        let clock = local_clock();
        let today = clock.local_date();
        assert!(today.year() >= 2024);
    }
}
