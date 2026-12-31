/*
 * KnigaY frontend data adapter.
 *
 * Tauri-режим: все вызовы идут в Rust-команды (window.__TAURI__.core.invoke).
 * Ошибки backend не прячутся и не подменяются демо-данными.
 *
 * Браузерный preview: тот же контракт данных и та же логика рекомендаций,
 * тегов и событийных календарей, но состояние хранится в localStorage.
 * Демо-данные никогда не попадают в настоящее приложение.
 *
 * Контракт (PROMPT §1, §6): один жест пользователя = один вызов backend.
 * Транзакционные операции (rate/choose/start/complete/skip/snooze/progress)
 * пишут данные и историю действий атомарно на стороне Rust.
 */

const STORAGE_KEY = "myshelf.frontend.demo.v2";
const PLACEHOLDER = "assets/poster-generic.svg";

const seedItems = [
  {
    id: "m1",
    title: "Дюна",
    originalTitle: "Dune",
    type: "movie",
    year: 2021,
    genres: ["Фантастика", "Приключения"],
    runtime: 155,
    description: "Путешествие на пустынную планету Арракис.",
    cover: "assets/poster-dune.svg",
    status: "want",
    priority: 2,
    rating: null,
    progress: null,
    source: "demo",
    tags: ["science-fiction"],
    addedAt: "2026-11-18T12:00:00Z",
  },
  {
    id: "m2",
    title: "Интерстеллар",
    originalTitle: "Interstellar",
    type: "movie",
    year: 2014,
    genres: ["Фантастика", "Драма"],
    runtime: 169,
    description: "Экспедиция за пределы привычного мира.",
    cover: "assets/poster-interstellar.svg",
    status: "want",
    priority: 1,
    rating: null,
    progress: null,
    source: "demo",
    tags: [],
    addedAt: "2026-11-20T12:00:00Z",
  },
  {
    id: "m3",
    title: "Шерлок",
    originalTitle: "Sherlock",
    type: "series",
    year: 2010,
    genres: ["Детектив", "Драма"],
    runtime: 90,
    totalEpisodes: 13,
    seasons: 4,
    description: "Современная версия историй о Шерлоке Холмсе.",
    cover: "assets/poster-sherlock.svg",
    status: "in_progress",
    priority: 2,
    rating: null,
    progress: { season: 2, episode: 3 },
    source: "demo",
    tags: [],
    addedAt: "2026-10-10T12:00:00Z",
  },
  {
    id: "m4",
    title: "Берсерк",
    originalTitle: "ベルセルク",
    type: "manga",
    year: 1989,
    genres: ["Тёмное фэнтези", "Приключения"],
    totalChapters: 376,
    description: "Мрачная история о судьбе и воле.",
    cover: "assets/poster-berserk.svg",
    status: "want",
    priority: 3,
    rating: null,
    progress: null,
    source: "demo",
    tags: [],
    addedAt: "2026-11-22T12:00:00Z",
  },
  {
    id: "m5",
    title: "Клаус",
    originalTitle: "Klaus",
    type: "movie",
    year: 2019,
    genres: ["Анимация", "Семейный", "Рождество"],
    runtime: 96,
    description: "Тёплая история, которая возвращает веру в чудеса.",
    cover: "assets/poster-klaus.svg",
    status: "want",
    priority: 3,
    rating: null,
    progress: null,
    source: "demo",
    tags: ["christmas", "new-year", "winter"],
    addedAt: "2026-11-25T12:00:00Z",
  },
  {
    id: "m6",
    title: "Один дома",
    originalTitle: "Home Alone",
    type: "movie",
    year: 1990,
    genres: ["Комедия", "Семейный", "Рождество"],
    runtime: 103,
    description: "Кевин остаётся дома один на Рождество.",
    cover: "assets/poster-homealone.svg",
    status: "want",
    priority: 3,
    rating: null,
    progress: null,
    source: "demo",
    tags: ["christmas", "new-year", "winter"],
    addedAt: "2026-11-26T12:00:00Z",
  },
  {
    id: "m7",
    title: "Полярный экспресс",
    originalTitle: "The Polar Express",
    type: "movie",
    year: 2004,
    genres: ["Анимация", "Приключения", "Рождество"],
    runtime: 100,
    description: "Ночное путешествие на поезде к Северному полюсу.",
    cover: "assets/poster-polar.svg",
    status: "want",
    priority: 2,
    rating: null,
    progress: null,
    source: "demo",
    tags: ["christmas", "new-year", "winter"],
    addedAt: "2026-11-27T12:00:00Z",
  },
  {
    id: "m8",
    title: "Путь королей",
    originalTitle: "The Way of Kings",
    type: "book",
    year: 2010,
    genres: ["Фэнтези", "Приключения"],
    pages: 1007,
    description: "Начало масштабной фэнтезийной саги.",
    cover: "assets/poster-book.svg",
    status: "in_progress",
    priority: 2,
    rating: null,
    progress: { page: 214 },
    source: "demo",
    tags: [],
    addedAt: "2026-09-11T12:00:00Z",
  },
  {
    id: "m9",
    title: "Прибытие",
    originalTitle: "Arrival",
    type: "movie",
    year: 2016,
    genres: ["Фантастика", "Драма"],
    runtime: 116,
    description: "Контакт с неизвестной цивилизацией.",
    cover: "assets/poster-arrival.svg",
    status: "want",
    priority: 1,
    rating: null,
    progress: null,
    source: "demo",
    tags: [],
    addedAt: "2026-11-28T12:00:00Z",
  },
  {
    id: "m10",
    title: "Атака титанов",
    originalTitle: "進撃の巨人",
    type: "anime",
    year: 2013,
    genres: ["Аниме", "Фэнтези", "Драма"],
    runtime: 24,
    totalEpisodes: 87,
    seasons: 4,
    description: "Человечество борется за выживание за стенами.",
    cover: "assets/poster-titans.svg",
    status: "in_progress",
    priority: 3,
    rating: 9,
    progress: { season: 2, episode: 5 },
    source: "demo",
    tags: [],
    addedAt: "2026-08-05T12:00:00Z",
  },
];

const seedPreferences = {
  favoriteGenres: ["Фантастика", "Фэнтези", "Детектив"],
  favoriteTypes: ["movie", "series", "manga", "book"],
  dislikedGenres: [],
  typeGenres: {},
  recommendationIntensity: "balanced",
  useTimeOfDay: true,
  seasonalCalendar: true,
  hideSnoozedDays: 14,
};

// Встроенные события — зеркало events.rs::builtin_events().
const BUILTIN_EVENTS = [
  {
    id: "new_year",
    name: "Новогодний адвент",
    description:
      "Новогодние и рождественские произведения твоей полки — по одному в день.",
    start: [12, 1],
    days: 31,
    annual: true,
    priority: 100,
    tags: ["christmas", "new-year", "новый год", "рождество"],
    genres: ["рождеств", "рождественск", "новогодн", "новогодняя"],
    keywords: ["новый год", "рождество", "новогодн"],
    itemTypes: [],
  },
  {
    id: "halloween",
    name: "Хэллоуин-календарь",
    description:
      "Последняя неделя октября: хорроры, триллеры и мистика из твоей библиотеки.",
    start: [10, 24],
    days: 8,
    annual: true,
    priority: 90,
    tags: ["halloween", "хэллоуин", "horror"],
    genres: ["ужасы", "ужас", "хоррор", "мистика", "триллер"],
    keywords: ["хэллоуин", "halloween"],
    itemTypes: [],
  },
  {
    id: "valentine",
    name: "Февраль романтики",
    description:
      "14 дней до Дня святого Валентина: любовные истории из твоей коллекции.",
    start: [2, 1],
    days: 14,
    annual: true,
    priority: 80,
    tags: ["valentine", "romance", "романтика"],
    genres: ["романт", "любовн"],
    keywords: [],
    itemTypes: [],
  },
  {
    id: "summer",
    name: "Летний сезон",
    description: "Лёгкие летние приключения и путешествия всё лето.",
    start: [6, 1],
    days: 62,
    annual: true,
    priority: 40,
    tags: ["summer", "лето"],
    genres: [],
    keywords: ["летние каникулы", "лето", "пляж", "отпуск"],
    itemTypes: [],
  },
  {
    id: "autumn",
    name: "Осенняя атмосфера",
    description: "Атмосферные детективы и мистика осени.",
    start: [9, 15],
    days: 30,
    annual: true,
    priority: 40,
    tags: ["autumn", "осень"],
    genres: ["детектив", "нуар"],
    keywords: ["осень", "дождлив"],
    itemTypes: [],
  },
  {
    id: "spring",
    name: "Весеннее обновление",
    description: "Весенние подборки на вашу полку.",
    start: [3, 1],
    days: 21,
    annual: true,
    priority: 40,
    tags: ["spring", "весна"],
    genres: [],
    keywords: ["весна", "весенн"],
    itemTypes: [],
  },
];

const catalogSamples = [
  {
    title: "Дюна",
    originalTitle: "Dune",
    type: "movie",
    year: 2021,
    genres: ["Фантастика", "Приключения"],
    runtime: 155,
    description: "Путешествие на пустынную планету Арракис.",
    cover: "assets/poster-dune.svg",
    tags: [],
    provider: "demo",
    providerId: "demo-0",
    sourceUrl: "https://www.themoviedb.org/movie/438631",
  },
  {
    title: "Клаус",
    originalTitle: "Klaus",
    type: "movie",
    year: 2019,
    genres: ["Анимация", "Семейный", "Рождество"],
    runtime: 96,
    description: "Рождественская история о дружбе и доброте.",
    cover: "assets/poster-klaus.svg",
    tags: ["christmas", "new-year", "winter"],
    provider: "demo",
    providerId: "demo-1",
    sourceUrl: "https://www.themoviedb.org/movie/505954",
  },
  {
    title: "Один дома",
    originalTitle: "Home Alone",
    type: "movie",
    year: 1990,
    genres: ["Комедия", "Семейный", "Рождество"],
    runtime: 103,
    description: "Комедия о мальчике, оставшемся дома один.",
    cover: "assets/poster-homealone.svg",
    tags: ["christmas", "new-year", "winter"],
    provider: "demo",
    providerId: "demo-2",
    sourceUrl: "https://www.themoviedb.org/movie/771",
  },
  {
    title: "Полярный экспресс",
    originalTitle: "The Polar Express",
    type: "movie",
    year: 2004,
    genres: ["Анимация", "Приключения", "Рождество"],
    runtime: 100,
    description: "Зимнее путешествие на Северный полюс.",
    cover: "assets/poster-polar.svg",
    tags: ["christmas", "new-year", "winter"],
    provider: "demo",
    providerId: "demo-3",
    sourceUrl: "https://www.themoviedb.org/movie/699",
  },
  {
    title: "Интерстеллар",
    originalTitle: "Interstellar",
    type: "movie",
    year: 2014,
    genres: ["Фантастика", "Драма"],
    runtime: 169,
    description: "Космическая экспедиция ради будущего человечества.",
    cover: "assets/poster-interstellar.svg",
    tags: [],
    provider: "demo",
    providerId: "demo-4",
    sourceUrl: "https://www.themoviedb.org/movie/157336",
  },
];

const DEMO_DEDUP_MS = 6 * 60 * 60 * 1000;
const DAY_MS = 86400000;

