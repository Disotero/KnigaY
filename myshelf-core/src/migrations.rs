//! Версионируемые SQL-миграции. Каждая выполняется транзакционно один раз;
//! повторный запуск безопасен (tracked-версии пропускаются).

use crate::error::Result;
use chrono::Utc;
use rusqlite::Connection;

/// Каждая миграция: (версия, человекочитаемое имя, SQL).
/// SQL выполняется внутри `BEGIN … COMMIT` (execute_batch сам не коммитит).
pub fn migrations() -> Vec<(u32, &'static str, &'static str)> {
    vec![
        (
            1,
            "initial schema",
            r#"
CREATE TABLE IF NOT EXISTS media_items (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    original_title TEXT,
    item_type TEXT NOT NULL,
    year INTEGER,
    description TEXT,
    cover TEXT,
    genres TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL,
    priority INTEGER NOT NULL DEFAULT 2,
    rating INTEGER,
    rating_note TEXT,
    runtime INTEGER,
    pages INTEGER,
    total_chapters INTEGER,
    total_episodes INTEGER,
    seasons INTEGER,
    progress TEXT,
    source TEXT,
    external_provider TEXT,
    external_id TEXT,
    source_url TEXT,
    tags TEXT NOT NULL DEFAULT '[]',
    added_at TEXT NOT NULL,
    updated_at TEXT,
    completed_at TEXT,
    snoozed_until TEXT,
    deleted INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_media_items_type ON media_items(item_type);
CREATE INDEX IF NOT EXISTS idx_media_items_status ON media_items(status);
CREATE INDEX IF NOT EXISTS idx_media_items_title ON media_items(title);
CREATE INDEX IF NOT EXISTS idx_media_items_added_at ON media_items(added_at);
CREATE INDEX IF NOT EXISTS idx_media_items_snoozed_until ON media_items(snoozed_until);

CREATE TABLE IF NOT EXISTS user_actions (
    id TEXT PRIMARY KEY,
    item_id TEXT,
    action_type TEXT NOT NULL,
    value_json TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_user_actions_item ON user_actions(item_id);
CREATE INDEX IF NOT EXISTS idx_user_actions_type ON user_actions(action_type);
CREATE INDEX IF NOT EXISTS idx_user_actions_created ON user_actions(created_at);

CREATE TABLE IF NOT EXISTS preferences (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    payload TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS advent_entries (
    id TEXT PRIMARY KEY,
    year INTEGER NOT NULL,
    day INTEGER NOT NULL,
    item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    opened_at TEXT,
    generated_from TEXT,
    UNIQUE(year, day)
);

CREATE INDEX IF NOT EXISTS idx_advent_year ON advent_entries(year);

CREATE TABLE IF NOT EXISTS catalog_cache (
    cache_key TEXT PRIMARY KEY,
    query TEXT NOT NULL,
    item_type TEXT,
    provider TEXT,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_catalog_query ON catalog_cache(query);
"#,
        ),
        (
            2,
            "seed default preferences",
            r#"
        INSERT INTO preferences (id, payload)
        VALUES (1, '{
            "favoriteGenres": [],
            "favoriteTypes": [],
            "recommendationIntensity": "balanced",
            "useTimeOfDay": true,
            "seasonalCalendar": true,
            "hideSnoozedDays": 14
        }')
        ON CONFLICT(id) DO NOTHING;
        "#,
        ),
        (
            3,
            "universal event calendars",
            r#"
        CREATE TABLE IF NOT EXISTS event_calendar_entries (
            id TEXT PRIMARY KEY,
            event_id TEXT NOT NULL,
            period_key TEXT NOT NULL,
            start_date TEXT NOT NULL,
            end_date TEXT NOT NULL,
            slot INTEGER NOT NULL,
            item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
            opened_at TEXT,
            generated_from TEXT,
            UNIQUE(period_key, slot)
        );

        CREATE INDEX IF NOT EXISTS idx_event_entries_period
            ON event_calendar_entries(period_key);
        CREATE INDEX IF NOT EXISTS idx_event_entries_event
            ON event_calendar_entries(event_id);

        CREATE TABLE IF NOT EXISTS user_events (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT,
            start_date TEXT NOT NULL,
            end_date TEXT NOT NULL,
            days INTEGER NOT NULL,
            annual INTEGER NOT NULL DEFAULT 0,
            priority INTEGER NOT NULL DEFAULT 50,
            tags TEXT NOT NULL DEFAULT '[]',
            genres TEXT NOT NULL DEFAULT '[]',
            keywords TEXT NOT NULL DEFAULT '[]',
            item_types TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL
        );

        -- Перенос старого новогоднего адвента (advent_entries) в новый формат
        -- без потерь: год → период new_year-<year>, день → слот day-1.
        INSERT INTO event_calendar_entries
            (id, event_id, period_key, start_date, end_date, slot, item_id,
             opened_at, generated_from)
        SELECT
            'migrated_' || year || '_' || day,
            'new_year',
            'new_year-' || year,
            CAST(year AS TEXT) || '-12-01',
            CAST(year AS TEXT) || '-12-31',
            day - 1,
            item_id,
            opened_at,
            'migrated'
        FROM advent_entries
        WHERE NOT EXISTS (
            SELECT 1 FROM event_calendar_entries e
            WHERE e.period_key = 'new_year-' || CAST(advent_entries.year AS TEXT)
              AND e.slot = advent_entries.day - 1
        );

        -- Старая таблица не удаляется (PROMPT §7: не уничтожать пользовательские
        -- записи ради упрощения схемы) — новые записи туда не пишутся.
        "#,
        ),
        (
            4,
            "collections and item restore",
            r#"
        CREATE TABLE IF NOT EXISTS collections (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            description TEXT,
            cover TEXT,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS collection_items (
            collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
            item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
            added_at TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (collection_id, item_id)
        );

        CREATE INDEX IF NOT EXISTS idx_collection_items_item
            ON collection_items(item_id);

        -- Восстановление удалённых записей (undo): время удаления, чтобы
        -- отличать недавно удалённые от давно удалённых.
        ALTER TABLE media_items ADD COLUMN deleted_at TEXT;
        UPDATE media_items SET deleted_at = updated_at WHERE deleted = 1;
        "#,
        ),
        (
            5,
            "progress system: history and last interaction",
            r#"
        -- История значимых изменений прогресса (Этап A). Записывается только
        -- фактическая разница значений; повторные нажатия с тем же значением
        -- не создают записей (дедуп на уровне update_progress).
        CREATE TABLE IF NOT EXISTS progress_history (
            id TEXT PRIMARY KEY,
            item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
            from_json TEXT,
            to_json TEXT NOT NULL,
            changed_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_progress_history_item
            ON progress_history(item_id, changed_at);

        -- Дата последнего взаимодействия с произведением (прогресс, статус,
        -- оценка): используется разделом «Продолжить» и статистикой.
        ALTER TABLE media_items ADD COLUMN last_interaction_at TEXT;
        UPDATE media_items
           SET last_interaction_at = COALESCE(updated_at, added_at)
         WHERE last_interaction_at IS NULL;
        "#,
        ),
        (
            6,
            "leisure planner",
            r#"
        -- Планы досуга (Этап D). Записи плана хранятся в entries_json
        -- (порядок, статусы занятий и фактическое время меняются атомарно);
        -- контекст — параметры, по которым план был собран.
        CREATE TABLE IF NOT EXISTS plans (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            plan_date TEXT NOT NULL,
            context_json TEXT NOT NULL,
            entries_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_plans_date ON plans(plan_date);

        -- Пользовательская оценка длительности в минутах (Этап D): книги,
        -- манга и игры не имеют фактической длительности — планировщик
        -- учитывает её только если пользователь указал сам.
        ALTER TABLE media_items ADD COLUMN estimated_minutes INTEGER;
        "#,
        ),
        (
            7,
            "franchises and related works",
            r#"
        -- Франшизы и связанные произведения (Этап E). Связи создаются
        -- пользователем вручную и исправляются им же: никакой автосклейки
        -- по совпадению слов в названиях.
        CREATE TABLE IF NOT EXISTS franchises (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT,
            cover TEXT,
            -- custom | official: какой порядок показывать по умолчанию.
            order_mode TEXT NOT NULL DEFAULT 'custom',
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS franchise_items (
            franchise_id TEXT NOT NULL REFERENCES franchises(id) ON DELETE CASCADE,
            item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
            -- Пользовательский порядок просмотра/чтения/прохождения.
            position INTEGER NOT NULL DEFAULT 0,
            -- Официальный порядок, если известен достоверно.
            official_position INTEGER,
            added_at TEXT NOT NULL,
            PRIMARY KEY (franchise_id, item_id)
        );

        CREATE INDEX IF NOT EXISTS idx_franchise_items_item
            ON franchise_items(item_id);
        "#,
        ),
        (
            8,
            "smart collections",
            r#"
        -- Умные коллекции (Этап G): сохранённые фильтры, которые считаются
        -- по правилам в момент запроса и автоматически обновляются вместе
        -- с библиотекой. Ручные коллекции (миграция 4) продолжают работать.
        CREATE TABLE IF NOT EXISTS smart_collections (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            description TEXT,
            rules_json TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
        ),
    ]
}

/// Применяет все неприменённые миграции. Идемпотентно: повторный вызов
/// не изменяет схему и не пересоздаёт данные.
pub fn run(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;

    for (version, name, sql) in migrations() {
        let applied: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM schema_migrations WHERE version = ?1",
                [version],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count > 0)?;
        if applied {
            continue;
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![version, name, Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn memory_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("открыть in-memory БД");
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        run(&conn).expect("миграции должны проходить");
        conn
    }

    #[test]
    fn migrations_create_new_db() {
        let conn = memory_conn();
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        for expected in [
            "media_items",
            "user_actions",
            "preferences",
            "advent_entries",
            "catalog_cache",
            "event_calendar_entries",
            "user_events",
            "collections",
            "collection_items",
        ] {
            assert!(
                tables.iter().any(|t| t == expected),
                "нет таблицы {expected}"
            );
        }
    }

    #[test]
    fn migrations_rerun_safe() {
        let conn = Connection::open_in_memory().unwrap();
        run(&conn).unwrap();
        let first: i64 = conn
            .query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))
            .unwrap();
        // Повторный запуск на той же БД: без ошибок, данные не затронуты.
        run(&conn).unwrap();
        let second: i64 = conn
            .query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(first, second);
        let versions: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(versions, migrations().len() as i64);
        let prefs: i64 = conn
            .query_row("SELECT COUNT(*) FROM preferences", [], |r| r.get(0))
            .unwrap();
        assert_eq!(prefs, 1, "дефолтные настройки должны существовать");
    }

    #[test]
    fn migrations_seed_preferences_once() {
        let conn = Connection::open_in_memory().unwrap();
        run(&conn).unwrap();
        run(&conn).unwrap();
        let prefs: i64 = conn
            .query_row("SELECT COUNT(*) FROM preferences WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(prefs, 1);
    }

    #[test]
    fn migration3_creates_event_tables() {
        let conn = memory_conn();
        for expected in ["event_calendar_entries", "user_events"] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [expected],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "нет таблицы {expected}");
        }
    }

    #[test]
    fn legacy_advent_migrated_without_loss() {
        // Старая БД с данными advent_entries: перенос сохраняет назначения
        // и отметки открытия (PROMPT §3.5, §7).
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        run(&conn).unwrap();
        conn.execute(
            "INSERT INTO media_items (id, title, item_type, status, priority, genres, tags, added_at)
             VALUES ('item1', 'Клаус', 'movie', 'want', 2, '[]', '[]', '2026-11-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO advent_entries (id, year, day, item_id, opened_at, generated_from)
             VALUES ('adv_2026_1', 2026, 1, 'item1', '2026-12-01T08:00:00Z', 'auto'),
                    ('adv_2026_2', 2026, 2, 'item1', NULL, 'auto')",
            [],
        )
        .unwrap();
        // Явно применяем миграцию 3 на этой «старой» БД (v1..v2 уже есть,
        // но в новой БД миграция 3 выполняется сразу — здесь мы
        // симулируем обновление существующей БД, удалив запись о v3).
        conn.execute("DELETE FROM schema_migrations WHERE version = 3", [])
            .unwrap();
        run(&conn).unwrap();

        let migrated: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE period_key = 'new_year-2026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(migrated, 2, "все назначения перенесены");
        let opened: Option<String> = conn
            .query_row(
                "SELECT opened_at FROM event_calendar_entries
                 WHERE period_key = 'new_year-2026' AND slot = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            opened.is_some(),
            "отметка открытия дня 1 (слот 0) перенесена"
        );
        let slot2_opened: Option<String> = conn
            .query_row(
                "SELECT opened_at FROM event_calendar_entries
                 WHERE period_key = 'new_year-2026' AND slot = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(slot2_opened.is_none(), "неоткрытый день остался закрытым");

        // Повторная миграция не дублирует (идемпотентность).
        conn.execute("DELETE FROM schema_migrations WHERE version = 3", [])
            .unwrap();
        run(&conn).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM event_calendar_entries WHERE period_key = 'new_year-2026'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2, "повторный запуск не дублирует записи");

        // Старые данные на месте (не удаляем ради упрощения).
        let legacy: i64 = conn
            .query_row("SELECT COUNT(*) FROM advent_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(legacy, 2, "история старого адвента сохранена");
    }

    #[test]
    fn migration5_creates_progress_history_and_last_interaction() {
        let conn = memory_conn();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='progress_history'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "нет таблицы progress_history");
        let has_column: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('media_items') WHERE name='last_interaction_at'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_column, 1, "колонка last_interaction_at добавлена");
    }

    /// Настоящая старая база (схема миграций 1–4, без колонки
    /// last_interaction_at) с данными: открывается новой версией, колонка
    /// заполняется из updated_at/added_at, прогресс не теряется.
    #[test]
    fn migration5_upgrades_legacy_db_without_data_loss() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        // Схема до миграции 5 (как у пользователей версии 1.3.0).
        conn.execute_batch(
            r#"
            CREATE TABLE media_items (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                original_title TEXT,
                item_type TEXT NOT NULL,
                year INTEGER,
                description TEXT,
                cover TEXT,
                genres TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL,
                priority INTEGER NOT NULL DEFAULT 2,
                rating INTEGER,
                rating_note TEXT,
                runtime INTEGER,
                pages INTEGER,
                total_chapters INTEGER,
                total_episodes INTEGER,
                seasons INTEGER,
                progress TEXT,
                source TEXT,
                external_provider TEXT,
                external_id TEXT,
                source_url TEXT,
                tags TEXT NOT NULL DEFAULT '[]',
                added_at TEXT NOT NULL,
                updated_at TEXT,
                completed_at TEXT,
                snoozed_until TEXT,
                deleted INTEGER NOT NULL DEFAULT 0,
                deleted_at TEXT
            );
            CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );
            INSERT INTO schema_migrations (version, name, applied_at) VALUES
                (1,'initial schema','2026-01-01T00:00:00Z'),
                (2,'seed default preferences','2026-01-01T00:00:00Z'),
                (3,'universal event calendars','2026-01-01T00:00:00Z'),
                (4,'collections and item restore','2026-01-01T00:00:00Z');
            INSERT INTO media_items (id, title, item_type, status, priority, genres, tags,
                added_at, updated_at, progress)
             VALUES ('old1', 'Старый сериал', 'series', 'in_progress', 2, '[]', '[]',
                     '2026-01-01T10:00:00Z', '2026-02-01T12:00:00Z', '{"season":2,"episode":5}');
            "#,
        )
        .unwrap();
        run(&conn).unwrap();

        let last: Option<String> = conn
            .query_row(
                "SELECT last_interaction_at FROM media_items WHERE id='old1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            last.as_deref(),
            Some("2026-02-01T12:00:00Z"),
            "last_interaction_at заполнен из updated_at"
        );
        let progress: String = conn
            .query_row(
                "SELECT progress FROM media_items WHERE id='old1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            progress, "{\"season\":2,\"episode\":5}",
            "прогресс не тронут"
        );

        // Повторный запуск безопасен: миграция уже записана, данные на месте.
        run(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn migration6_creates_plans_and_estimated_minutes() {
        let conn = memory_conn();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='plans'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "нет таблицы plans");
        let has_column: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('media_items') WHERE name='estimated_minutes'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_column, 1, "колонка estimated_minutes добавлена");
    }

    #[test]
    fn migration_failure_rolls_back_cleanly() {
        // Симулируем падение миграции: сломанный SQL откатывается целиком,
        // запись о версии не появляется, БД остаётся консистентной.
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        run(&conn).unwrap();

        let bad = vec![(99u32, "broken", "CREATE TABLE broken (id TEXT); INSERT INTO broken VALUES (1); INSERT INTO nonexisting VALUES (2);")];
        let result = (|| -> std::result::Result<(), rusqlite::Error> {
            for (version, name, sql) in bad {
                let tx = conn.unchecked_transaction()?;
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1,?2,?3)",
                    rusqlite::params![version, name, chrono::Utc::now().to_rfc3339()],
                )?;
                tx.commit()?;
            }
            Ok(())
        })();
        assert!(result.is_err(), "сломанная миграция обязана падать");
        let broken: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='broken'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(broken, 0, "транзакция откатилась, таблицы нет");
        let applied: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM schema_migrations WHERE version = 99",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(applied, 0, "версия не зафиксирована при ошибке");
    }

    #[test]
    fn full_migration_sequence_on_fresh_db_counts() {
        let conn = memory_conn();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            count,
            migrations().len() as i64,
            "все миграции применены и записаны"
        );
    }
}
