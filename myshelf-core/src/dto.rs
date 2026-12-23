//! DTO для Tauri-команд: строго camelCase, как ожидает frontend `src/api.js`.

use serde::{Deserialize, Serialize};

/// Тип-специфичный прогресс произведения (Этап A). Все поля необязательные:
/// каждое медиа использует своё подмножество, одна модель не навязывается всем.
///
/// - movie/video: `watched`, `watchedAt`, `replays`, `note` (видео);
/// - series: `season`, `episode`, `episodesWatched`;
/// - anime: `season`, `episode`, `seasonCompleted`;
/// - manga: `chapter`, `volume`;
/// - book: `page`, `percent`;
/// - game: `playStatus`, `startedAt`, `completedAt`, `hoursPlayed`, `note`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Сезон для сериалов/аниме (1-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    /// Эпизод для сериалов/аниме.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<i64>,
    /// Глава для манги.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<i64>,
    /// Том для манги.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<i64>,
    /// Страница для книг.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<i64>,
    /// Процент прочитанного (0–100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<i64>,
    /// Фильм/видео просмотрен.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched: Option<bool>,
    /// Дата просмотра фильма/видео (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched_at: Option<String>,
    /// Число повторных просмотров фильма (0 = просмотрен один раз).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replays: Option<i64>,
    /// Просмотренные серии сериала (суммарно по всем сезонам).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episodes_watched: Option<i64>,
    /// Текущий сезон аниме завершён.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season_completed: Option<bool>,
    /// Статус прохождения игры: not_started | playing | on_hold | completed |
    /// abandoned | completed_100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_status: Option<String>,
    /// Дата начала прохождения игры.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// Дата завершения игры.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_completed_at: Option<String>,
    /// Проведённые часы (приблизительные или указанные пользователем).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours_played: Option<f64>,
    /// Заметка пользователя о текущем прогрессе (игры, видео).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Ключи прогресса, допустимые для каждого типа медиа. Вне подмножества —
/// ошибка валидации, чтобы чужие поля не мусорили карточку и статистику.
pub const PROGRESS_KEYS_BY_TYPE: &[(&str, &[&str])] = &[
    ("movie", &["watched", "watchedAt", "replays"]),
    ("series", &["season", "episode", "episodesWatched"]),
    ("anime", &["season", "episode", "seasonCompleted"]),
    ("manga", &["chapter", "volume"]),
    ("book", &["page", "percent"]),
    ("video", &["watched", "watchedAt", "note"]),
    (
        "game",
        &[
            "playStatus",
            "startedAt",
            "completedAt",
            "hoursPlayed",
            "note",
        ],
    ),
];

pub fn allowed_progress_keys(item_type: &str) -> Option<&'static [&'static str]> {
    PROGRESS_KEYS_BY_TYPE
        .iter()
        .find(|(t, _)| *t == item_type)
        .map(|(_, keys)| *keys)
}

/// Статусы прохождения игры.
pub const GAME_PLAY_STATUSES: [&str; 6] = [
    "not_started",
    "playing",
    "on_hold",
    "completed",
    "abandoned",
    "completed_100",
];

pub fn is_valid_play_status(value: &str) -> bool {
    GAME_PLAY_STATUSES.contains(&value)
}

/// Значимое изменение прогресса для истории записи (Этап A).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<serde_json::Value>,
    #[serde(default)]
    pub to: Option<serde_json::Value>,
    pub changed_at: String,
}

/// Правила умной коллекции (Этап G). Пустые правила = подходит всё.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SmartCollectionRules {
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub statuses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_rating: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unwatched: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_percent: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_percent: Option<i64>,
}

/// Умная коллекция: сохранённый фильтр с автообновлением.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub rules: SmartCollectionRules,
    pub position: i64,
    pub item_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Создание/обновление умной коллекции из формы.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartCollectionInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub rules: SmartCollectionRules,
}

/// Жанровое распределение статистики (Этап F).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsGenreCount {
    pub genre: String,
    pub count: i64,
}