// Настроение — заметный фильтр, а не косметика: совпадение жанров с
// настроением поднимает запись, несовпадение — опускает (жалоба №15:
// «как бы ни менял серьёзное/захватывающее/необычное — одно и то же
// показывает»). Зеркало рекомендательных весов recommendations.rs.
const MOOD_WEIGHT = 14;
const MOOD_MISMATCH_PENALTY = 6;

function deepCopy(value) {
  return JSON.parse(JSON.stringify(value));
}
function downloadBackup(text) {
  const blob = new Blob([text], { type: "application/json;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  const date = new Date().toISOString().slice(0, 10);
  a.href = url;
  a.download = `knigay-backup-${date}.json`;
  a.hidden = true;
  document.body.appendChild(a);
  a.click();
  a.remove();

  // WebView2 может начать обработку загрузки после click().
  // Не отзывать object URL синхронно: иначе скачивание обрывается.
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
function uid(prefix = "item") {
  return `${prefix}_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 7)}`;
}
function nowISO() {
  return new Date().toISOString();
}

// ---- Даты: только UTC-полночь из локальных компонентов, без сдвига дня ----
function utcDate(y, m, d) {
  return new Date(Date.UTC(y, m - 1, d));
}
function todayDate() {
  const n = new Date();
  return utcDate(n.getFullYear(), n.getMonth() + 1, n.getDate());
}
function parseDateOnly(raw) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(raw || ""));
  if (!m) return null;
  const d = utcDate(+m[1], +m[2], +m[3]);
  return Number.isNaN(d.getTime()) ? null : d;
}
function isoDate(date) {
  return date.toISOString().slice(0, 10);
}
function addDays(date, days) {
  return new Date(date.getTime() + days * DAY_MS);
}
function diffDays(from, to) {
  return Math.round((to.getTime() - from.getTime()) / DAY_MS);
}

function getDemoState() {
  let parsed = null;
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) parsed = JSON.parse(stored);
  } catch (e) {
    console.warn("Не удалось прочитать demo storage", e);
  }
  const initial =
    parsed && Array.isArray(parsed.items)
      ? parsed
      : {
          items: deepCopy(seedItems),
          preferences: deepCopy(seedPreferences),
          actions: [],
          userEvents: [],
          eventEntries: {},
          collections: [],
          version: 3,
        };
  // Совместимость с ранними demo-снапшотами.
  initial.userEvents = Array.isArray(initial.userEvents)
    ? initial.userEvents
    : [];
  initial.eventEntries =
    initial.eventEntries && typeof initial.eventEntries === "object"
      ? initial.eventEntries
      : {};
  initial.actions = Array.isArray(initial.actions) ? initial.actions : [];
  initial.collections = Array.isArray(initial.collections)
    ? initial.collections
    : [];
  // Этапы C–G (demo): планы, франшизы, умные коллекции.
  initial.plans = Array.isArray(initial.plans) ? initial.plans : [];
  initial.franchises = Array.isArray(initial.franchises)
    ? initial.franchises
    : [];
  initial.franchiseItems = Array.isArray(initial.franchiseItems)
    ? initial.franchiseItems
    : [];
  initial.smartCollections = Array.isArray(initial.smartCollections)
    ? initial.smartCollections
    : [];
  // Мягко удалённые записи (undo) остаются в состоянии — их фильтруют
  // выдачи (bootstrap/listItems/getCollection); restoreItem снимает метку.
  initial.preferences = {
    ...deepCopy(seedPreferences),
    ...(initial.preferences || {}),
  };
  initial.version = 3;
  saveDemoState(initial);
  return initial;
}
function saveDemoState(state) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch (e) {
    console.warn("Не удалось сохранить demo storage", e);
  }
}
function updateDemo(mutator) {
  const s = getDemoState();
  const out = mutator(s);
  saveDemoState(s);
  return out;
}
function demoItem(s, id) {
  const item = s.items.find((x) => x.id === id);
  if (!item) throw new Error("Произведение не найдено");
  return item;
}

function normalizeTags(tags, max = 30) {
  const seen = new Set();
  const out = [];
  for (const raw of tags || []) {
    const tag = String(raw).trim();
    if (!tag) continue;
    if ([...tag].length > 40) throw new Error("Тег длиннее 40 символов");
    const key = tag.toLocaleLowerCase("ru");
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(tag);
  }
  if (out.length > max) throw new Error("Не больше 30 тегов на произведение");
  return out;
}

function eventHasCriteria(def) {
  return (
    (def.tags || []).some((t) => String(t).trim()) ||
    (def.genres || []).some((g) => String(g).trim()) ||
    (def.keywords || []).some((k) => String(k).trim())
  );
}
function eventMatches(def, item) {
  if (!eventHasCriteria(def)) return false;
  const tags = (def.tags || [])
    .map((t) => String(t).trim().toLocaleLowerCase("ru"))
    .filter(Boolean);
  if (
    (item.tags || []).some((t) =>
      tags.includes(String(t).trim().toLocaleLowerCase("ru")),
    )
  )
    return true;
  const genres = (def.genres || [])
    .map((g) => String(g).trim().toLocaleLowerCase("ru"))
    .filter(Boolean);
  if (
    (item.genres || []).some((g) => {
      const lower = String(g).trim().toLocaleLowerCase("ru");
      return (
        lower &&
        genres.some((needle) => lower === needle || lower.startsWith(needle))
      );
    })
  )
    return true;
  const haystack =
    `${item.title || ""} ${item.description || ""}`.toLocaleLowerCase("ru");
  return (def.keywords || [])
    .map((k) => String(k).trim().toLocaleLowerCase("ru"))
    .some((k) => k && haystack.includes(k));
}
function typeAllowed(def, item) {
  return !(def.itemTypes || []).length || def.itemTypes.includes(item.type);
}

function resolveAnnual(def, today) {
  const start = utcDate(today.getUTCFullYear(), def.start[0], def.start[1]);
  if (today < start) return null;
  const end = addDays(start, def.days);
  if (today >= end) return null;
  return { start, slot: diffDays(start, today) };
}
function userEventActive(event, today) {
  const stored = parseDateOnly(event.startDate);
  if (!stored) return null;
  if (event.annual) {
    return resolveAnnual(
      {
        start: [stored.getUTCMonth() + 1, stored.getUTCDate()],
        days: Number(event.days) || 1,
      },
      today,
    );
  }
  if (today < stored) return null;
  const end = addDays(stored, Number(event.days) || 1);
  if (today >= end) return null;
  return { start: stored, slot: diffDays(stored, today) };
}

function eventDefinition(event) {
  return {
    id: event.id,
    name: event.name,
    description: event.description || "",
    days: Number(event.days) || 1,
    priority: Number(event.priority) || 0,
    tags: event.tags || [],
    genres: event.genres || [],
    keywords: event.keywords || [],
    itemTypes: event.itemTypes || [],
  };
}

function seedNumber(text) {
  let hash = 2166136261 >>> 0;
  for (const ch of String(text)) {
    hash ^= ch.codePointAt(0);
    hash = Math.imul(hash, 16777619) >>> 0;
  }
  return hash || 1;
}
function seededRandom(seed) {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13;
    state >>>= 0;
    state ^= state >>> 17;
    state ^= state << 5;
    state >>>= 0;
    return state / 4294967296;
  };
}
function shuffledIndices(length, seed) {
  const idx = Array.from({ length }, (_, i) => i);
  const next = seededRandom(seed);
  for (let i = idx.length - 1; i > 0; i--) {
    const j = Math.floor(next() * (i + 1));
    [idx[i], idx[j]] = [idx[j], idx[i]];
  }
  return idx;
}

/*
 * Календарь события: та же модель, что build_event_calendar в Rust.
 * - без критериев отбора календарь неактивен;
 * - открытые и прошедшие дни сохраняются, будущие пересобираются;
 * - удалённые произведения заменяются, поздние попадают в свободные слоты;
 * - детерминированный seed периода не меняет раскладку при перезапуске.
 */
function buildCalendar(s, def, start, todaySlot, today) {
  if (!eventHasCriteria(def)) return inactiveCalendar(def, today);
  const eligible = s.items.filter(
    (item) => typeAllowed(def, item) && eventMatches(def, item),
  );
  if (!eligible.length) return inactiveCalendar(def, today);
  const days = Math.max(1, Number(def.days) || 1);
  const periodKey = def.annual
    ? `${def.id}-${start.getUTCFullYear()}`
    : `${def.id}-${isoDate(start)}`;
  const all = s.eventEntries[periodKey] || {};
  const live = new Map(s.items.map((item) => [item.id, item]));

  const entries = {};
  for (const [slotRaw, entry] of Object.entries(all)) {
    const slot = Number(slotRaw);
    if (!Number.isInteger(slot) || slot < 0 || slot >= days) continue;
    if (!entry || !live.has(entry.itemId)) continue;
    if (entry.openedAt || slot <= todaySlot)
      entries[slot] = {
        itemId: entry.itemId,
        openedAt: entry.openedAt || null,
      };
  }

  const pool = [...eligible].sort((a, b) => {
    const byAdded = String(b.addedAt || "").localeCompare(
      String(a.addedAt || ""),
    );
    return byAdded || String(a.id).localeCompare(String(b.id));
  });
  const order = shuffledIndices(pool.length, seedNumber(periodKey));
  const plan = [];
  {
    let previous = null;
    let cursor = 0;
    for (let slot = 0; slot < days; slot++) {
      let chosen = pool[order[cursor % order.length]].id;
      if (pool.length > 1) {
        let tries = 0;
        while (chosen === previous && tries < pool.length) {
          cursor++;
          chosen = pool[order[cursor % order.length]].id;
          tries++;
        }
      }
      previous = chosen;
      plan.push(chosen);
      cursor++;
    }
  }
  for (let slot = 0; slot < days; slot++) {
    if (!entries[slot]) entries[slot] = { itemId: plan[slot], openedAt: null };
  }
  s.eventEntries[periodKey] = entries;

  const dayList = Array.from({ length: days }, (_, slot) => {
    const entry = entries[slot];
    const item = entry ? live.get(entry.itemId) : null;
    return {
      slot,
      item: item ? deepCopy(item) : null,
      locked: slot > todaySlot,
      opened: Boolean(entry?.openedAt) || slot < todaySlot,
      isToday: slot === todaySlot,
    };
  });
  return {
    active: true,
    eventId: def.id,
    eventName: def.name,
    description: def.description || "",
    startDate: isoDate(start),
    endDate: isoDate(addDays(start, days - 1)),
    days: dayList,
    eligibleCount: eligible.length,
    todaySlot,
    periodKey,
    priority: Number(def.priority) || 0,
  };
}
function inactiveCalendar(def, today) {
  return {
    active: false,
    eventId: def.id || "",
    eventName: def.name || "",
    description: def.description || "",
    startDate: isoDate(today),
    endDate: isoDate(today),
    days: [],
    eligibleCount: 0,
    todaySlot: -1,
    periodKey: "",
    priority: Number(def.priority) || 0,
  };
}