/// Точка месячного ряда: оценки и/или завершения (Этап F).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsMonthPoint {
    pub month: String,
    pub count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completions: Option<i64>,
}

/// Развёрнутая статистика за период (Этап F). Все показатели честные:
/// время — только из известных данных, главы манги — аппроксимация по
/// максимальной достигнутой главе.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsDetailed {
    /// Метка периода: «12.2026», «Q4 2026», «2026», «Всё время».
    pub period: String,
    pub completed_by_type: std::collections::BTreeMap<String, i64>,
    pub watched_movies: i64,
    pub watched_videos: i64,
    pub games_completed: i64,
    pub books_finished: i64,
    /// Прочитано глав манги (максимальная достигнутая, минус база до периода).
    pub manga_chapters: i64,
    pub genre_distribution: Vec<StatsGenreCount>,
    pub rating_dynamics: Vec<StatsMonthPoint>,
    /// Известные минуты по типам (movie/video/game), только если данные есть.
    pub time_by_type: std::collections::BTreeMap<String, i64>,
    pub total_completed: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average_rating: Option<f64>,
}

/// Франшиза / серия / вселенная (Этап E). Связи ручные, исправляемые.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Franchise {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    /// custom | official — какой порядок показывать по умолчанию.
    pub order_mode: String,
    pub position: i64,
    pub part_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Создание/обновление франшизы из формы.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FranchiseInput {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub order_mode: Option<String>,
}

/// Карточка франшизы с частями в выбранном порядке.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FranchiseWithItems {
    pub franchise: Franchise,
    pub items: Vec<MediaItem>,
}

/// Занятие в плане досуга (Этап D). Статус занятия (planned/done/skipped)
/// независим от статуса произведения в библиотеке.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub item_id: String,
    /// planned | done | skipped
    pub status: String,
    pub position: i64,
    /// Фактически потраченное время, если пользователь указал.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_minutes: Option<i64>,
}

/// Сохранённый план.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub title: String,
    /// Дата плана (YYYY-MM-DD).
    pub plan_date: String,
    pub time_minutes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<String>,
    #[serde(default)]
    pub types: Vec<String>,
    pub entries: Vec<PlanEntry>,
    pub created_at: String,
    pub updated_at: String,
}

/// Параметры генерации плана.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanGenerateInput {
    #[serde(default = "default_time_minutes")]
    pub time_minutes: i64,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub mood: Option<String>,
    /// Пусто = любые типы.
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default = "default_plan_count")]
    pub count: i64,
}

fn default_plan_count() -> i64 {
    3
}

impl Default for PlanGenerateInput {
    fn default() -> Self {
        PlanGenerateInput {
            time_minutes: default_time_minutes(),
            date: String::new(),
            mood: None,
            types: Vec::new(),
            count: default_plan_count(),
        }
    }
}

/// Кандидат плана: произведение + длительность (или её отсутствие) и причина.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSuggestion {
    pub item: MediaItem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_minutes: Option<i64>,
    pub duration_known: bool,
    pub reason: String,
    pub score: f64,
}

/// Оценённый кандидат рекомендательного движка (для планировщика).
#[derive(Debug, Clone)]
pub struct ScoredCandidate {
    pub item: MediaItem,
    pub score: f64,
    pub reason: Option<String>,
}