function activeEventCalendars(s, today) {
  if (s.preferences.seasonalCalendar === false) return [];
  const result = [];
  for (const def of BUILTIN_EVENTS) {
    const active = resolveAnnual(def, today);
    if (active) {
      const calendar = buildCalendar(
        s,
        { ...def, annual: true },
        active.start,
        active.slot,
        today,
      );
      if (calendar.active) result.push(calendar);
    }
  }
  for (const event of s.userEvents) {
    const active = userEventActive(event, today);
    if (!active) continue;
    const def = eventDefinition(event);
    def.annual = Boolean(event.annual);
    const calendar = buildCalendar(s, def, active.start, active.slot, today);
    if (calendar.active) result.push(calendar);
  }
  result.sort(
    (a, b) => b.priority - a.priority || a.eventId.localeCompare(b.eventId),
  );
  return result;
}
function seasonalCalendar(s, today = todayDate()) {
  if (s.preferences.seasonalCalendar === false)
    return inactiveCalendar({}, today);
  return activeEventCalendars(s, today)[0] || inactiveCalendar({}, today);
}

// ---- Рекомендации: зеркало recommendations.rs ----
function actionTime(action) {
  const t = Date.parse(action.createdAt || "");
  return Number.isFinite(t) ? t : null;
}
function latestActionForItem(s, itemId, types) {
  let latest = null;
  for (const action of s.actions) {
    if (action.itemId !== itemId) continue;
    if (!types.includes(action.type)) continue;
    const at = actionTime(action);
    if (at !== null && (latest === null || at > latest)) latest = at;
  }
  return latest;
}
function actionListHasItem(action, field, itemId) {
  const list = action.value && action.value[field];
  return Array.isArray(list) && list.includes(itemId);
}
function lastShownSet(s) {
  let latest = null;
  for (const action of s.actions) {
    if (action.type !== "recommendation_shown") continue;
    const at = actionTime(action);
    if (at === null) continue;
    if (!latest || at > latest.at)
      latest = {
        at,
        ids: Array.isArray(action.value?.itemIds) ? action.value.itemIds : [],
      };
  }
  return latest;
}
function lastRefreshAt(s) {
  let latest = null;
  for (const action of s.actions) {
    if (action.type !== "recommendations_refreshed") continue;
    const at = actionTime(action);
    if (at !== null && (latest === null || at > latest)) latest = at;
  }
  return latest;
}
function decayedPenalty(at, nowMs, days, weight) {
  if (at === null) return 0;
  const age = (nowMs - at) / DAY_MS;
  if (age < 0 || age >= days) return 0;
  return weight * (1 - age / days);
}
function scoreDemoItem(s, item, context, relaxed, nowMs) {
  const prefs = s.preferences;
  const favorite = prefs.favoriteGenres || [];
  let score = 0;
  const matchedGenres = (item.genres || []).filter((g) => favorite.includes(g));
  score += Math.min(30, matchedGenres.length * 10);

  // История других произведений: высокие оценки/завершения усиливают
  // общий жанр и тип, низкие — ослабляют.
  const itemGenres = new Set(
    (item.genres || []).map((g) => g.toLocaleLowerCase("ru")),
  );
  let positive = 0,
    negative = 0,
    typePos = 0,
    typeNeg = 0;
  for (const action of s.actions) {
    if (!action.itemId || action.itemId === item.id) continue;
    const other = s.items.find((x) => x.id === action.itemId);
    if (!other) continue;
    const rating =
      typeof action.value === "number" ? action.value : action.value?.rating;
    const isPositive =
      action.type === "started" ||
      action.type === "completed" ||
      action.type === "chosen" ||
      (action.type === "rated" && rating >= 8);
    const isNegative = action.type === "rated" && rating >= 1 && rating <= 4;
    if (!isPositive && !isNegative) continue;
    const sameGenre = (other.genres || []).some((g) =>
      itemGenres.has(g.toLocaleLowerCase("ru")),
    );
    const sameType = other.type === item.type;
    if (sameGenre || sameType) {
      isPositive ? positive++ : negative++;
      if (sameType) {
        isPositive ? typePos++ : typeNeg++;
      }
    }
  }
  score +=
    14 * (positive / (positive + 3)) -
    14 * (negative / (negative + 1)) +
    (11 * (typePos / (typePos + 4)) - 11 * (typeNeg / (typeNeg + 1)));

  const time = Number(context.timeMinutes) || 120;
  if ((item.type === "movie" || item.type === "video") && item.runtime > 0) {
    score +=
      item.runtime <= time
        ? 20
        : Math.max(
            0,
            20 *
              (1 - ((item.runtime - time) / Math.max(1, item.runtime)) * 1.6),
          );
  } else if (
    (item.type === "series" || item.type === "anime") &&
    item.runtime > 0
  ) {
    score +=
      item.runtime <= time
        ? 18
        : Math.max(
            0,
            18 *
              (1 - ((item.runtime - time) / Math.max(1, item.runtime)) * 1.6),
          );
  } else {
    score += 11;
  }

  if ((prefs.favoriteTypes || []).includes(item.type)) score += 10;
  score += item.priority >= 3 ? 10 : item.priority === 2 ? 6 : 3;

  let contextScore = 0;
  const timeOfDay = context.timeOfDay;
  const heavy = ["movie", "series", "anime", "video"].includes(item.type);
  if (prefs.useTimeOfDay !== false) {
    if (
      (timeOfDay === "вечер" && heavy) ||
      ((timeOfDay === "утро" || timeOfDay === "день") && item.type === "book")
    )
      contextScore += 2.5;
  }
  const moodPatterns = {
    light: [
      "Комедия",
      "Комед",
      "Семейн",
      "Анимация",
      "Мюзикл",
      "Ситком",
      "Романтика",
      "Романтическая",
    ],
    intense: [
      "Триллер",
      "Боевик",
      "Детектив",
      "Ужасы",
      "Криминал",
      "Саспенс",
      "Экшен",
    ],
    serious: [
      "Драма",
      "Документальный",
      "История",
      "Биография",
      "Военн",
      "Научный",
    ],
    unusual: [
      "Фантастика",
      "Фэнтези",
      "Артхаус",
      "Экспериментальн",
      "Сюрреализм",
      "Аниме",
    ],
  };
  const mood = context.mood;
  let moodMatched = false;
  if (mood && moodPatterns[mood]) {
    moodMatched = (item.genres || []).some((g) =>
      moodPatterns[mood].some((p) =>
        g.toLocaleLowerCase("ru").includes(p.toLocaleLowerCase("ru")),
      ),
    );
  }
  score += Math.min(5, contextScore);
  if (mood && moodPatterns[mood]) {
    score += moodMatched ? MOOD_WEIGHT : -MOOD_MISMATCH_PENALTY;
  }

  const skip = latestActionForItem(s, item.id, ["skipped"]);
  const snooze = latestActionForItem(s, item.id, ["snoozed"]);
  const chosen = latestActionForItem(s, item.id, ["chosen"]);
  score -= decayedPenalty(skip, nowMs, 7, 22);
  score -= decayedPenalty(snooze, nowMs, 14, 28);
  score -= decayedPenalty(chosen, nowMs, 10, 35);

  if (!relaxed) {
    let shown = null;
    for (const action of s.actions) {
      if (
        action.type !== "recommendation_shown" ||
        !actionListHasItem(action, "itemIds", item.id)
      )
        continue;
      const at = actionTime(action);
      if (at !== null && (shown === null || at > shown)) shown = at;
    }
    score -= decayedPenalty(shown, nowMs, 3, 12);
    let refresh = null;
    let refreshForItem = null;
    for (const action of s.actions) {
      if (action.type !== "recommendations_refreshed") continue;
      const at = actionTime(action);
      if (at === null) continue;
      if (refresh === null || at > refresh) refresh = at;
      if (
        actionListHasItem(action, "previousItemIds", item.id) &&
        (refreshForItem === null || at > refreshForItem)
      )
        refreshForItem = at;
    }
    if (refresh !== null && (refreshForItem !== null || shown !== null))
      score -= decayedPenalty(refresh, nowMs, 3, 18);
  }
  const reason = reasonFor(item, favorite, time, mood && moodMatched);
  return { score, reason };
}
function reasonFor(item, favorite, time, moodMatched) {
  if (moodMatched) return "Подобрано под настроение";
  const matched = (item.genres || []).filter((g) => favorite.includes(g));
  if (item.runtime && item.runtime <= time)
    return "Подходит под выбранное время";
  if (matched.length) return `Твои жанры: ${matched.slice(0, 2).join(", ")}`;
  if (item.priority >= 3) return "Высокий приоритет в твоём списке";
  if (item.runtime && item.runtime <= time * 1.25)
    return `Укладывается в ${time} мин.`;
  return "Подходит под твои предпочтения";
}
function eligibleForRecommendation(item, nowMs) {
  if (item.status === "want") return true;
  if (item.status !== "deferred") return false;
  if (!item.snoozedUntil) return true;
  const until = Date.parse(item.snoozedUntil);
  return !Number.isFinite(until) || until <= nowMs;
}
function demoRecommendations(s, context) {
  const nowMs = Date.now();
  const candidates = s.items.filter((item) =>
    eligibleForRecommendation(item, nowMs),
  );
  const primary = candidates
    .map((item) => ({ item, ...scoreDemoItem(s, item, context, false, nowMs) }))
    .filter((entry) => entry.score >= 0);
  const sortEntries = (a, b) =>
    b.score - a.score ||
    String(b.item.addedAt || "").localeCompare(String(a.item.addedAt || ""));
  primary.sort(sortEntries);
  const target = Math.max(1, Math.min(8, Number(context.limit) || 8));
  let selected = primary.slice(0, target);
  if (selected.length < target) {
    const shownIds = new Set(selected.map((entry) => entry.item.id));
    const fallback = candidates
      .map((item) => ({
        item,
        ...scoreDemoItem(s, item, context, true, nowMs),
      }))
      .filter((entry) => !shownIds.has(entry.item.id));
    fallback.sort(sortEntries);
    selected = selected.concat(fallback).slice(0, target);
  }

  // «Обновить» обязан менять набор, если есть альтернативы.
  const shownEvent = lastShownSet(s);
  const refreshAt = lastRefreshAt(s);
  const refreshedAfterShown =
    refreshAt !== null && (!shownEvent || refreshAt > shownEvent.at);
  const selectedIds = selected.map((entry) => entry.item.id);
  if (
    refreshedAfterShown &&
    shownEvent &&
    shownEvent.ids.length &&
    selectedIds.length === shownEvent.ids.length &&
    selectedIds.every((id, i) => id === shownEvent.ids[i])
  ) {
    const current = new Set(selectedIds);
    const alternatives = candidates
      .map((item) => ({
        item,
        ...scoreDemoItem(s, item, context, true, nowMs),
      }))
      .filter((entry) => !current.has(entry.item.id))
      .sort(sortEntries);
    if (alternatives.length) {
      if (selected.length >= 2) selected.pop();
      selected.push(alternatives[0]);
    }
  }

  const result = selected.map((entry) => ({
    ...deepCopy(entry.item),
    recommendationScore: Math.max(0, Math.min(100, Math.round(entry.score))),
    reason: entry.reason,
  }));
  if (result.length) {
    const ids = result.map((item) => item.id);
    const last = lastShownSet(s);
    const same =
      last &&
      last.ids.length === ids.length &&
      last.ids.every((id, i) => id === ids[i]);
    if (!(same && nowMs - last.at < DEMO_DEDUP_MS)) {
      s.actions.push({
        id: uid("act"),
        itemId: null,
        type: "recommendation_shown",
        value: {
          itemIds: ids,
          items: result.map((item) => ({
            id: item.id,
            reason: item.reason || "",
            score: item.recommendationScore,
          })),
        },
        createdAt: nowISO(),
      });
    }
  }
  return result;
}

// История рекомендаций демо-режима: зеркало history.rs — только реальные
// события, причины из записанного показа, срок хранения из настроек.
function demoRecommendationHistory(s, limit = 200) {
  const titles = new Map(s.items.map((i) => [i.id, i.title]));
  const days = Number(s.preferences?.recommendationHistoryDays ?? 90);
  const cutoff = days > 0 ? Date.now() - days * 24 * 60 * 60 * 1000 : null;
  const actions = [...s.actions].sort((a, b) =>
    String(b.createdAt || "").localeCompare(String(a.createdAt || "")),
  );
  const entries = [];
  for (const a of actions) {
    const at = new Date(a.createdAt || 0).getTime();
    const isRecEvent =
      a.type === "recommendation_shown" ||
      a.type === "recommendations_refreshed";
    if (isRecEvent && cutoff !== null && at < cutoff) continue;
    if (a.type === "recommendation_shown") {
      const ids = a.value?.itemIds || [];
      const details = new Map((a.value?.items || []).map((d) => [d.id, d]));
      for (const id of ids) {
        if (!titles.has(id)) continue;
        const d = details.get(id);
        entries.push({
          id: `${a.id}:${id}`,
          kind: "shown",
          at: a.createdAt,
          itemId: id,
          itemTitle: titles.get(id),
          reason: d?.reason || null,
          score: d?.score ?? null,
        });
      }
    } else if (a.type === "recommendations_refreshed") {
      entries.push({
        id: a.id,
        kind: "refreshed",
        at: a.createdAt,
        itemId: null,
        itemTitle: null,
        reason: null,
        score: null,
      });
    } else if (["chosen", "skipped", "started", "completed"].includes(a.type)) {
      if (!a.itemId || !titles.has(a.itemId)) continue;
      entries.push({
        id: a.id,
        kind: a.type,
        at: a.createdAt,
        itemId: a.itemId,
        itemTitle: titles.get(a.itemId),
        reason: null,
        score: null,
      });
    }
    if (entries.length >= limit) break;
  }
  return entries.slice(0, limit);
}

function pushDemoAction(s, itemId, type, value = null) {
  if (type === "refresh_recommendations") type = "recommendations_refreshed";
  const dup = s.actions.find(
    (a) =>
      a.itemId === itemId &&
      a.type === type &&
      JSON.stringify(a.value) === JSON.stringify(value) &&
      Date.now() - new Date(a.createdAt).getTime() < DEMO_DEDUP_MS,
  );
  if (dup) return;
  s.actions.push({ id: uid("act"), itemId, type, value, createdAt: nowISO() });
}

async function invoke(command, args = {}) {
  const tauriInvoke = window.__TAURI__?.core?.invoke;
  if (typeof tauriInvoke !== "function") return null;
  return tauriInvoke(command, args);
}

// Tauri 2 возвращает ошибки команд как объект {message, code} — показываем понятный текст.
export function errorMessage(err, fallback = "Не удалось выполнить действие") {
  if (!err) return fallback;
  if (typeof err === "string") return err;
  if (err.message) return err.message;
  return fallback;
}

// Разбор вставленной ссылки на произведение (жалоба №6: «нужно
// возможность вставить ссылку и чтобы понял, что это за произведение»).
// В Tauri-режиме ссылка уходит в backend целиком: точные запросы по ID
// работают для IMDb/Steam/MyAnimeList/TMDB/Open Library, а любая другая
// ссылка открывается самим Rust-бэкендом — из HTML достаются Open Graph,
// JSON-LD и <title>, затем по названию ищутся кандидаты (см. urlmeta.rs).
// В браузерном preview карточку известных каталогов достаём сами через
// публичные CORS-API; произвольные сайты из preview не открываются —
// это честное ограничение, а не демо-заглушка.
export function parseCatalogLink(raw) {
  const text = String(raw || "").trim();
  if (
    !/(themoviedb\.org|myanimelist\.net|imdb\.com|steampowered\.com|openlibrary\.org)/i.test(
      text,
    )
  )
    return /^(https?:\/\/|www\.|[a-z][a-z0-9+.-]*:\/\/)/i.test(text)
      ? { kind: "unsupported", id: null, url: text }
      : null;
  let match;
  if ((match = /themoviedb\.org\/(movie|tv)\/(\d+)/i.exec(text)))
    return { kind: "tmdb", id: match[2], url: text };
  if ((match = /myanimelist\.net\/(anime|manga)\/(\d+)/i.exec(text)))
    return { kind: "mal", type: match[1], id: match[2], url: text };
  if ((match = /imdb\.com\/title\/(tt\d{5,})/i.exec(text)))
    return { kind: "imdb", id: match[1], url: text };
  if ((match = /steampowered\.com\/app\/(\d+)/i.exec(text)))
    return { kind: "steam", id: match[1], url: text };
  if ((match = /openlibrary\.org\/(works\/OL\d+[A-Z])/i.exec(text)))
    return { kind: "openlibrary", id: match[1], url: text };
  return { kind: "unknown", id: null, url: text };
}

async function fetchJson(url) {
  // Жёсткий таймаут: недоступный источник не должен подвешивать поиск.
  const controller = new AbortController();
  const abortTimer = setTimeout(() => controller.abort(), 15000);
  try {
    const response = await fetch(url, {
      headers: { Accept: "application/json" },
      signal: controller.signal,
    });
    if (!response.ok)
      throw new Error(`Источник ответил ошибкой ${response.status}`);
    return await response.json();
  } finally {
    clearTimeout(abortTimer);
  }
}

// Точная карточка по ссылке (только для браузерного preview).
async function resolveDemoLink(link) {
  if (link.kind === "unsupported")
    throw new Error(
      "Импорт произвольных ссылок работает в приложении KnigaY — там страницу скачивает Rust-бэкенд с проверкой адресов. В браузерном preview доступны ссылки IMDb, TMDB, Steam, MyAnimeList и Open Library, либо поиск по названию.",
    );
  if (link.kind === "imdb") {
    // Спрашиваем оба типа: Cinemeta иногда отзывается на ID сериала
    // фантомной карточкой фильма, а на ID фильма — пустым meta.
    // Настоящий сериал всегда с непустым списком эпизодов.
    let movie = null;
    let series = null;
    for (const kind of ["movie", "series"]) {
      try {
        const body = await fetchJson(
          `https://v3-cinemeta.strem.io/meta/${kind}/${link.id}.json`,
        );
        const meta = body.meta;
        if (!meta?.name) continue;
        const item = {
          title: meta.name,
          originalTitle: null,
          type: kind,
          year: Number(String(meta.year || "").slice(0, 4)) || null,
          genres: meta.genres || [],
          runtime: meta.runtime ? Number(meta.runtime) || null : null,
          description: meta.description || null,
          cover: meta.poster || null,
          provider: "cinemeta",
          providerId: link.id,
          sourceUrl: `https://www.imdb.com/title/${link.id}/`,
        };
        if (kind === "movie") movie = item;
        else series = { item, episodes: (meta.videos || []).length > 0 };
      } catch {
        // пробуем следующий тип
      }
    }
    if (series?.episodes) return [series.item];
    if (movie) return [movie];
    if (series) return [series.item];
    throw new Error(
      "IMDb не ответил по этой ссылке — проверь её или найди по названию",
    );
  }
  if (link.kind === "mal") {
    let body;
    try {
      body = await fetchJson(
        `https://api.jikan.moe/v4/${link.type}/${link.id}`,
      );
    } catch {
      throw new Error(
        "MyAnimeList не ответил по этой ссылке — проверь её или найди по названию",
      );
    }
    const data = body.data;
    if (!data?.title) throw new Error("MyAnimeList не знает эту ссылку");
    const runtimeMatch = /\d+/.exec(data.duration || "");
    return [
      {
        title: data.title,
        originalTitle: data.title_japanese || null,
        type: link.type,
        year: data.year || null,
        genres: (data.genres || []).map((g) => g.name).slice(0, 4),
        runtime: runtimeMatch ? Number(runtimeMatch[0]) : null,
        totalEpisodes: data.episodes || null,
        totalChapters: data.chapters || null,
        seasons: data.seasons || null,
        description: data.synopsis || null,
        cover:
          data.images?.jpg?.large_image_url ||
          data.images?.jpg?.image_url ||
          null,
        provider: "jikan",
        providerId: String(link.id),
        sourceUrl: link.url,
      },
    ];
  }
  if (link.kind === "openlibrary") {
    let body;
    try {
      body = await fetchJson(`https://openlibrary.org/${link.id}.json`);
    } catch {
      throw new Error(
        "Open Library не ответил по этой ссылке — проверь её или найди по названию",
      );
    }
    if (!body?.title) throw new Error("Open Library не знает эту ссылку");
    const coverId = Array.isArray(body.covers) ? body.covers[0] : null;
    return [
      {
        title: body.title,
        originalTitle: null,
        type: "book",
        year: body.first_publish_date
          ? Number(body.first_publish_date.slice(0, 4)) || null
          : null,
        genres: [],
        description:
          typeof body.description === "string" ? body.description : null,
        cover: coverId
          ? `https://covers.openlibrary.org/b/id/${coverId}-L.jpg`
          : null,
        provider: "openlibrary",
        providerId: link.id,
        sourceUrl: link.url,
      },
    ];
  }
  if (link.kind === "steam")
    throw new Error(
      "Ссылки Steam открываются в приложении KnigaY — браузерный preview к API Steam доступа не имеет. Вставь ссылку в окне приложения.",
    );
  if (link.kind === "tmdb")
    throw new Error(
      "TMDB отдаёт карточку по ID только с API-ключом. Скопируй IMDb-ссылку этого произведения или найди его по названию.",
    );
  throw new Error("Ссылку не удалось распознать — поищи по названию");
}

function eventPayloadFromInput(event) {
  const start = parseDateOnly(event.startDate);
  if (!start) throw new Error("Дата начала должна быть ГГГГ-ММ-ДД");
  const days = Number(event.days);
  if (!Number.isInteger(days) || days < 1 || days > 62)
    throw new Error("Длина календаря — от 1 до 62 дней");
  const name = String(event.name || "").trim();
  if (!name || [...name].length > 80)
    throw new Error("Название события обязательно (до 80 символов)");
  const tags = normalizeTags(event.tags || []);
  const genres = normalizeTags(event.genres || []);
  const keywords = normalizeTags(event.keywords || []);
  if (!tags.length && !genres.length && !keywords.length)
    throw new Error(
      "У события должен быть хотя бы один тег, жанр или ключевое слово",
    );
  const itemTypes = (event.itemTypes || []).filter((t) =>
    ["movie", "series", "anime", "manga", "book", "video", "game"].includes(t),
  );
  return {
    name,
    description: String(event.description || "").trim(),
    startDate: isoDate(start),
    endDate: isoDate(addDays(start, days - 1)),
    days,
    annual: Boolean(event.annual),
    priority: Number(event.priority) || 60,
    tags,
    genres,
    keywords,
    itemTypes,
  };
}