/// Запись раздела «Продолжить» (Этап B): произведение + честный процент,
/// краткая сводка и дата последнего взаимодействия.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueEntry {
    pub item: MediaItem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_percent: Option<i64>,
    pub progress_summary: String,
    #[serde(default)]
    pub last_interaction_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(rename = "type")]
    pub item_type: String,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub description: Option<String>,
    /// Локальный относительный путь к обложке (в папке frontend-ассетов или кеша).
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    pub status: String,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub rating: Option<i64>,
    #[serde(default)]
    pub rating_note: Option<String>,
    #[serde(default)]
    pub runtime: Option<i64>,
    #[serde(default)]
    pub pages: Option<i64>,
    #[serde(default)]
    pub total_chapters: Option<i64>,
    #[serde(default)]
    pub total_episodes: Option<i64>,
    #[serde(default)]
    pub seasons: Option<i64>,
    #[serde(default)]
    pub progress: Option<serde_json::Value>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub external_provider: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub added_at: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub snoozed_until: Option<String>,
    /// Дата последнего взаимодействия (прогресс, статус, оценка); миграция 5.
    #[serde(default)]
    pub last_interaction_at: Option<String>,
    /// Пользовательская оценка длительности в минутах (миграция 6): учитывается
    /// планировщиком для книг/манги/игр без фактической длительности.
    #[serde(default)]
    pub estimated_minutes: Option<i64>,
    /// Только в ответах get_recommendations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Жанровые предпочтения одного типа медиа (Этап C). Вкусы по типам
/// раздельны: серьёзные книги и лёгкие комедии в кино не мешают друг другу.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypeGenrePrefs {
    #[serde(default)]
    pub liked: Vec<String>,
    #[serde(default)]
    pub disliked: Vec<String>,
}

/// Множители веса факторов рекомендаций (Этап C). 1.0 — база;
/// пользователь настраивает грубо (0.5 «ниже», 1.5 «выше»), clamp 0–2.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationWeights {
    #[serde(default = "default_weight")]
    pub genre: f64,
    #[serde(default = "default_weight")]
    pub history: f64,
    #[serde(default = "default_weight")]
    pub time: f64,
    #[serde(default = "default_weight")]
    pub favorite_type: f64,
    #[serde(default = "default_weight")]
    pub priority: f64,
    #[serde(default = "default_weight")]
    pub mood: f64,
}

fn default_weight() -> f64 {
    1.0
}

impl Default for RecommendationWeights {
    fn default() -> Self {
        RecommendationWeights {
            genre: 1.0,
            history: 1.0,
            time: 1.0,
            favorite_type: 1.0,
            priority: 1.0,
            mood: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    #[serde(default)]
    pub favorite_genres: Vec<String>,
    #[serde(default)]
    pub favorite_types: Vec<String>,
    /// Нежелательные жанры (глобально); совпадение даёт штраф.
    #[serde(default)]
    pub disliked_genres: Vec<String>,
    /// Предпочтения по типам медиа; перекрывают глобальные для своего типа.
    #[serde(default)]
    pub type_genres: std::collections::BTreeMap<String, TypeGenrePrefs>,
    /// Множители веса факторов; None = базовые веса.
    #[serde(default)]
    pub recommendation_weights: Option<RecommendationWeights>,
    #[serde(default = "default_recommendation_intensity")]
    pub recommendation_intensity: String,
    #[serde(default = "default_true")]
    pub use_time_of_day: bool,
    #[serde(default = "default_true")]
    pub seasonal_calendar: bool,
    #[serde(default = "default_snooze_days")]
    pub hide_snoozed_days: i64,
    /// Сколько дней хранить историю рекомендаций; 0 — бессрочно.
    #[serde(default = "default_rec_history_days")]
    pub recommendation_history_days: i64,
}

fn default_true() -> bool {
    true
}

fn default_recommendation_intensity() -> String {
    "balanced".into()
}

fn default_snooze_days() -> i64 {
    14
}

fn default_rec_history_days() -> i64 {
    90
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            favorite_genres: Vec::new(),
            favorite_types: Vec::new(),
            disliked_genres: Vec::new(),
            type_genres: std::collections::BTreeMap::new(),
            recommendation_weights: None,
            recommendation_intensity: default_recommendation_intensity(),
            use_time_of_day: true,
            seasonal_calendar: true,
            hide_snoozed_days: default_snooze_days(),
            recommendation_history_days: default_rec_history_days(),
        }
    }
}