export const api = {
  isTauri() {
    return typeof window.__TAURI__?.core?.invoke === "function";
  },

  // Локальная обложка (абсолютный путь из SQLite) → asset URL Tauri.
  coverUrl(path) {
    if (!path) return PLACEHOLDER;
    const raw = String(path).trim();
    if (!raw) return PLACEHOLDER;
    if (/^(https?:|data:|blob:|assets\/)/i.test(raw)) return raw;
    const convert = window.__TAURI__?.core?.convertFileSrc;
    if (typeof convert === "function") {
      try {
        return convert(raw);
      } catch (e) {
        console.warn("convertFileSrc не сработал", e);
      }
    }
    return raw;
  },

  async bootstrap() {
    if (this.isTauri()) return await invoke("get_bootstrap");
    const s = getDemoState();
    const activeEvents = activeEventCalendars(s, todayDate()).map(
      (calendar) => ({
        eventId: calendar.eventId,
        name: calendar.eventName,
        description: calendar.description,
        startDate: calendar.startDate,
        endDate: calendar.endDate,
        days: calendar.days.length,
        todaySlot: calendar.todaySlot,
        priority: calendar.priority,
      }),
    );
    const live = s.items.filter((x) => !x.deletedAt);
    return {
      items: deepCopy(live),
      preferences: deepCopy(s.preferences),
      stats: statsOf(live),
      seasonal: seasonalCalendar(s),
      activeEvents,
      userEvents: s.userEvents.map((event) => deepCopy(event)),
      isDemo: true,
    };
  },

  async listItems(filters = {}) {
    if (this.isTauri())
      return await invoke("list_items", {
        filters: {
          itemType: filters.type || filters.itemType || "all",
          status: filters.status || "all",
          query: filters.query || null,
        },
      });
    let items = getDemoState().items.filter((x) => !x.deletedAt);
    const type = filters.type || filters.itemType;
    if (type && type !== "all") items = items.filter((x) => x.type === type);
    if (filters.status && filters.status !== "all")
      items = items.filter((x) => x.status === filters.status);
    if (filters.query) {
      const q = filters.query.toLocaleLowerCase("ru");
      items = items.filter((x) =>
        (
          x.title +
          " " +
          (x.originalTitle || "") +
          " " +
          (x.genres || []).join(" ")
        )
          .toLocaleLowerCase("ru")
          .includes(q),
      );
    }
    return deepCopy(items);
  },

  async createItem(payload) {
    if (this.isTauri()) return await invoke("create_item", { payload });
    return updateDemo((s) => {
      const tags = normalizeTags(payload.tags || []);
      const item = {
        ...payload,
        id: uid(),
        addedAt: nowISO(),
        status: payload.status || "want",
        priority: payload.priority ?? 2,
        rating: null,
        progress: payload.progress || null,
        tags,
      };
      s.items.unshift(item);
      return deepCopy(item);
    });
  },

  async updateItem(id, payload) {
    if (this.isTauri()) return await invoke("update_item", { id, payload });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      const patch = { ...payload };
      if (patch.tags !== undefined)
        patch.tags = normalizeTags(patch.tags || []);
      Object.assign(item, patch);
      item.updatedAt = nowISO();
      return deepCopy(item);
    });
  },

  // ---- Транзакционные операции: один вызов = данные + история (PROMPT §1) ----
  async rateItem(id, rating, note = "") {
    if (this.isTauri()) return await invoke("rate_item", { id, rating, note });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      item.rating = rating;
      item.ratingNote = note;
      item.updatedAt = nowISO();
      pushDemoAction(s, id, "rated", { rating, note });
      return deepCopy(item);
    });
  },
  async chooseItem(id, extra = {}) {
    if (this.isTauri()) return await invoke("choose_item", { id, extra });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      const wasStarted = item.status === "in_progress";
      item.status = "in_progress";
      Object.assign(item, extra);
      item.updatedAt = nowISO();
      pushDemoAction(s, id, "chosen");
      if (!wasStarted) pushDemoAction(s, id, "started", { via: "choose" });
      return deepCopy(item);
    });
  },
  async startItem(id, extra = {}) {
    if (this.isTauri()) return await invoke("start_item", { id, extra });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      item.status = "in_progress";
      Object.assign(item, extra);
      item.updatedAt = nowISO();
      pushDemoAction(s, id, "started", { status: "in_progress" });
      return deepCopy(item);
    });
  },
  async completeItem(id) {
    if (this.isTauri()) return await invoke("complete_item", { id });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      item.status = "completed";
      item.completedAt = nowISO();
      item.updatedAt = item.completedAt;
      pushDemoAction(s, id, "completed", { status: "completed" });
      return deepCopy(item);
    });
  },
  async skipItem(id) {
    if (this.isTauri()) return await invoke("skip_item", { id });
    return updateDemo((s) => {
      pushDemoAction(s, id, "skipped");
      return deepCopy(demoItem(s, id));
    });
  },
  async snoozeItem(id, extra = {}) {
    if (this.isTauri()) return await invoke("snooze_item", { id, extra });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      const until =
        extra.snoozedUntil || new Date(Date.now() + 14 * DAY_MS).toISOString();
      item.status = "deferred";
      item.snoozedUntil = until;
      item.updatedAt = nowISO();
      pushDemoAction(s, id, "snoozed", { until });
      return deepCopy(item);
    });
  },
  // Раздел «Продолжить» (Этап B): незавершённое со сводкой и датами.
  async getContinueItems() {
    if (this.isTauri()) return await invoke("get_continue_items");
    const s = getDemoState();
    const live = s.items.filter((x) => !x.deletedAt);
    const worthy = live.filter((item) => {
      if (["completed", "dropped", "deferred"].includes(item.status)) return false;
      if (item.type === "game") {
        if (["in_progress", "paused"].includes(item.status)) return true;
        return ["playing", "on_hold"].includes(item.progress?.playStatus || "");
      }
      return ["in_progress", "paused"].includes(item.status);
    });
    const entries = worthy.map((item) => ({
      item: deepCopy(item),
      progressPercent: continuePercent(item),
      progressSummary: continueSummary(item),
      lastInteractionAt:
        item.lastInteractionAt || item.updatedAt || item.addedAt,
    }));
    entries.sort((a, b) =>
      (b.lastInteractionAt || "").localeCompare(a.lastInteractionAt || ""),
    );
    return entries;
  },
  async getProgressHistory(id) {
    if (this.isTauri()) return await invoke("get_progress_history", { id });
    const s = getDemoState();
    return s.actions
      .filter((a) => a.itemId === id && a.type === "progress_updated")
      .sort((a, b) => b.createdAt.localeCompare(a.createdAt))
      .map((a) => ({
        from: null,
        to: a.value || null,
        changedAt: a.createdAt,
      }));
  },
  async updateProgress(id, progress) {
    if (this.isTauri())
      return await invoke("update_progress", { id, progress });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      const merged = { ...(item.progress || {}) };
      for (const [key, value] of Object.entries(progress)) {
        if (value === null || value === undefined) delete merged[key];
        else merged[key] = value;
      }
      item.progress = merged;
      item.updatedAt = nowISO();
      item.lastInteractionAt = nowISO();
      pushDemoAction(s, id, "progress_updated", progress);
      return deepCopy(item);
    });
  },
  async setStatus(id, status, extra = {}) {
    if (this.isTauri())
      return await invoke("set_item_status", { id, status, extra });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      item.status = status;
      Object.assign(item, extra);
      item.updatedAt = nowISO();
      return deepCopy(item);
    });
  },
  async recordAction(itemId, type, value = null) {
    if (this.isTauri())
      return await invoke("record_action", { itemId, actionType: type, value });
    return updateDemo((s) => {
      pushDemoAction(s, itemId, type, value);
      return true;
    });
  },

  async getRecommendations(context = {}, requestId = null) {
    if (this.isTauri())
      return await invoke("get_recommendations", { context, requestId });
    return updateDemo((s) => demoRecommendations(s, context));
  },

  async getRecommendationHistory(limit = 200) {
    if (this.isTauri())
      return await invoke("get_recommendation_history", { limit });
    return demoRecommendationHistory(getDemoState(), limit);
  },

  async clearRecommendationHistory() {
    if (this.isTauri()) return await invoke("clear_recommendation_history");
    return updateDemo((s) => {
      const before = s.actions.length;
      s.actions = s.actions.filter(
        (a) =>
          a.type !== "recommendation_shown" &&
          a.type !== "recommendations_refreshed",
      );
      return before - s.actions.length;
    });
  },

  // requestSeq — источник монотонных ID запросов каталога: frontend
  // игнорирует события и результаты «чужих» (устаревших) запросов.
  _catalogRequestSeq: 0,

  nextCatalogRequestId() {
    this._catalogRequestSeq = (this._catalogRequestSeq || 0) + 1;
    return this._catalogRequestSeq;
  },

  // Подписка на потоковые события поиска (Tauri 2 events). onProgress
  // вызывается по мере готовности источников, onDone — по завершении.
  // Ничего не делает вне Tauri (браузерный demo работает без событий).
  listenCatalogEvents(onProgress, onDone) {
    const events = window.__TAURI__?.event;
    if (!events?.listen) return () => {};
    const unsubs = [];
    unsubs.push(
      events.listen("catalog:progress", (event) => onProgress(event.payload)),
    );
    unsubs.push(
      events.listen("catalog:done", (event) => onDone(event.payload)),
    );
    return () => unsubs.forEach((u) => u?.());
  },

  async searchCatalog(query, type = "all", requestId = null) {
    if (this.isTauri())
      return await invoke("search_catalog", {
        query,
        itemType: type,
        requestId,
      });
    const q = String(query).trim();
    // Вставленная ссылка: точная карточка вместо текстового поиска.
    const link = parseCatalogLink(q);
    if (link) return resolveDemoLink(link);
    if (!q) throw new Error("Пустой поисковый запрос");
    return catalogSamples
      .filter(
        (x) =>
          (type === "all" || x.type === type) &&
          (x.title + " " + x.originalTitle)
            .toLocaleLowerCase("ru")
            .includes(q.toLocaleLowerCase("ru")),
      )
      .map((x) => deepCopy(x));
  },

  // Пере-получение обложки записи с внешним ID провайдера (кнопка
  // «Обновить обложку» в деталях и авторемонт в профиле): backend
  // перезапрашивает карточку источника и качает обложку в локальный кеш.
  // Возвращает { item, refreshed }: refreshed — картинка реально скачана
  // (путь кеша детерминирован по URL и мог не измениться).
  async refetchItemCover(id) {
    if (this.isTauri()) return await invoke("refetch_item_cover", { id });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      // В demo перекачать картинку нечем — честно возвращаем неудачу.
      return { item: deepCopy(item), refreshed: false };
    });
  },

  async createItemFromCatalog(found, overrides = null) {
    if (this.isTauri())
      return await invoke("create_item_from_catalog", { found, overrides });
    return updateDemo((s) => {
      const payload = {
        title: found.title,
        originalTitle: found.originalTitle || null,
        type: found.type,
        year: found.year || null,
        description: found.description || null,
        cover: found.cover || PLACEHOLDER,
        genres: [...(found.genres || [])],
        runtime: found.runtime || null,
        pages: found.pages || null,
        totalChapters: found.totalChapters || null,
        totalEpisodes: found.totalEpisodes || null,
        seasons: found.seasons || null,
        sourceUrl: found.sourceUrl || null,
        externalProvider: found.provider || null,
        externalId: found.providerId || null,
        id: uid(),
        status: "want",
        priority: 2,
        rating: null,
        progress: null,
        tags: [],
        addedAt: nowISO(),
      };
      if (overrides && typeof overrides === "object") {
        for (const [key, value] of Object.entries(overrides)) {
          if (value !== undefined) payload[key] = value;
        }
      }
      payload.tags = normalizeTags(payload.tags || []);
      payload.genres = Array.isArray(payload.genres) ? payload.genres : [];
      s.items.unshift(payload);
      return deepCopy(payload);
    });
  },

  // ---- Событийные календари (PROMPT §3) ----
  async getSeasonalCalendar() {
    if (this.isTauri()) return await invoke("get_seasonal_calendar");
    const s = getDemoState();
    return seasonalCalendar(s);
  },

  async getEventCalendar(eventId) {
    if (this.isTauri()) return await invoke("get_event_calendar", { eventId });
    const s = getDemoState();
    const today = todayDate();
    const builtin = BUILTIN_EVENTS.find((def) => def.id === eventId);
    if (builtin) {
      const active = resolveAnnual(builtin, today);
      if (!active) throw new Error("Событие сейчас не активно");
      return buildCalendar(
        s,
        { ...builtin, annual: true },
        active.start,
        active.slot,
        today,
      );
    }
    const event = s.userEvents.find((ev) => ev.id === eventId);
    if (!event) throw new Error("Событие не найдено");
    const active = userEventActive(event, today);
    if (!active) throw new Error("Событие сейчас не активно");
    const def = eventDefinition(event);
    def.annual = Boolean(event.annual);
    return buildCalendar(s, def, active.start, active.slot, today);
  },

  async getActiveEvents() {
    if (this.isTauri()) return await invoke("get_active_events");
    const s = getDemoState();
    return activeEventCalendars(s, todayDate()).map((calendar) => ({
      eventId: calendar.eventId,
      name: calendar.eventName,
      description: calendar.description,
      startDate: calendar.startDate,
      endDate: calendar.endDate,
      days: calendar.days.length,
      todaySlot: calendar.todaySlot,
      priority: calendar.priority,
    }));
  },

  async openEventDay(eventId, slot) {
    if (this.isTauri())
      return await invoke("open_event_day", { eventId, slot });
    return updateDemo((s) => {
      const today = todayDate();
      const builtin = BUILTIN_EVENTS.find((def) => def.id === eventId);
      let calendar;
      if (builtin) {
        const active = resolveAnnual(builtin, today);
        if (!active) throw new Error("Событие сейчас не активно");
        calendar = buildCalendar(
          s,
          { ...builtin, annual: true },
          active.start,
          active.slot,
          today,
        );
      } else {
        const event = s.userEvents.find((ev) => ev.id === eventId);
        if (!event) throw new Error("Событие не найдено");
        const active = userEventActive(event, today);
        if (!active) throw new Error("Событие сейчас не активно");
        const def = eventDefinition(event);
        def.annual = Boolean(event.annual);
        calendar = buildCalendar(s, def, active.start, active.slot, today);
      }
      if (!calendar.active || slot < 0 || slot >= calendar.days.length)
        throw new Error("День вне диапазона события");
      if (slot > calendar.todaySlot)
        throw new Error("Этот день ещё закрыт — откроется позже");
      const entry = s.eventEntries[calendar.periodKey]?.[slot];
      if (!entry)
        throw new Error("Нет подходящих произведений для этого события");
      if (!entry.openedAt) entry.openedAt = nowISO();
      const item = s.items.find((x) => x.id === entry.itemId);
      if (!item) throw new Error("Произведение не найдено");
      return deepCopy(item);
    });
  },

  async listUserEvents() {
    if (this.isTauri()) return await invoke("list_user_events");
    const s = getDemoState();
    return s.userEvents
      .slice()
      .sort(
        (a, b) =>
          (b.priority || 0) - (a.priority || 0) ||
          String(a.startDate).localeCompare(String(b.startDate)),
      )
      .map((ev) => deepCopy(ev));
  },

  async createUserEvent(event) {
    if (this.isTauri())
      return await invoke("create_user_event", { payload: event });
    return updateDemo((s) => {
      const payload = eventPayloadFromInput(event);
      const id = uid("uev");
      s.userEvents.push({ id, ...payload, createdAt: nowISO() });
      return id;
    });
  },

  async updateUserEvent(id, event) {
    if (this.isTauri())
      return await invoke("update_user_event", { id, payload: event });
    return updateDemo((s) => {
      const existing = s.userEvents.find((ev) => ev.id === id);
      if (!existing) throw new Error("Событие не найдено");
      const payload = eventPayloadFromInput(event);
      const oldStart = parseDateOnly(existing.startDate);
      const oldKey =
        existing.annual && oldStart
          ? `${id}-${todayDate().getUTCFullYear()}`
          : `${id}-${existing.startDate}`;
      const newStart = parseDateOnly(payload.startDate);
      const newKey =
        payload.annual && newStart
          ? `${id}-${todayDate().getUTCFullYear()}`
          : `${id}-${payload.startDate}`;
      if (oldKey !== newKey) {
        const entries = s.eventEntries[oldKey] || {};
        delete s.eventEntries[newKey];
        s.eventEntries[newKey] = entries;
        delete s.eventEntries[oldKey];
      }
      for (const [slot, entry] of Object.entries(
        s.eventEntries[newKey] || {},
      )) {
        if (Number(slot) >= payload.days) delete s.eventEntries[newKey][slot];
      }
      Object.assign(existing, payload, { updatedAt: nowISO() });
      return deepCopy(existing);
    });
  },

  async deleteUserEvent(id) {
    if (this.isTauri()) return await invoke("delete_user_event", { id });
    return updateDemo((s) => {
      s.userEvents = s.userEvents.filter((ev) => ev.id !== id);
      for (const key of Object.keys(s.eventEntries)) {
        if (key.startsWith(id + "-")) delete s.eventEntries[key];
      }
      return true;
    });
  },

  // ---- Пользовательские теги ----
  async listTags() {
    if (this.isTauri()) return await invoke("list_tags");
    const s = getDemoState();
    const map = new Map();
    for (const item of s.items) {
      const seen = new Set();
      for (const raw of item.tags || []) {
        const tag = String(raw).trim();
        if (!tag) continue;
        const key = tag.toLocaleLowerCase("ru");
        if (seen.has(key)) continue;
        seen.add(key);
        if (!map.has(key)) map.set(key, { name: tag, count: 0 });
        map.get(key).count++;
      }
    }
    return [...map.values()].sort((a, b) => a.name.localeCompare(b.name, "ru"));
  },

  async renameTag(oldName, newName) {
    if (this.isTauri())
      return await invoke("rename_tag", { old: oldName, new: newName });
    return updateDemo((s) => {
      const old = String(oldName || "").trim();
      const next = String(newName || "").trim();
      if (!old) throw new Error("Старый тег не указан");
      if (!next) throw new Error("Новый тег не может быть пустым");
      if ([...next].length > 40) throw new Error("Тег длиннее 40 символов");
      if (old.toLocaleLowerCase("ru") === next.toLocaleLowerCase("ru"))
        return 0;
      let changed = 0;
      for (const item of s.items) {
        if (
          !(item.tags || []).some(
            (tag) =>
              tag.toLocaleLowerCase("ru") === old.toLocaleLowerCase("ru"),
          )
        )
          continue;
        item.tags = normalizeTags(
          item.tags.map((tag) =>
            tag.toLocaleLowerCase("ru") === old.toLocaleLowerCase("ru")
              ? next
              : tag,
          ),
        );
        item.updatedAt = nowISO();
        changed++;
      }
      return changed;
    });
  },

  async deleteTag(tagName) {
    if (this.isTauri()) return await invoke("delete_tag", { tag: tagName });
    return updateDemo((s) => {
      const target = String(tagName || "").trim();
      if (!target) throw new Error("Тег не указан");
      let changed = 0;
      for (const item of s.items) {
        const before = (item.tags || []).length;
        item.tags = normalizeTags(
          (item.tags || []).filter(
            (tag) =>
              tag.toLocaleLowerCase("ru") !== target.toLocaleLowerCase("ru"),
          ),
        );
        if (item.tags.length !== before) {
          item.updatedAt = nowISO();
          changed++;
        }
      }
      return changed;
    });
  },

  // ---- Коллекции (v1.1) ----
  async listCollections() {
    if (this.isTauri()) return await invoke("list_collections");
    const s = getDemoState();
    return s.collections
      .slice()
      .sort((a, b) => (a.position || 0) - (b.position || 0))
      .map((c) => ({ ...deepCopy(c), itemCount: (c.itemIds || []).length }));
  },

  async getCollection(id) {
    if (this.isTauri()) return await invoke("get_collection", { id });
    const s = getDemoState();
    const col = s.collections.find((c) => c.id === id);
    if (!col) throw new Error("Коллекция не найдена");
    const items = (col.itemIds || [])
      .map((itemId) => s.items.find((x) => x.id === itemId))
      .filter(Boolean)
      .filter((x) => !x.deletedAt);
    return {
      collection: { ...deepCopy(col), itemCount: items.length },
      items: deepCopy(items),
    };
  },

  async createCollection(payload) {
    if (this.isTauri()) return await invoke("create_collection", { payload });
    return updateDemo((s) => {
      const name = String(payload.name || "").trim();
      if (!name) throw new Error("Название коллекции не может быть пустым");
      if (name.length > 80)
        throw new Error("Название коллекции длиннее 80 символов");
      if (
        s.collections.some(
          (c) =>
            c.name.toLocaleLowerCase("ru") === name.toLocaleLowerCase("ru"),
        )
      )
        throw new Error(`Коллекция «${name}» уже существует`);
      const created = {
        id: uid("col"),
        name,
        description: payload.description || null,
        cover: payload.cover || null,
        position: (s.collections.length || 0) + 1,
        itemIds: [],
        createdAt: nowISO(),
        updatedAt: nowISO(),
      };
      s.collections.push(created);
      return { ...deepCopy(created), itemCount: 0 };
    });
  },

  async updateCollection(id, payload) {
    if (this.isTauri())
      return await invoke("update_collection", { id, payload });
    return updateDemo((s) => {
      const col = s.collections.find((c) => c.id === id);
      if (!col) throw new Error("Коллекция не найдена");
      const name = String(payload.name || "").trim();
      if (!name) throw new Error("Название коллекции не может быть пустым");
      if (
        s.collections.some(
          (c) =>
            c.id !== id &&
            c.name.toLocaleLowerCase("ru") === name.toLocaleLowerCase("ru"),
        )
      )
        throw new Error(`Коллекция «${name}» уже существует`);
      Object.assign(col, {
        name,
        description: payload.description ?? col.description,
        cover: payload.cover ?? col.cover,
        updatedAt: nowISO(),
      });
      return true;
    });
  },

  async deleteCollection(id) {
    if (this.isTauri()) return await invoke("delete_collection", { id });
    return updateDemo((s) => {
      s.collections = s.collections.filter((c) => c.id !== id);
      return true;
    });
  },

  async addItemToCollection(collectionId, itemId) {
    if (this.isTauri())
      return await invoke("add_item_to_collection", {
        collectionId,
        itemId,
      });
    return updateDemo((s) => {
      const col = s.collections.find((c) => c.id === collectionId);
      if (!col) throw new Error("Коллекция не найдена");
      const item = demoItem(s, itemId);
      if ((col.itemIds || []).includes(item.id))
        throw new Error("Произведение уже в коллекции");
      col.itemIds = [...(col.itemIds || []), item.id];
      col.updatedAt = nowISO();
      return true;
    });
  },

  async removeItemFromCollection(collectionId, itemId) {
    if (this.isTauri())
      return await invoke("remove_item_from_collection", {
        collectionId,
        itemId,
      });
    return updateDemo((s) => {
      const col = s.collections.find((c) => c.id === collectionId);
      if (!col) throw new Error("Коллекция не найдена");
      if (!(col.itemIds || []).includes(itemId))
        throw new Error("Произведения нет в коллекции");
      col.itemIds = col.itemIds.filter((x) => x !== itemId);
      col.updatedAt = nowISO();
      return true;
    });
  },

  // ---- Undo удаления (v1.1) ----
  async restoreItem(id) {
    if (this.isTauri()) return await invoke("restore_item", { id });
    return updateDemo((s) => {
      const item = s.items.find((x) => x.id === id);
      if (!item || !item.deletedAt) throw new Error("Произведение не найдено");
      delete item.deletedAt;
      item.updatedAt = nowISO();
      return deepCopy(item);
    });
  },

  async deleteItem(id) {
    if (this.isTauri()) return await invoke("delete_item", { id });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      // Мягкое удаление в демо: запись помечается и уходит из выдач,
      // но остаётся в состоянии — restore возвращает её на полку.
      item.deletedAt = nowISO();
      item.updatedAt = nowISO();
      return true;
    });
  },

  // ---- Этап C: обратная связь рекомендациям ----
  async setItemFeedback(id, feedback) {
    if (this.isTauri())
      return await invoke("set_item_feedback", { id, feedback });
    return updateDemo((s) => {
      const item = demoItem(s, id);
      pushDemoAction(
        s,
        id,
        feedback === "want_later" ? "want_later" : feedback,
        null,
      );
      if (feedback === "dislike_similar") {
        const prefs = { ...s.preferences };
        const disliked = [...(prefs.dislikedGenres || [])];
        for (const genre of item.genres || []) {
          if (!disliked.some((g) => g.toLowerCase() === genre.toLowerCase()))
            disliked.push(genre);
        }
        prefs.dislikedGenres = disliked;
        s.preferences = prefs;
      }
      return deepCopy(item);
    });
  },
  async unhideItem(id) {
    if (this.isTauri()) return await invoke("unhide_item", { id });
    return updateDemo((s) => {
      s.actions = s.actions.filter(
        (a) => !(a.itemId === id && a.type === "hidden"),
      );
      return null;
    });
  },
  async getHiddenItems() {
    if (this.isTauri()) return await invoke("get_hidden_items");
    const s = getDemoState();
    return s.actions.filter((a) => a.type === "hidden").map((a) => a.itemId);
  },
  async updateWeights(payload) {
    return this.updatePreferences({ recommendationWeights: payload });
  },

  // ---- Этап D: планировщик ----
  async generatePlan(input) {
    if (this.isTauri())
      return await invoke("generate_plan", {
        input: {
          timeMinutes: input.timeMinutes ?? input.time_minutes ?? 120,
          date: input.date || "",
          mood: input.mood || null,
          types: input.types || [],
          count: input.count ?? 3,
        },
      });
    // Demo: простой подбор по времени с уважением бюджета.
    const s = getDemoState();
    const live = s.items.filter((x) => !x.deletedAt);
    const wanted = input.types && input.types.length ? input.types : null;
    const minutes = (item) => {
      if (item.estimatedMinutes > 0) return item.estimatedMinutes;
      if (["movie", "video", "game", "series", "anime"].includes(item.type))
        return item.runtime > 0 ? item.runtime : null;
      return null;
    };
    let used = 0;
    let unknown = 0;
    const out = [];
    for (const item of live) {
      if (out.length >= (input.count || 3)) break;
      if (wanted && !wanted.includes(item.type)) continue;
      const started = ["in_progress", "paused"].includes(item.status);
      if (!started && !["want", "deferred"].includes(item.status)) continue;
      const dur = minutes(item);
      if (dur != null) {
        if (used + dur > input.time_minutes) continue;
        used += dur;
      } else if (unknown >= 1 || used >= input.time_minutes) {
        continue;
      } else {
        unknown += 1;
      }
      out.push({
        item: deepCopy(item),
        estimatedMinutes: dur,
        durationKnown: dur != null,
        reason: started
          ? "Продолжение начатого"
          : "Подходит под твои предпочтения",
        score: started ? 25 : 10,
      });
    }
    return out;
  },
  async savePlan(title, planDate, input, entries) {
    if (this.isTauri())
      return await invoke("save_plan", {
        title,
        planDate,
        input: {
          timeMinutes: input.timeMinutes ?? input.time_minutes ?? 120,
          date: input.date || "",
          mood: input.mood || null,
          types: input.types || [],
          count: input.count ?? 3,
        },
        entries: (entries || []).map((entry) => ({
          itemId: entry.itemId ?? entry.item_id,
          status: entry.status,
          position: entry.position,
          actualMinutes: entry.actualMinutes ?? entry.actual_minutes ?? null,
        })),
      });
    const plan = {
      id: uid("plan"),
      title,
      planDate,
      timeMinutes: input.time_minutes,
      mood: input.mood || null,
      types: input.types || [],
      entries: deepCopy(entries),
      createdAt: nowISO(),
      updatedAt: nowISO(),
    };
    return updateDemo((s) => {
      s.plans.push(plan);
      return deepCopy(plan);
    });
  },
  async listPlans() {
    if (this.isTauri()) return await invoke("list_plans");
    return deepCopy(getDemoState().plans);
  },
  async getPlan(id) {
    if (this.isTauri()) return await invoke("get_plan", { id });
    return deepCopy(getDemoState().plans.find((p) => p.id === id) || null);
  },
  async updatePlan(id, entries) {
    if (this.isTauri())
      return await invoke("update_plan", {
        id,
        entries: (entries || []).map((entry) => ({
          itemId: entry.itemId ?? entry.item_id,
          status: entry.status,
          position: entry.position,
          actualMinutes: entry.actualMinutes ?? entry.actual_minutes ?? null,
        })),
      });
    return updateDemo((s) => {
      const plan = s.plans.find((p) => p.id === id);
      if (plan) {
        plan.entries = deepCopy(entries);
        plan.updatedAt = nowISO();
      }
      return deepCopy(plan || null);
    });
  },
  async deletePlan(id) {
    if (this.isTauri()) return await invoke("delete_plan", { id });
    return updateDemo((s) => {
      s.plans = s.plans.filter((p) => p.id !== id);
      return true;
    });
  },

  // ---- Этап E: франшизы ----
  async listFranchises() {
    if (this.isTauri()) return await invoke("list_franchises");
    const s = getDemoState();
    return s.franchises.map((f) => ({
      ...deepCopy(f),
      partCount: s.franchiseItems.filter((l) => l.franchiseId === f.id).length,
    }));
  },
  async getFranchise(id) {
    if (this.isTauri()) return await invoke("get_franchise", { id });
    const s = getDemoState();
    const franchise = s.franchises.find((f) => f.id === id);
    if (!franchise) return null;
    const links = s.franchiseItems
      .filter((l) => l.franchiseId === id)
      .sort((a, b) => a.position - b.position);
    const items = links
      .map((l) => s.items.find((x) => x.id === l.itemId))
      .filter(Boolean)
      .map((x) => deepCopy(x));
    return { franchise: deepCopy(franchise), items };
  },
  async createFranchise(payload) {
    if (this.isTauri()) return await invoke("create_franchise", { payload });
    const franchise = {
      id: uid("fr"),
      title: payload.title,
      description: payload.description || null,
      cover: payload.cover || null,
      orderMode: payload.orderMode || "custom",
      position: getDemoState().franchises.length,
      createdAt: nowISO(),
      updatedAt: nowISO(),
    };
    return updateDemo((s) => {
      s.franchises.push(franchise);
      return deepCopy(franchise);
    });
  },
  async updateFranchise(id, payload) {
    if (this.isTauri())
      return await invoke("update_franchise", { id, payload });
    return updateDemo((s) => {
      const f = s.franchises.find((x) => x.id === id);
      if (f) Object.assign(f, payload, { updatedAt: nowISO() });
      return null;
    });
  },
  async deleteFranchise(id) {
    if (this.isTauri()) return await invoke("delete_franchise", { id });
    return updateDemo((s) => {
      s.franchises = s.franchises.filter((f) => f.id !== id);
      s.franchiseItems = s.franchiseItems.filter((l) => l.franchiseId !== id);
      return true;
    });
  },
  async addItemToFranchise(franchiseId, itemId, officialPosition = null) {
    if (this.isTauri())
      return await invoke("add_item_to_franchise", {
        franchiseId,
        itemId,
        officialPosition,
      });
    return updateDemo((s) => {
      const links = s.franchiseItems.filter(
        (l) => l.franchiseId === franchiseId,
      );
      if (!links.some((l) => l.itemId === itemId)) {
        s.franchiseItems.push({
          franchiseId,
          itemId,
          position: links.length,
          officialPosition,
          addedAt: nowISO(),
        });
      }
      return null;
    });
  },
  async removeItemFromFranchise(franchiseId, itemId) {
    if (this.isTauri())
      return await invoke("remove_item_from_franchise", {
        franchiseId,
        itemId,
      });
    return updateDemo((s) => {
      s.franchiseItems = s.franchiseItems.filter(
        (l) => !(l.franchiseId === franchiseId && l.itemId === itemId),
      );
      return null;
    });
  },
  async reorderFranchise(franchiseId, itemIds) {
    if (this.isTauri())
      return await invoke("reorder_franchise", { franchiseId, itemIds });
    return updateDemo((s) => {
      itemIds.forEach((itemId, index) => {
        const link = s.franchiseItems.find(
          (l) => l.franchiseId === franchiseId && l.itemId === itemId,
        );
        if (link) link.position = index;
      });
      return null;
    });
  },
  async franchisesOfItem(id) {
    if (this.isTauri()) return await invoke("franchises_of_item", { id });
    const s = getDemoState();
    const ids = s.franchiseItems
      .filter((l) => l.itemId === id)
      .map((l) => l.franchiseId);
    return s.franchises
      .filter((f) => ids.includes(f.id))
      .map((f) => ({
        ...deepCopy(f),
        partCount: s.franchiseItems.filter((l) => l.franchiseId === f.id)
          .length,
      }));
  },

  // ---- Этап F: статистика ----
  async getStatsDetailed(period) {
    if (this.isTauri()) return await invoke("get_stats_detailed", { period });
    // Demo: честные агрегаты по демо-данным (только известные значения).
    const s = getDemoState();
    const live = s.items.filter((x) => !x.deletedAt);
    const completed = live.filter((x) => x.status === "completed");
    const byType = {};
    for (const item of completed)
      byType[item.type] = (byType[item.type] || 0) + 1;
    const genres = {};
    for (const item of completed)
      for (const g of item.genres || []) genres[g] = (genres[g] || 0) + 1;
    const genreDistribution = Object.entries(genres)
      .map(([genre, count]) => ({ genre, count }))
      .sort((a, b) => b.count - a.count);
    const timeByType = {};
    let movieMinutes = 0;
    for (const item of live) {
      if (
        item.type === "movie" &&
        (item.progress?.watched || item.status === "completed")
      ) {
        if (item.runtime > 0)
          movieMinutes += item.runtime * (1 + (item.progress?.replays || 0));
      }
      if (item.type === "game") {
        const hours = Number(item.progress?.hoursPlayed || 0);
        if (hours > 0) {
          timeByType.game = Math.round((timeByType.game || 0) + hours * 60);
        }
      }
    }
    if (movieMinutes > 0) timeByType.movie = movieMinutes;
    const mangaChapters = live
      .filter((x) => x.type === "manga")
      .reduce((sum, x) => Math.max(sum, Number(x.progress?.chapter || 0)), 0);
    const rated = live.filter((x) => x.rating != null);
    return {
      period: "Всё время",
      completedByType: byType,
      watchedMovies: live.filter(
        (x) =>
          x.type === "movie" &&
          (x.progress?.watched || x.status === "completed"),
      ).length,
      watchedVideos: live.filter(
        (x) =>
          x.type === "video" &&
          (x.progress?.watched || x.status === "completed"),
      ).length,
      gamesCompleted: completed.filter((x) => x.type === "game").length,
      booksFinished: byType.book || 0,
      mangaChapters,
      genreDistribution,
      ratingDynamics: [],
      timeByType,
      totalCompleted: completed.length,
      topGenre: genreDistribution[0]?.genre || null,
      topType:
        Object.entries(byType).sort((a, b) => b[1] - a[1])[0]?.[0] || null,
      averageRating: rated.length
        ? rated.reduce((sum, x) => sum + Number(x.rating), 0) / rated.length
        : null,
    };
  },

  // ---- Этап G: умные коллекции ----
  async listSmartCollections() {
    if (this.isTauri()) return await invoke("list_smart_collections");
    const s = getDemoState();
    const live = s.items.filter((x) => !x.deletedAt);
    return s.smartCollections.map((c) => ({
      ...deepCopy(c),
      itemCount: live.filter((item) => smartMatches(c.rules, item)).length,
    }));
  },
  async getSmartCollectionItems(id) {
    if (this.isTauri())
      return await invoke("get_smart_collection_items", { id });
    const s = getDemoState();
    const collection = s.smartCollections.find((c) => c.id === id);
    if (!collection) return [];
    return s.items
      .filter((x) => !x.deletedAt && smartMatches(collection.rules, x))
      .map((x) => deepCopy(x));
  },
  async createSmartCollection(payload) {
    if (this.isTauri())
      return await invoke("create_smart_collection", { payload });
    const smart = {
      id: uid("smart"),
      name: payload.name,
      description: payload.description || null,
      rules: payload.rules,
      position: getDemoState().smartCollections.length,
      createdAt: nowISO(),
      updatedAt: nowISO(),
    };
    return updateDemo((s) => {
      s.smartCollections.push(smart);
      return deepCopy(smart);
    });
  },
  async updateSmartCollection(id, payload) {
    if (this.isTauri())
      return await invoke("update_smart_collection", { id, payload });
    return updateDemo((s) => {
      const c = s.smartCollections.find((x) => x.id === id);
      if (c) Object.assign(c, payload, { updatedAt: nowISO() });
      return null;
    });
  },
  async deleteSmartCollection(id) {
    if (this.isTauri()) return await invoke("delete_smart_collection", { id });
    return updateDemo((s) => {
      s.smartCollections = s.smartCollections.filter((c) => c.id !== id);
      return true;
    });
  },

  async updatePreferences(payload) {
    if (this.isTauri()) return await invoke("update_preferences", { payload });
    return updateDemo((s) => {
      s.preferences = { ...s.preferences, ...payload };
      return deepCopy(s.preferences);
    });
  },

  async getStats() {
    if (this.isTauri()) return await invoke("get_stats");
    return statsOf(getDemoState().items);
  },

  async exportBackup() {
    if (this.isTauri()) {
      const json = await invoke("export_backup_json");
      downloadBackup(
        typeof json === "string" ? json : JSON.stringify(json, null, 2),
      );
      return true;
    }
    downloadBackup(JSON.stringify(getDemoState(), null, 2));
    return true;
  },

  async importBackup(file) {
    const jsonText = await file.text();
    if (this.isTauri()) return await invoke("import_backup_json", { jsonText });
    const data = JSON.parse(jsonText);
    if (!Array.isArray(data.items))
      throw new Error("Файл не похож на резервную копию KnigaY");
    // Копия backend-формата v3 хранит связи отдельным списком
    // collectionItems; демо-состояние — itemIds внутри коллекции.
    const links = Array.isArray(data.collectionItems)
      ? data.collectionItems
      : null;
    const collections = (
      Array.isArray(data.collections) ? data.collections : []
    ).map((c) =>
      links
        ? {
            ...c,
            itemIds: links
              .filter((l) => l.collectionId === c.id)
              .sort((a, b) => (a.position || 0) - (b.position || 0))
              .map((l) => l.itemId),
          }
        : c,
    );
    saveDemoState({
      ...data,
      collections,
      userEvents: data.userEvents || [],
      eventEntries: data.eventEntries || {},
      actions: data.actions || [],
      version: 2,
    });
    return true;
  },
};

// Этап G (demo): правила умной коллекции для demo-режима.
function smartMatches(rules, item) {
  if (!rules) return true;
  const list = (v) => (Array.isArray(v) ? v : []);
  if (
    list(rules.tags).length &&
    !(item.tags || []).some((t) =>
      list(rules.tags).some((r) => r.toLowerCase() === t.toLowerCase()),
    )
  )
    return false;
  if (
    list(rules.genres).length &&
    !(item.genres || []).some((g) =>
      list(rules.genres).some((r) => r.toLowerCase() === g.toLowerCase()),
    )
  )
    return false;
  if (list(rules.types).length && !list(rules.types).includes(item.type))
    return false;
  if (
    list(rules.statuses).length &&
    !list(rules.statuses).includes(item.status)
  )
    return false;
  if (rules.minRating != null && Number(item.rating || 0) < rules.minRating)
    return false;
  if (
    rules.unwatched &&
    (item.status === "completed" || item.progress?.watched)
  )
    return false;
  if (rules.staleDays != null) {
    const ts = item.lastInteractionAt || item.updatedAt || item.addedAt;
    const ageDays = (Date.now() - new Date(ts).getTime()) / 86400000;
    if (!(ageDays > rules.staleDays)) return false;
  }
  if (rules.minPercent != null || rules.maxPercent != null) {
    const p = smartPercent(item);
    if (p == null) return false;
    if (rules.minPercent != null && p < rules.minPercent) return false;
    if (rules.maxPercent != null && p > rules.maxPercent) return false;
  }
  return true;
}
function smartPercent(item) {
  const p = item.progress || {};
  if (item.type === "book") {
    if (typeof p.percent === "number") return p.percent;
    if (typeof p.page === "number" && item.pages > 0)
      return Math.round((p.page * 100) / item.pages);
    return null;
  }
  if (
    item.type === "manga" &&
    item.totalChapters > 0 &&
    typeof p.chapter === "number"
  )
    return Math.round((p.chapter * 100) / item.totalChapters);
  if (
    (item.type === "series" || item.type === "anime") &&
    item.totalEpisodes > 0 &&
    typeof p.episode === "number"
  )
    return Math.round((p.episode * 100) / item.totalEpisodes);
  return null;
}
// Этап B (demo): честный процент и сводка прогресса для раздела «Продолжить».
export function continuePercent(item) {
  const p = item.progress || {};
  const clamp = (v) => Math.max(0, Math.min(100, v));
  if (item.type === "book") {
    if (typeof p.percent === "number") return clamp(p.percent);
    if (typeof p.page === "number" && item.pages > 0)
      return clamp(Math.round((p.page * 100) / item.pages));
    return null;
  }
  if (item.type === "manga") {
    if (typeof p.chapter === "number" && item.totalChapters > 0)
      return clamp(Math.round((p.chapter * 100) / item.totalChapters));
    return null;
  }
  if (item.type === "series" || item.type === "anime") {
    if (typeof p.episode === "number" && item.totalEpisodes > 0)
      return clamp(Math.round((p.episode * 100) / item.totalEpisodes));
    return null;
  }
  return null;
}
export function continueSummary(item) {
  const p = item.progress || {};
  switch (item.type) {
    case "movie":
      return p.watched ? "Просмотрен" : "Не просмотрен";
    case "series": {
      const base = `Сезон ${p.season || 1} · серия ${p.episode || 1}`;
      if (typeof p.episodesWatched === "number" && item.totalEpisodes)
        return `${base} · всего серий ${p.episodesWatched}/${item.totalEpisodes}`;
      return base;
    }
    case "anime": {
      const tail = p.seasonCompleted ? " · сезон завершён" : "";
      return `Сезон ${p.season || 1} · серия ${p.episode || 1}${tail}`;
    }
    case "manga": {
      if (typeof p.chapter === "number" && typeof p.volume === "number")
        return `Том ${p.volume} · глава ${p.chapter}`;
      if (typeof p.chapter === "number") return `Глава ${p.chapter}`;
      if (typeof p.volume === "number") return `Том ${p.volume}`;
      return "Читается";
    }
    case "book": {
      if (typeof p.page === "number")
        return item.pages
          ? `Страница ${p.page} из ${item.pages}`
          : `Страница ${p.page}`;
      if (typeof p.percent === "number") return `${p.percent}% прочитано`;
      return "Читается";
    }
    case "game": {
      const label =
        {
          playing: "Проходится",
          on_hold: "Приостановлена",
          completed: "Пройдена",
          completed_100: "Пройдена на 100%",
          abandoned: "Заброшена",
          not_started: "Не начата",
        }[p.playStatus || "playing"] || "Проходится";
      return p.note ? `${label} · ${p.note}` : label;
    }
    case "video":
      return p.watched ? "Просмотрено" : "Не просмотрено";
    default:
      return "В процессе";
  }
}
function statsOf(items) {
  const total = items.length;
  const count = (status) => items.filter((x) => x.status === status).length;
  const completed = count("completed");
  const rated = items.filter(
    (x) => x.rating !== null && x.rating !== undefined,
  );
  const byType = {};
  for (const item of items) byType[item.type] = (byType[item.type] || 0) + 1;
  return {
    total,
    want: count("want"),
    inProgress: count("in_progress"),
    paused: count("paused"),
    completed,
    dropped: count("dropped"),
    deferred: count("deferred"),
    completionPercent: total ? Math.round((completed / total) * 100) : 0,
    rated: rated.length,
    averageRating: rated.length
      ? rated.reduce((sum, item) => sum + Number(item.rating), 0) / rated.length
      : null,
    byType,
  };
}