/// Запись истории рекомендаций: что советник предлагал, когда и почему,
/// и что пользователь выбрал, пропустил, начал или завершил.
/// Причина берётся только из реально записанного события — не выдумывается.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationHistoryEntry {
    pub id: String,
    /// shown | refreshed | chosen | skipped | started | completed
    pub kind: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<i64>,
}

/// Различает «поле отсутствует в JSON» (None) и «поле = null» (Some(None)).
/// Нужно, потому что форма редактирования присылает все поля (null = очистить),
/// а частичные обновления (например, сохранение прогресса) — только изменённые.
pub mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn deserialize<'de, T, D>(
        deserializer: D,
    ) -> std::result::Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Some(Option::<T>::deserialize(deserializer)?))
    }

    pub fn serialize<T, S>(
        value: &Option<Option<T>>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match value {
            Some(Some(inner)) => serializer.serialize_some(inner),
            _ => serializer.serialize_none(),
        }
    }
}

/// Поля, которые разрешено менять при create/update. `title`/`type`/`status`
/// валидируются отдельно; `None` означает «не менять» при update.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPayload {
    pub title: Option<String>,
    #[serde(rename = "type", default)]
    pub item_type: Option<String>,
    #[serde(default, with = "double_option")]
    pub original_title: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub year: Option<Option<i64>>,
    #[serde(default, with = "double_option")]
    pub description: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub cover: Option<Option<String>>,
    #[serde(default)]
    pub genres: Option<Vec<String>>,
    pub status: Option<String>,
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default, with = "double_option")]
    pub runtime: Option<Option<i64>>,
    #[serde(default, with = "double_option")]
    pub pages: Option<Option<i64>>,
    #[serde(default, with = "double_option")]
    pub total_chapters: Option<Option<i64>>,
    #[serde(default, with = "double_option")]
    pub total_episodes: Option<Option<i64>>,
    #[serde(default, with = "double_option")]
    pub seasons: Option<Option<i64>>,
    #[serde(default)]
    pub progress: Option<serde_json::Value>,
    #[serde(default, with = "double_option")]
    pub source: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub external_provider: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub external_id: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub source_url: Option<Option<String>>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default, with = "double_option")]
    pub snoozed_until: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub estimated_minutes: Option<Option<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemFilters {
    #[serde(default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAction {
    pub id: String,
    pub item_id: Option<String>,
    pub action_type: String,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub total: i64,
    pub want: i64,
    pub in_progress: i64,
    pub paused: i64,
    pub completed: i64,
    pub dropped: i64,
    pub deferred: i64,
    pub completion_percent: i64,
    pub rated: i64,
    pub average_rating: Option<f64>,
    pub by_type: std::collections::BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub items: Vec<MediaItem>,
    pub preferences: Preferences,
    pub stats: Stats,
    /// Главный (приоритетный) событийный календарь на сегодня.
    pub seasonal: EventCalendar,
    /// Все активные события (для раздела событий).
    #[serde(default)]
    pub active_events: Vec<ActiveEventSummary>,
    #[serde(default)]
    pub user_events: Vec<EventInfo>,
    pub is_demo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationContext {
    #[serde(default = "default_time_minutes")]
    pub time_minutes: i64,
    #[serde(default)]
    pub mood: Option<String>,
    #[serde(default)]
    pub local_time: Option<String>,
    #[serde(default)]
    pub time_of_day: Option<String>,
}

fn default_time_minutes() -> i64 {
    120
}

impl Default for RecommendationContext {
    fn default() -> Self {
        RecommendationContext {
            time_minutes: default_time_minutes(),
            mood: None,
            local_time: None,
            time_of_day: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDay {
    /// Номер слота (0-based) в календаре события.
    pub slot: i64,
    #[serde(default)]
    pub item: Option<MediaItem>,
    pub locked: bool,
    pub opened: bool,
    pub is_today: bool,
}

/// Календарь событийного периода (новый год, Хэллоуин, пользовательское
/// событие…). `active = false` — подходящих произведений нет или период
/// не идёт: пустой календарь не генерируется (PROMPT §3.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventCalendar {
    pub active: bool,
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub event_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub start_date: String,
    #[serde(default)]
    pub end_date: String,
    #[serde(default)]
    pub days: Vec<EventDay>,
    #[serde(default)]
    pub eligible_count: i64,
    #[serde(default)]
    pub today_slot: i64,
    #[serde(default)]
    pub period_key: String,
    #[serde(default)]
    pub priority: i64,
}

impl EventCalendar {
    /// Неактивный календарь: период не идёт или нет подходящих произведений.
    pub fn inactive(today: chrono::NaiveDate) -> Self {
        EventCalendar {
            active: false,
            event_id: String::new(),
            event_name: String::new(),
            description: String::new(),
            start_date: today.to_string(),
            end_date: today.to_string(),
            days: Vec::new(),
            eligible_count: 0,
            today_slot: -1,
            period_key: String::new(),
            priority: 0,
        }
    }
}

/// Пользовательское событие (для раздела событий).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start_date: String,
    pub end_date: String,
    pub days: i64,
    pub annual: bool,
    pub priority: i64,
    pub custom: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub item_types: Vec<String>,
}

/// Тег произведения и число записей, где он используется.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    pub name: String,
    pub count: i64,
}

/// Пользовательская коллекция — подборка ссылок на произведения.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    pub position: i64,
    pub item_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Создание/обновление коллекции из frontend-формы.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
}

/// Коллекция с содержимым — для экрана просмотра коллекции.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionWithItems {
    pub collection: Collection,
    pub items: Vec<MediaItem>,
}

/// Аргументы create_user_event / update_user_event из frontend-формы.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPayload {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start_date: String,
    pub days: i64,
    #[serde(default)]
    pub annual: bool,
    #[serde(default = "default_event_priority")]
    pub priority: i64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub item_types: Vec<String>,
}

fn default_event_priority() -> i64 {
    60
}

/// Краткое описание активного события для списка.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveEventSummary {
    pub event_id: String,
    pub name: String,
    pub description: String,
    pub start_date: String,
    pub end_date: String,
    pub days: i64,
    pub today_slot: i64,
    pub priority: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub title: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(rename = "type")]
    pub item_type: String,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub description: Option<String>,
    /// URL обложки провайдера; при добавлении backend скачает её в локальный кеш.
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub runtime: Option<i64>,
    #[serde(default)]
    pub pages: Option<i64>,
    #[serde(default)]
    pub total_chapters: Option<i64>,
    #[serde(default)]
    pub total_episodes: Option<i64>,
    #[serde(default)]
    pub seasons: Option<i64>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popularity_score: Option<f64>,
    #[serde(default)]
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSearchQuery {
    pub query: String,
    #[serde(default)]
    pub item_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub success: bool,
    pub imported_items: i64,
    pub imported_actions: i64,
    /// Коллекции, восстановленные из копии (формат v3); для v1/v2 — 0.
    pub imported_collections: i64,
    pub message: String,
}

// ---- Валидация enum-значений ----

pub const ITEM_TYPES: [&str; 7] = ["movie", "series", "anime", "manga", "book", "video", "game"];
pub const STATUSES: [&str; 6] = [
    "want",
    "in_progress",
    "paused",
    "completed",
    "dropped",
    "deferred",
];
pub const MOODS: [&str; 4] = ["light", "intense", "serious", "unusual"];
pub const TIME_OF_DAYS: [&str; 4] = ["ночь", "утро", "день", "вечер"];

pub fn is_valid_item_type(value: &str) -> bool {
    ITEM_TYPES.contains(&value)
}

pub fn is_valid_status(value: &str) -> bool {
    STATUSES.contains(&value)
}

pub fn is_valid_mood(value: &str) -> bool {
    MOODS.contains(&value)
}

pub fn is_valid_time_of_day(value: &str) -> bool {
    TIME_OF_DAYS.contains(&value)
}
