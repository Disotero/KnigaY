import { api, errorMessage, continuePercent, continueSummary } from "./api.js";

if (api.isTauri()) document.documentElement.classList.add("tauri");

const themeKey = "knigay.theme";
const themes = { system: "Системная", dark: "Тёмная", light: "Светлая" };
function applyTheme(value) {
  const theme = Object.hasOwn(themes, value) ? value : "system";
  document.documentElement.dataset.theme = theme;
  return theme;
}
let theme = "system";
try {
  theme = applyTheme(localStorage.getItem(themeKey));
} catch {
  applyTheme(theme);
}

function localDate() {
  const date = new Date();
  const day = new Date(date.getTime() - date.getTimezoneOffset() * 60000);
  return day.toISOString().slice(0, 10);
}

const TYPE_LABELS = {
  movie: "Фильм",
  series: "Сериал",
  anime: "Аниме",
  manga: "Манга",
  book: "Книга",
  video: "Видео",
  game: "Игра",
};
// Человекочитаемые подписи источников каталога: в выдаче не должны
// мелькать разные «сырые» надписи вроде jikan/openlibrary вперемешку
// с русскими названиями (жалоба №5 — «какие-то разные надписи»).
const PROVIDER_LABELS = {
  tmdb: "Кино · TMDB",
  cinemeta: "Кино · Cinemeta",
  jikan: "Аниме и манга · MyAnimeList",
  openlibrary: "Книги · Open Library",
  steam: "Игры · Steam",
  // Кандидат из метаданных произвольной страницы: бэкенд открыл ссылку,
  // извлёк og:title/JSON-LD и предложил карточку для проверки.
  web: "Из ссылки · метаданные страницы",
  demo: "Демо-каталог",
};
function providerLabel(provider) {
  const key = String(provider || "")
    .trim()
    .toLowerCase();
  return PROVIDER_LABELS[key] || "Каталог";
}
const STATUS_LABELS = {
  want: "Хочу",
  in_progress: "Смотрю / читаю",
  paused: "На паузе",
  completed: "Завершено",
  dropped: "Брошено",
  deferred: "Отложено",
};
const state = {
  page: "home",
  items: [],
  preferences: {},
  stats: {},
  seasonal: { active: false, days: [] },
  activeEvents: [],
  userEvents: [],
  recommendations: [],
  tags: [],
  timeMinutes: 120,
  mood: "any",
  libraryType: "all",
  libraryStatus: "all",
  libraryView: "grid",
  filtersOpen: false,
  tuneOpen: false,
  query: "",
  sort: "added",
  selectedItem: null,
  modal: null,
  modalTab: "manual",
  catalogResults: [],
  catalogQuery: "",
  // Тип поиска в окне добавления (чипы «Фильмы/Сериалы/…»): «все»
  // размывает выдачу, конкретный тип сужает её до нужного источника.
  catalogType: "all",
  catalogSearchTimer: null,
  catalogSearchSequence: 0,
  catalogSearchError: "",
  catalogSearchLoading: false,
  // Провайдеры, которые уже ответили в текущем поиске (для статуса).
  catalogProvidersDone: [],
  draft: null,
  eventDraft: null,
  modalCalendar: null,
  rating: 0,
  isDemo: false,
  collections: [],
  collectionPage: null,
  collectionDraft: null,
  addToCollectionItem: null,
  refetchingCover: false,
  repairingCovers: false,
  // Советник: монотонный requestId защищает от устаревших ответов —
  // результат применяется, только если запрос всё ещё последний.
  recsRequestSeq: 0,
  recsLoading: false,
  recsError: "",
  recsCancelled: false,
  recHistory: [],
  recHistoryLoading: false,
  recHistoryError: "",
  // Раздел «Продолжить» (Этап B): последние загруженные записи.
  continueEntries: [],
  // Планировщик (Этап D): параметры и сгенерированные предложения.
  planDraft: {
    timeMinutes: 120,
    mood: "any",
    types: [],
    count: 3,
    date: localDate(),
  },
  planSuggestions: [],
  planLoading: false,
  planSaving: false,
  // Открытая франшиза (Этап E).
  franchisePage: null,
  franchiseDetail: null,
  savedPlans: [],
  franchises: [],
  smartCollections: [],
  smartDraft: { types: [], statuses: [] },
  // Область жанровых предпочтений профиля: "all" или тип медиа (Этап C).
  prefTypeScope: "all",
  // Статистика (Этап F): выбранный период.
  statsPeriod: "month",
};
const view = document.getElementById("view");
const modalRoot = document.getElementById("modal-root");
const workspaceNav = document.getElementById("workspace-nav");
const appBar = document.querySelector(".app-bar");

// Список значений из строки через запятую (поля правил умных коллекций).
function splitChips(id) {
  const raw = document.getElementById(id)?.value || "";
  return raw
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);
}
function esc(value = "") {
  return String(value).replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );
}
const ICON_PATHS = {
  tune: '<path d="M3 7h4m4 0h10M3 17h10m4 0h4"/><circle cx="9" cy="7" r="2"/><circle cx="15" cy="17" r="2"/>',
  arrow: '<path d="m9 5 7 7-7 7"/>',
  refresh: '<path d="M20 11a8 8 0 1 0-2 6M20 4v7h-7"/>',
  chart: '<path d="M5 19v-5m7 5V5m7 14V9"/>',
  search: '<circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 5 5"/>',
  book: '<path d="M12 7c-2-2-5-3-9-2v14c4-1 7 0 9 2m0-14c2-2 5-3 9-2v14c-4-1-7 0-9 2m0-14v14"/>',
  play: '<circle cx="12" cy="12" r="9"/><path d="m10 8 6 4-6 4z"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  calendar:
    '<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M16 3v4M8 3v4M3 10h18"/>',
  folder:
    '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
};
// Дата «YYYY-MM-DD» из RFC 3339 для input[type=date]; пусто — без даты.
function dateOnly(raw) {
  if (!raw) return "";
  const str = String(raw);
  return str.length >= 10 ? str.slice(0, 10) : "";
}
function uiIcon(name, size = 20) {
  const path = ICON_PATHS[name];
  return path
    ? `<svg class="ui-icon" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true" focusable="false">${path}</svg>`
    : "";
}
function typeLabel(type) {
  return TYPE_LABELS[type] || "Произведение";
}
function statusLabel(status) {
  return STATUS_LABELS[status] || status || "";
}
function itemCount(count) {
  const total = Number(count) || 0;
  const form = new Intl.PluralRules("ru").select(total);
  return `${total} ${form === "one" ? "произведение" : form === "few" ? "произведения" : "произведений"}`;
}
function formatRuntime(item) {
  if (item.runtime) {
    if (item.type === "series" || item.type === "anime")
      return `${item.runtime} мин. / серия`;
    const h = Math.floor(item.runtime / 60),
      m = item.runtime % 60;
    return h ? `${h} ч ${m ? m + " мин." : ""}` : `${m} мин.`;
  }
  if (item.pages) return `${item.pages} стр.`;
  if (item.totalChapters) return `${item.totalChapters} глав`;
  if (item.totalEpisodes) return `${item.totalEpisodes} серий`;
  return "";
}
function metadata(item) {
  return [
    typeLabel(item.type),
    item.year,
    (item.genres || []).slice(0, 1).join(""),
    formatRuntime(item),
  ]
    .filter(Boolean)
    .join(" · ");
}
// Обложка может быть локальным путём из SQLite: в Tauri он превращается
// в asset URL через convertFileSrc(), в preview остаётся relative path.
function cover(item) {
  return esc(api.coverUrl(item?.cover));
}
function hasCover(item) {
  const path = String(item?.cover || "").trim();
  return Boolean(path) && !/poster-generic\.svg|no-cover\.svg/i.test(path);
}
function coverPreview(item, className = "") {
  if (!hasCover(item)) {
    return `<div class="no-cover-preview ${esc(className)}" role="img" aria-label="Нет обложки">Нет обложки</div>`;
  }
  return `<img class="${esc(className)}" loading="lazy" data-item-id="${esc(item?.id || "")}" src="${cover(item)}" alt="${esc(item?.title || "")}">`;
}

// Сломанные обложки (файл удалён, недоступен, не перенёсся из старой
// резервной копии): id записей собираются по событиям <img> и используются
// кнопкой «Восстановить обложки» в профиле. Успешная загрузка убирает id —
// набор сходится к реально битым записям.
const brokenCoverIds = new Set();
window.addEventListener(
  "error",
  (event) => {
    const img = event.target;
    if (img && img.tagName === "IMG" && !img.dataset.fallback) {
      img.dataset.fallback = "1";
      img.src = "assets/poster-generic.svg";
      if (img.dataset.itemId) {
        brokenCoverIds.add(img.dataset.itemId);
        updateRepairCoversRow();
      }
    }
  },
  true,
);
document.addEventListener(
  "load",
  (event) => {
    const img = event.target;
    // A wide game banner loses its title when cropped to a portrait poster.
    if (img?.dataset?.itemId && img.matches(".poster > img, .feature-cover > img, .detail-cover > img") &&
        img.naturalWidth > img.naturalHeight * 0.81 && !img.dataset.fallback) {
      img.parentElement.querySelector(".art-backdrop")?.remove();
      img.parentElement.classList.add("wide-art");
      const backdrop = document.createElement("img");
      backdrop.className = "art-backdrop";
      backdrop.alt = "";
      backdrop.src = img.src;
      img.parentElement.prepend(backdrop);
    }
    // После подмены на заглушку (dataset.fallback) загрузка успешна,
    // но запись остаётся битой — из набора не убираем.
    if (
      img &&
      img.tagName === "IMG" &&
      !img.dataset.fallback &&
      img.dataset.itemId
    ) {
      brokenCoverIds.delete(img.dataset.itemId);
      updateRepairCoversRow();
    }
  },
  true,
);
function notify(message) {
  const el = document.getElementById("toast");
  el.textContent = message;
  el.classList.add("show");
  clearTimeout(window.__toastTimer);
  window.__toastTimer = setTimeout(() => el.classList.remove("show"), 2100);
}

// Тост с кнопкой действия (undo удаления) — как в Moneta.
function notifyWithAction(message, actionLabel, onAction) {
  const el = document.getElementById("toast");
  el.textContent = "";
  const text = document.createElement("span");
  text.textContent = message;
  const btn = document.createElement("button");
  btn.className = "toast-action";
  btn.textContent = actionLabel;
  btn.addEventListener("click", () => {
    el.classList.remove("show");
    onAction();
  });
  el.append(text, btn);
  el.classList.add("show", "with-action");
  clearTimeout(window.__toastTimer);
  window.__toastTimer = setTimeout(() => {
    el.classList.remove("show", "with-action");
    el.innerHTML = "";
  }, 6000);
}

// Встроенный confirm-диалог в стиле приложения (вместо системного окна).
function confirmDialog(text, confirmLabel = "Удалить") {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    const opener = document.activeElement;
    backdrop.className = "modal-backdrop show";
    backdrop.innerHTML = `<div class="modal confirm-modal" role="alertdialog" aria-modal="true" aria-labelledby="confirm-text">
      <p class="confirm-text" id="confirm-text">${esc(text)}</p>
      <div class="form-actions">
        <button type="button" class="btn" data-x="no">Отмена</button>
        <button type="button" class="btn btn-danger" data-x="yes">${esc(confirmLabel)}</button>
      </div>
    </div>`;
    backdrop.addEventListener("click", (e) => {
      if (e.target === backdrop || e.target.closest("[data-x]")) {
        const yes = e.target.closest?.('[data-x="yes"]');
        backdrop.remove();
        opener?.focus({ preventScroll: true });
        resolve(Boolean(yes));
      }
    });
    document.body.appendChild(backdrop);
    backdrop.querySelector('[data-x="no"]')?.focus();
  });
}

// Встроенный однострочный ввод (переименование тега/коллекции).
function promptDialog(title, initial = "") {
  return new Promise((resolve) => {
    const opener = document.activeElement;
    const backdrop = document.createElement("div");
    backdrop.className = "modal-backdrop show";
    backdrop.innerHTML = `<div class="modal" role="dialog" aria-modal="true" aria-labelledby="prompt-title">
      <div class="modal-head"><h2 id="prompt-title">${esc(title)}</h2></div>
      <form id="prompt-form">
        <div class="field full"><input name="value" aria-labelledby="prompt-title" class="dialog-input" value="${esc(initial)}" maxlength="80" autofocus></div>
        <div class="form-actions">
          <button type="button" class="btn" data-x="no">Отмена</button>
          <button type="submit" class="btn btn-primary">Сохранить</button>
        </div>
      </form>
    </div>`;
    const done = (value) => {
      backdrop.remove();
      opener?.focus({ preventScroll: true });
      resolve(value);
    };
    backdrop.querySelector("form").addEventListener("submit", (e) => {
      e.preventDefault();
      const value = new FormData(e.target).get("value");
      done(String(value || "").trim() || null);
    });
    backdrop.addEventListener("click", (e) => {
      if (e.target === backdrop || e.target.closest('[data-x="no"]'))
        done(null);
    });
    document.body.appendChild(backdrop);
    const input = backdrop.querySelector("input");
    input?.focus();
    input?.select();
  });
}
function timeOfDay() {
  const h = new Date().getHours();
  return h < 6 ? "ночь" : h < 12 ? "утро" : h < 18 ? "день" : "вечер";
}
function getItem(id) {
  return state.items.find((x) => x.id === id);
}
// Точечное обновление: изменённая запись заменяется в состоянии, а не
// перечитывается вся библиотека. Полная синхронизация (refresh) остаётся
// безопасным fallback, если запись не найдена.
function applyItemUpdate(updated) {
  if (!updated || !updated.id) return false;
  const idx = state.items.findIndex((x) => x.id === updated.id);
  if (idx === -1) return false;
  state.items[idx] = { ...state.items[idx], ...updated };
  return true;
}
// Обновляет видимые строки «Продолжить» без перерисовки страницы.
function patchProgressRows(item) {
  // Строки главной/полки — компактный формат progressRow.
  const selector = `.progress-row[data-id="${CSS.escape(item.id)}"]:not(.continue-row)`;
  for (const row of document.querySelectorAll(selector)) {
    row.outerHTML = progressRow(item);
  }
  // Страница «Продолжить»: обновляем строку с новыми сводкой/процентом/датой.
  const entry = state.continueEntries.find((e) => e.item.id === item.id);
  if (entry) {
    const continueEl = document.querySelector(
      `.continue-row[data-id="${CSS.escape(item.id)}"]`,
    );
    if (continueEl) {
      entry.item = item;
      entry.progressPercent = continuePercent(item);
      entry.progressSummary = continueSummary(item);
      continueEl.outerHTML = continueRow(entry);
    }
  }
}
function setNav() {
  const parentFor = {
    plan: "progress",
    franchise: "collections",
    events: "home",
    stats: "home",
    recHistory: "profile",
  };
  const current = state.collectionPage ? "collections" : parentFor[state.page] || state.page;
  for (const button of workspaceNav.querySelectorAll(".nav-item")) {
    const active = button.dataset.page === current;
    button.classList.toggle("active", active);
    if (active) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
}

function sectionHead(title, link = "", sub = "", label = "Смотреть все") {
  return `<div class="section-head"><div><h2>${esc(title)}</h2>${sub ? `<p class="section-sub">${esc(sub)}</p>` : ""}</div>${link ? `<button class="text-link" data-action="${link}">${esc(label)}</button>` : ""}</div>`;
}

function posterCard(item, showRating = true) {
  const facts = [typeLabel(item.type), item.year].filter(Boolean).join(" · ");
  return `<button type="button" class="poster-card" data-action="detail" data-id="${esc(item.id)}" title="${esc(item.title)}">
    <span class="poster">${coverPreview(item, "poster-cover")}${showRating && item.rating ? `<span class="poster-score" aria-label="Оценка ${Number(item.rating)} из 10">${Number(item.rating).toFixed(1)}</span>` : ""}</span>
    <span class="poster-info"><span class="poster-title">${esc(item.title)}</span>
    <span class="poster-meta">${esc(facts)}</span>
    <span class="poster-status">${esc(statusLabel(item.status))}</span></span>
  </button>`;
}

function horizontalCards(items, renderItem = posterCard) {
  if (!items.length) return "";
  return `<div class="rail">
    <div tabindex="0" role="group" aria-label="Ряд произведений" class="horizontal-row">${items.map(item => renderItem(item)).join("")}</div>
    <button class="rail-back" data-action="rail-back" aria-label="Прокрутить влево" hidden>${uiIcon("arrow")}</button>
    <button class="rail-next" data-action="rail-next" aria-label="Прокрутить вправо" hidden>${uiIcon("arrow")}</button>
  </div>`;
}

function updateRail(row) {
  const max = row.scrollWidth - row.clientWidth;
  row.parentElement.classList.toggle("scrollable", max > 5);
  row.nextElementSibling.hidden = row.scrollLeft <= 5;
  row.nextElementSibling.nextElementSibling.hidden = row.scrollLeft >= max - 5;
}
view.addEventListener("scroll", event => {
  if (event.target.matches?.(".horizontal-row")) updateRail(event.target);
}, true);
const rails = new ResizeObserver(entries => {
  for (const {target} of entries) if (target.isConnected) updateRail(target);
});
new MutationObserver(() => {
  rails.disconnect();
  view.querySelectorAll(".horizontal-row").forEach(row => rails.observe(row));
}).observe(view, {childList:true, subtree:true});

function currentContext() {
  return {
    timeMinutes: state.timeMinutes,
    mood: state.mood === "any" ? null : state.mood,
    localTime: new Date().toISOString(),
    timeOfDay: timeOfDay(),
  };
}

async function refresh() {
  const [data, tags, collections] = await Promise.all([
    api.bootstrap(),
    api.listTags(),
    api.listCollections().catch(() => []),
  ]);
  state.collections = collections || [];
  state.items = data.items || [];
  state.preferences = data.preferences || {};
  state.stats = data.stats || {};
  state.seasonal = data.seasonal || { active: false, days: [] };
  state.isDemo = !!data.isDemo;
  state.activeEvents = data.activeEvents || [];
  state.userEvents = data.userEvents || [];
  state.tags = tags || [];
}
// Последний отрисованный экран: при смене экрана прокрутка сбрасывается
// наверх, при обновлении текущего (фильтры, поиск, удаление) — сохраняется.
let lastRenderedPage = null;

async function render() {
  setNav();
  view.dataset.page = state.page;
  const pageKey = state.collectionPage
    ? `collection:${state.collectionPage}`
    : state.franchisePage && state.page === "franchise" ? `franchise:${state.franchisePage}` : state.page;
  const pageChanged = pageKey !== lastRenderedPage;
  lastRenderedPage = pageKey;
  if (state.page === "home") await renderHome();
  else if (state.page === "library")
    state.collectionPage
      ? await renderCollection(state.collectionPage)
      : renderLibrary();
  else if (state.page === "progress") await renderProgress();
  else if (state.page === "profile") renderProfile();
  else if (state.page === "events") await renderEvents();
  else if (state.page === "plan") await renderPlan();
  else if (state.page === "collections") await renderCollections();
  else if (state.page === "stats") await renderStats();
  else if (state.page === "franchise") await renderFranchisePage();
  else if (state.page === "recHistory") await renderRecHistory();
  labelFields(view);
  if (pageChanged && pageKey === lastRenderedPage) {
    view.scrollTop = 0;
  }
}

function eventCriteria(event) {
  return [
    (event.tags || []).length ? `теги: ${event.tags.join(", ")}` : "",
    (event.genres || []).length ? `жанры: ${event.genres.join(", ")}` : "",
    (event.keywords || []).length ? `слова: ${event.keywords.join(", ")}` : "",
  ]
    .filter(Boolean)
    .join(" · ");
}
async function renderEvents() {
  const active = state.activeEvents;
  const userEvents = state.userEvents;
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">События</h1><div class="page-caption">Тематические календари из твоей библиотеки — по времени года</div></div></div>
  ${
    active.length
      ? active
          .map(
            (ev) => `
   <section class="section"><div class="advent"><div class="advent-top"><span class="advent-label">АКТИВНО · ${esc((ev.name || "").toUpperCase())}</span><span class="advent-count">день ${ev.todaySlot + 1} из ${ev.days}</span></div>
   <h2>${esc(ev.name)}</h2><p>${esc(ev.description || "")}</p><div class="section-sub">${esc(ev.startDate)} — ${esc(ev.endDate)}</div>
   <div class="advent-foot"><button class="btn btn-small btn-sand" data-action="open-event" data-id="${esc(ev.eventId)}">Открыть календарь</button></div></div></section>`,
          )
          .join("")
      : `<div class="empty-state"><div class="empty-icon">${uiIcon("book", 30)}</div><strong>Сейчас нет активных событий</strong><p>Календари появляются сами: Новый год в декабре, Хэллоуин в конце октября, романтика в феврале и другие — стоит добавить подходящие произведения.</p></div>`
  }
  <section class="section">${sectionHead("Мои события", "", "Личные календари — день рождения, марафон, годовщина")}
   ${userEvents.length ? userEvents.map((ev) => `<div class="progress-row" style="align-items:flex-start"><div class="progress-info"><button type="button" class="text-link" data-action="open-event" data-id="${esc(ev.id)}">${esc(ev.name)}</button><small>${esc(ev.startDate)} — ${esc(ev.endDate)} · ${ev.days} дн. · ${ev.annual ? "ежегодно" : "разовое"}</small><small>${esc(eventCriteria(ev) || "без критериев отбора")}</small></div><div class="detail-actions" style="margin:0;gap:5px"><button class="btn btn-small" data-action="edit-event" data-id="${esc(ev.id)}">Изменить</button><button class="btn btn-small btn-danger" data-action="delete-event" data-id="${esc(ev.id)}">Удалить</button></div></div>`).join("") : '<div class="section-sub">Пока нет личных событий.</div>'}
   <div class="field" style="margin-top:10px"><button class="btn btn-primary btn-small" data-action="new-event">${uiIcon("plus", 14)} Создать событие</button></div>
  </section>`;
}

function splitList(raw) {
  return String(raw || "")
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);
}
function openEventModal(event = null) {
  const e = event || {};
  state.eventDraft = event ? { ...event } : null;
  const types = [
    ["movie", "Фильмы"],
    ["series", "Сериалы"],
    ["anime", "Аниме"],
    ["manga", "Манга"],
    ["book", "Книги"],
    ["video", "Видео"],
    ["game", "Игры"],
  ];
  const selectedTypes = e.itemTypes || [];
  openModal(`<div class="modal-head"><h2>${event ? "Изменить событие" : "Новое событие"}</h2><button class="close-btn" data-action="close-modal"></button></div>
  <form id="event-form"><div class="form-grid">
   <div class="field full"><label>Название *</label><input name="name" required maxlength="80" value="${esc(e.name || "")}" placeholder="День рождения, марафон, тематическая неделя"></div>
   <div class="field full"><label>Описание</label><input name="description" value="${esc(e.description || "")}" placeholder="Необязательно"></div>
   <div class="field"><label>Дата начала *</label><input name="startDate" type="date" required value="${esc(e.startDate || localDate())}"></div>
   <div class="field"><label>Дней в календаре *</label><input name="days" type="number" min="1" max="62" value="${esc(e.days || 7)}" required></div>
   <div class="field"><label>Повторять ежегодно</label><select name="annual"><option value="no" ${e.annual ? "" : "selected"}>Нет, разовое</option><option value="yes" ${e.annual ? "selected" : ""}>Да</option></select></div>
   <div class="field"><label>Приоритет</label><input name="priority" type="number" min="0" max="1000" value="${esc(e.priority ?? 60)}"></div>
   <div class="field full"><label>Теги произведений (через запятую) *</label><input name="tags" value="${esc((e.tags || []).join(", "))}" placeholder="birthday, marathon"></div>
   <div class="field full"><label>Жанры (через запятую)</label><input name="genres" value="${esc((e.genres || []).join(", "))}" placeholder="Романтика, Комедия"></div>
   <div class="field full"><label>Ключевые слова в названии/описании</label><input name="keywords" value="${esc((e.keywords || []).join(", "))}" placeholder="каникулы, праздник"></div>
   <div class="field full"><label>Типы произведений</label><div class="chip-row">${types.map(([v, l]) => `<label class="chip ${selectedTypes.includes(v) ? "active" : ""}" style="cursor:pointer"><input type="checkbox" name="itemType" value="${v}" ${selectedTypes.includes(v) ? "checked" : ""} style="margin-right:5px">${l}</label>`).join("")}</div></div>
  </div><div class="modal-note">Нужен хотя бы один тег, жанр или ключевое слово — иначе событие захватило бы всю библиотеку.</div><div class="form-actions"><button type="button" class="btn" data-action="close-modal">Отмена</button><button class="btn btn-primary" type="submit">${event ? "Сохранить" : "Создать"}</button></div></form>`);
}

async function handleEventSubmit(e) {
  if (e.target.id !== "event-form") return;
  e.preventDefault();
  const f = new FormData(e.target);
  const d = Object.fromEntries(f.entries());
  const event = {
    name: d.name.trim(),
    description: d.description.trim() || "",
    startDate: d.startDate,
    days: Number(d.days) || 7,
    annual: d.annual === "yes",
    priority: Number(d.priority) || 60,
    tags: splitList(d.tags),
    genres: splitList(d.genres),
    keywords: splitList(d.keywords),
    itemTypes: f.getAll("itemType"),
  };
  try {
    if (state.eventDraft?.id)
      await api.updateUserEvent(state.eventDraft.id, event);
    else await api.createUserEvent(event);
    closeModal();
    await refresh();
    await renderEvents();
    notify(state.eventDraft?.id ? "Событие сохранено" : "Событие создано");
  } catch (err) {
    notify(errorMessage(err, "Не удалось сохранить событие"));
  }
}

async function renderHome() {
  renderHomeMarkup();
  await loadRecommendations();
}

// Запрос подбора с защитой от устаревших ответов: пока считается новый,
// прежняя подборка остаётся на экране; отмена и ошибка видны в статусе.
async function loadRecommendations() {
  const seq = ++state.recsRequestSeq;
  state.recsLoading = true;
  state.recsError = "";
  state.recsCancelled = false;
  updateRecsStatus();
  try {
    const recs = await api.getRecommendations(currentContext(), seq);
    if (seq !== state.recsRequestSeq) return; // устаревший ответ не применяем
    state.recommendations = Array.isArray(recs) ? recs : [];
    state.recsLoading = false;
    if (state.page === "home") renderHomeMarkup();
  } catch (err) {
    if (seq !== state.recsRequestSeq) return;
    state.recsLoading = false;
    state.recsError = errorMessage(err, "Не удалось подобрать рекомендации");
    updateRecsStatus();
  }
}

function cancelRecommendations() {
  if (!state.recsLoading) return;
  // Ответ текущего расчёта станет устаревшим и не будет применён.
  state.recsRequestSeq += 1;
  state.recsLoading = false;
  state.recsCancelled = true;
  updateRecsStatus();
}

function recsStatusMarkup() {
  if (state.recsLoading)
    return `<div class="section-sub" id="recs-status">Подбираем… <button class="text-link" data-action="cancel-recs">Отмена</button></div>`;
  if (state.recsError)
    return `<div class="section-sub" id="recs-status">${esc(state.recsError)} <button class="text-link" data-action="retry-recs">Повторить</button></div>`;
  if (state.recsCancelled)
    return `<div class="section-sub" id="recs-status">Расчёт отменён — показана прежняя подборка. <button class="text-link" data-action="retry-recs">Подобрать заново</button></div>`;
  return `<div class="section-sub" id="recs-status" hidden></div>`;
}

function updateRecsStatus() {
  const el = document.getElementById("recs-status");
  if (!el) return;
  const wrap = document.createElement("div");
  wrap.innerHTML = recsStatusMarkup();
  el.replaceWith(wrap.firstElementChild);
}

function renderHomeMarkup() {
  const featured = state.recommendations[0] || state.items.find((item) => item.status === "want");
  const started = state.items.filter((item) =>
    ["in_progress", "paused"].includes(item.status) ||
    (item.type === "game" && item.status === "want" && ["playing", "on_hold"].includes(item.progress?.playStatus)),
  );
  const shown = new Set([featured, ...started.slice(0, 10), ...state.recommendations].map(item => item?.id));
  const recent = state.items.filter(item => !shown.has(item.id)).sort((a, b) => new Date(b.addedAt || 0) - new Date(a.addedAt || 0)).slice(0, 8);
  const otherRecs = state.recommendations.filter((item) => item.id !== featured?.id);
  const active = document.activeElement;
  const control = view.contains(active) && active.dataset.action
    ? [active.dataset.action, active.dataset.value, active.dataset.id]
    : null;

  view.innerHTML = `
    <header class="page-header home-head">
      <h1 class="page-title">Подборка</h1>
      <div class="page-header-actions">
        <button class="text-link" data-action="go-events">${uiIcon("calendar",17)}События</button>
        <button class="text-link" data-action="go-stats">${uiIcon("chart",17)}Статистика</button>
      </div>
    </header>
    ${state.items.length ? `
      <section class="recommendations" aria-label="Рекомендации">
        <div class="tuning">
          <button class="tune-button" data-action="toggle-tuning" aria-expanded="${state.tuneOpen}" aria-controls="rec-options">${uiIcon("tune",17)}<span>${state.timeMinutes === 120 && state.mood === "any" ? "Настроить подборку" : "Изменить подборку"}</span></button>
          <button class="text-link" data-action="refresh-recs">${uiIcon("refresh",16)}Обновить</button>
        </div>
        <div id="rec-options" class="recommendation-filters" ${state.tuneOpen ? "" : "hidden"}>
          <label for="recommendation-time">Время</label>
          <select id="recommendation-time">${[[30, "До 30 минут"], [60, "До часа"], [120, "До 2 часов"], [240, "3 часа и больше"]].map(([value, name]) =>
            `<option value="${value}" ${state.timeMinutes === value ? "selected" : ""}>${name}</option>`
          ).join("")}</select>
          <label for="recommendation-mood">Настроение</label>
          <select id="recommendation-mood">${[["any", "Любое"], ["light", "Лёгкое"], ["intense", "Захватывающее"], ["serious", "Серьёзное"], ["unusual", "Необычное"]].map(([value, name]) =>
            `<option value="${value}" ${state.mood === value ? "selected" : ""}>${name}</option>`
          ).join("")}</select>
        </div>
        ${recsStatusMarkup()}
        ${featured ? `
          <article class="feature">
            ${hasCover(featured) ? `<img class="feature-back" src="${cover(featured)}" alt="" aria-hidden="true">` : ""}
            <button type="button" class="feature-cover" data-action="detail" data-id="${esc(featured.id)}" aria-label="Подробнее о произведении «${esc(featured.title)}»">${coverPreview(featured)}</button>
            <div class="feature-content">
              <p class="feature-meta">${esc(metadata(featured))}</p>
              <h2>${esc(featured.title)}</h2>
              ${featured.description || featured.reason ? `<p class="feature-copy">${esc(featured.description || featured.reason)}</p>` : ""}
              <div class="feature-actions">
                <button class="btn btn-primary" data-action="choose" data-id="${esc(featured.id)}">${uiIcon("play",17)}Выбрать</button>
                <button class="btn" data-action="detail" data-id="${esc(featured.id)}">Подробнее</button>
              </div>
            </div>
          </article>` : `<div class="empty-state"><strong>Подходящих произведений нет</strong><p>Попробуй изменить время или настроение.</p></div>`}
      </section>` : `<section class="empty-state first-shelf">
        <div class="empty-icon">${uiIcon("book", 27)}</div>
        <h2>Полка пока пуста</h2><p>Добавь фильм, книгу или другое произведение, чтобы собрать первую подборку.</p>
        <button class="btn btn-primary" data-action="add">${uiIcon("plus", 17)} Добавить произведение</button>
      </section>`}
    ${started.length ? `<section class="section resume">${sectionHead("Продолжить", "go-progress", "", "Все начатые")}${horizontalCards(started.slice(0, 10), progressRow)}</section>` : ""}
    ${otherRecs.length ? `<section class="section"><h2 class="rail-title">Ещё из подборки</h2>${horizontalCards(otherRecs)}</section>` : ""}
    ${recent.length ? `<section class="section">${sectionHead("Недавно добавлено", "go-library", "", "Открыть полку")}${horizontalCards(recent)}</section>` : ""}
    ${state.seasonal?.active ? renderAdvent(state.seasonal) : ""}
  `;
  if (view.contains(active)) return;
  if (active?.id) document.getElementById(active.id)?.focus({ preventScroll: true });
  else if (control) {
    const replacement = [...view.querySelectorAll("[data-action]")].find((button) =>
      button.dataset.action === control[0] && button.dataset.value === control[1] && button.dataset.id === control[2]
    );
    replacement?.focus({ preventScroll: true });
  }
}
function progressRow(item) {
  const pct = continuePercent(item);
  return `<button type="button" class="progress-row" data-action="detail" data-id="${esc(item.id)}">
    <span class="cover">${coverPreview(item)}</span>
    <span class="progress-info"><b>${esc(item.title)}</b><small>${esc(continueSummary(item))}</small>
      ${pct == null ? "" : `<span class="continue-progress" role="progressbar" aria-label="Прогресс" aria-valuenow="${pct}"><i style="width:${pct}%"></i></span>`}
    </span><span class="chevron" aria-hidden="true">›</span>
  </button>`;
}
function renderAdvent(calendar) {
  if (!calendar?.active) return "";
  const days = (calendar.days || [])
    .map(
      (d) =>
        `<button class="advent-day ${d.opened ? "open" : ""} ${d.isToday ? "today" : ""} ${d.locked ? "locked" : ""}" data-action="advent-day" data-slot="${d.slot}" ${d.locked ? "disabled" : ""}>${d.slot + 1}</button>`,
    )
    .join("");
  return `<section class="section"><div class="advent"><div class="advent-top"><span class="advent-label">Календарь</span><span class="advent-count">${calendar.todaySlot + 1} / ${calendar.days?.length || 0}</span></div><h2>${esc(calendar.eventName || "Событийный календарь")}</h2><p>${esc(calendar.description || "Каждый день — новое произведение из твоей полки.")}</p><div class="advent-foot"><button class="btn btn-small btn-sand" data-action="open-advent" data-id="${esc(calendar.eventId || "")}">Открыть календарь</button><span class="section-sub">Подходит: ${itemCount(calendar.eligibleCount)}</span></div><div class="advent-days">${days}</div></div></section>`;
}
// Динамическая часть полки: заголовок с количеством, сортировка и сетка.
// Перерисовывается отдельно от «скорлупы» (поиск, фильтры, шапка) — ввод
// в поиске больше не пересобирает всю страницу целиком, поэтому нет
// ни мерцания, ни прыжка прокрутки (жалоба №2).
const libraryTypes = [
  ["all", "Все типы"], ["movie", "Фильмы"], ["series", "Сериалы"], ["anime", "Аниме"],
  ["manga", "Манга"], ["book", "Книги"], ["video", "Видео"], ["game", "Игры"],
];
const libraryStatuses = [
  ["all", "Все статусы"], ["want", "Хочу"], ["in_progress", "В процессе"],
  ["paused", "На паузе"], ["completed", "Завершено"], ["deferred", "Отложено"], ["dropped", "Брошено"],
];

function searchTerms(value) {
  return String(value || "").toLocaleLowerCase("ru").replace(/ё/g, "е").match(/[\p{L}\p{N}]+/gu) || [];
}

function libraryResultsMarkup() {
  const terms = searchTerms(state.query);
  const items = state.items.filter((item) => {
    if (state.libraryType !== "all" && item.type !== state.libraryType) return false;
    if (state.libraryStatus !== "all" && item.status !== state.libraryStatus) return false;
    const searchText = searchTerms([
      item.title, item.originalTitle, item.year, ...(item.genres || []), ...(item.tags || []),
    ].join(" ")).join(" ");
    return terms.every((term) => searchText.includes(term));
  });
  if (state.sort === "title") items.sort((a, b) => a.title.localeCompare(b.title, "ru"));
  else if (state.sort === "rating") items.sort((a, b) => (b.rating || 0) - (a.rating || 0));
  else items.sort((a, b) => new Date(b.addedAt || 0) - new Date(a.addedAt || 0));
  const filtered = terms.length || state.libraryType !== "all" || state.libraryStatus !== "all";
  return {
    count: items.length,
    html: items.length ? `<div class="library-grid ${state.libraryView === "list" ? "library-list" : ""}">${items.map((item) => posterCard(item)).join("")}</div>`
      : `<section class="empty-state"><div class="empty-icon">${uiIcon(filtered ? "search" : "book", 27)}</div>
          <h2>${filtered ? "Ничего не найдено" : "Полка пока пуста"}</h2>
          <p>${filtered ? "Уточни запрос или сбрось фильтры." : "Добавь первое произведение вручную или найди его в каталоге."}</p>
          ${filtered ? '<button class="btn" data-action="clear-library-filters">Сбросить фильтры</button>' : '<button class="btn btn-primary" data-action="add">Добавить произведение</button>'}
        </section>`,
  };
}

function updateLibraryResults() {
  const target = document.getElementById("library-results");
  if (!target) return;
  const result = libraryResultsMarkup();
  document.getElementById("library-count").textContent = result.count === state.items.length
    ? itemCount(result.count) : `Найдено: ${result.count} из ${state.items.length}`;
  const count = Number(state.libraryType !== "all") + Number(state.libraryStatus !== "all") + Number(state.sort !== "added");
  document.getElementById("filter-label").textContent = count ? `Фильтры · ${count}` : "Фильтры";
  document.getElementById("filter-reset").disabled = !count && !state.query;
  target.innerHTML = result.html;
}

function filterOptions(options, selected) {
  return options.map(([value, name]) =>
    `<option value="${value}" ${selected === value ? "selected" : ""}>${name}</option>`
  ).join("");
}

function renderLibrary() {
  try {
    const savedView = localStorage.getItem("knigay.shelfView");
    if (savedView === "list" || savedView === "grid") state.libraryView = savedView;
  } catch { /* Local storage can be disabled. */ }
  view.innerHTML = `<header class="page-header"><div><h1 class="page-title">Моя полка</h1></div><button class="text-link" data-action="go-collections">Коллекции</button></header>
  <div class="catalog-layout">
    <div class="catalog-search">
  <div class="search-wrap">${uiIcon("search", 18)}<input id="library-search" class="search-input" type="search" aria-label="Поиск по полке" placeholder="Название, жанр или тег" value="${esc(state.query)}"></div>
      <button class="btn filters-toggle" data-action="toggle-filters" aria-controls="filter-panel" aria-expanded="${state.filtersOpen}">${uiIcon("tune",17)}<span id="filter-label">Фильтры</span></button>
    </div>
  <aside id="filter-panel" class="library-filters" data-open="${state.filtersOpen}" aria-label="Фильтры полки">
    <div class="filter-head"><strong>Фильтры</strong><button class="text-link" id="filter-reset" data-action="reset-options">Сбросить</button></div>

    <label>Тип<select id="type-select">${filterOptions(libraryTypes, state.libraryType)}</select></label>
    <label>Статус<select id="status-select">${filterOptions(libraryStatuses, state.libraryStatus)}</select></label>
    <label>Сортировка<select id="sort-select">${filterOptions([["added", "Сначала новые"], ["title", "По названию"], ["rating", "По оценке"]], state.sort)}</select></label>
  </aside>
  <div class="library-result-head"><span id="library-count" role="status"></span>
    <div class="view-switch" role="group" aria-label="Вид полки">
      <button type="button" data-action="library-view" data-value="grid" aria-pressed="${state.libraryView !== "list"}" aria-label="Плитка" title="Плитка"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="6" height="6"/><rect x="14" y="4" width="6" height="6"/><rect x="4" y="14" width="6" height="6"/><rect x="14" y="14" width="6" height="6"/></svg></button>
      <button type="button" data-action="library-view" data-value="list" aria-pressed="${state.libraryView === "list"}" aria-label="Список" title="Список"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h2m4 0h10M4 12h2m4 0h10M4 18h2m4 0h10"/></svg></button>
    </div>
  </div>
  <div id="library-results"></div></div>`;
  updateLibraryResults();
}

// Экран просмотра коллекции.
async function renderCollection(id) {
  view.innerHTML = '<div class="loading" role="status">Загружаем коллекцию…</div>';
  const loading = view.firstElementChild;
  let data;
  try {
    data = await api.getCollection(id);
  } catch (error) {
    if (!loading.isConnected) return;
    view.innerHTML = `<div class="empty-state"><h2>Не удалось открыть коллекцию</h2><p>${esc(errorMessage(error))}</p><button class="btn" data-action="go-collections">К коллекциям</button></div>`;
    return;
  }
  if (!loading.isConnected) return;
  const { collection, items } = data;
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">${esc(collection.name)}</h1><div class="page-caption">${collection.description ? esc(collection.description) : `${itemCount(collection.itemCount)}`}</div></div><button class="btn btn-small" data-action="go-collections">К коллекциям</button></div>
  ${items.length ? `<div class="library-grid">${items.map((x) => posterCard(x)).join("")}</div>` : `<div class="empty-state"><div class="empty-icon">${uiIcon("book", 30)}</div><strong>В коллекции пока пусто</strong><p>Открой любое произведение и нажми «В коллекцию».</p><button class="btn btn-primary btn-small" data-action="go-library">На полку</button></div>`}`;
}

// Менеджер коллекций: создать/переименовать/удалить.
function renderCollectionsModal() {
  openModal(`<div class="modal-head"><h2>Коллекции</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div id="collections-admin">${state.collections.map((c) => `<div class="collection-admin-row"><div class="collection-admin-info"><b>${esc(c.name)}</b><small>${itemCount(c.itemCount)}${c.description ? " · " + esc(c.description) : ""}</small></div><div class="detail-actions" style="margin:0;gap:5px"><button class="btn btn-small" data-action="collection-add-items" data-id="${esc(c.id)}">${uiIcon("plus", 14)} Состав</button><button class="btn btn-small" data-action="edit-collection" data-id="${esc(c.id)}">Изменить</button><button class="btn btn-small btn-danger" data-action="delete-collection" data-id="${esc(c.id)}">Удалить</button></div></div>`).join("") || '<div class="modal-note">Пока нет коллекций — создай первую: «Зимний марафон», «Ретро», «Книги на отпуск».</div>'}</div>
  <div class="form-actions"><button class="btn btn-primary btn-small" data-action="new-collection">${uiIcon("plus", 14)} Новая коллекция</button></div>`);
}

// Состав коллекции: живое добавление и удаление произведений.
// Работает с реальными командами backend, пустых кнопок не оставляет.
async function renderCollectionItemsModal(collectionId) {
  let data;
  try {
    data = await api.getCollection(collectionId);
  } catch (err) {
    notify(errorMessage(err, "Не удалось открыть коллекцию"));
    return;
  }
  const { collection, items } = data;
  const memberIds = new Set(items.map((x) => x.id));
  const rows = state.items
    .map(
      (item) => `
    <button type="button" class="collection-pick ${memberIds.has(item.id) ? "member" : ""}" data-action="toggle-collection-item" data-collection="${esc(collection.id)}" data-id="${esc(item.id)}">
      <span class="collection-pick-info"><b>${esc(item.title)}</b><small>${esc(typeLabel(item.type))}${item.year ? ` · ${item.year}` : ""}</small></span>
      <span class="collection-pick-state">${memberIds.has(item.id) ? "В коллекции" : "Добавить"}</span>
    </button>`,
    )
    .join("");
  openModal(`<div class="modal-head"><h2>${esc(collection.name)}</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div class="modal-note">${itemCount(collection.itemCount)} · нажми на строку, чтобы добавить или убрать</div>
  <div id="collection-items">${rows || '<div class="modal-note">Библиотека пуста.</div>'}</div>`);
}

// Выбор коллекции для произведения: добавить или создать новую.
function openAddToCollection(itemId) {
  state.addToCollectionItem = itemId;
  openModal(`<div class="modal-head"><h2>В коллекцию</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div id="pick-collection">${state.collections.map((c) => `<button class="collection-pick" data-action="pick-collection" data-id="${esc(c.id)}"><b>${esc(c.name)}</b><small>${itemCount(c.itemCount)}</small><span class="chevron">›</span></button>`).join("") || '<div class="modal-note">Коллекций ещё нет.</div>'}</div>
  <div class="form-actions"><button class="btn btn-primary btn-small" data-action="new-collection-for-item">${uiIcon("plus", 14)} Новая коллекция</button></div>`);
}

// 11) редактор коллекции учитывает draft для submit
// (collectionModalForm устанавливает collectionDraft)

// Форма создания/переименования коллекции.
function collectionModalForm(existing = null, forItemId = null) {
  state.collectionDraft = existing ? { ...existing } : null;
  state.addToCollectionItem = forItemId || null;
  const c = existing || {};
  openModal(`<div class="modal-head"><h2>${existing ? "Изменить коллекцию" : "Новая коллекция"}</h2><button class="close-btn" data-action="close-modal"></button></div>
  <form id="collection-form"><div class="form-grid">
   <div class="field full"><label>Название *</label><input name="name" required maxlength="80" value="${esc(c.name || "")}" placeholder="Зимний марафон, Ретро…"></div>
   <div class="field full"><label>Описание</label><input name="description" value="${esc(c.description || "")}" placeholder="Необязательно"></div>
  </div><div class="form-actions"><button type="button" class="btn" data-action="close-modal">Отмена</button><button type="submit" class="btn btn-primary">${existing ? "Сохранить" : "Создать"}</button></div></form>`);
}
// ============================================================
// Этап D: страница «План»
// ============================================================
const PLAN_MOODS = [
  ["any", "Любое"],
  ["light", "Лёгкое"],
  ["intense", "Напряжённое"],
  ["serious", "Серьёзное"],
  ["unusual", "Необычное"],
];
const PLAN_TYPES = [
  ["movie", "Фильмы"],
  ["series", "Сериалы"],
  ["anime", "Аниме"],
  ["manga", "Манга"],
  ["book", "Книги"],
  ["video", "Видео"],
  ["game", "Игры"],
];

async function renderPlan() {
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">План</h1><div class="page-caption">Готовая последовательность занятий из твоей библиотеки</div></div></div>
  <section class="section"><div class="settings-group"><h3>Что есть время</h3>
    <div class="field"><label>Свободное время, минут</label><input id="plan-time" type="number" min="15" max="1440" step="15" value="${state.planDraft.timeMinutes}"></div>
    <div class="form-grid" style="margin-top:8px">
      <div class="field"><label>Дата</label><input id="plan-date" type="date" value="${esc(state.planDraft.date)}"></div>
      <div class="field"><label>Настроение</label><select id="plan-mood">${PLAN_MOODS.map(([v, l]) => `<option value="${v}" ${state.planDraft.mood === v ? "selected" : ""}>${l}</option>`).join("")}</select></div>
      <div class="field"><label>Занятий</label><select id="plan-count">${[1, 2, 3, 4, 5, 6].map((n) => `<option value="${n}" ${state.planDraft.count === n ? "selected" : ""}>${n}</option>`).join("")}</select></div>
    </div>
    <div class="chip-row" style="margin-top:8px">${PLAN_TYPES.map(([v, l]) => `<button class="chip ${state.planDraft.types.includes(v) ? "active" : ""}" data-action="plan-type" data-value="${v}">${l}</button>`).join("")}</div>
    <div class="section-sub" style="margin-top:6px">Пустой выбор типов — любые занятия. Длительности книг и игр планировщик не выдумывает: укажи оценку в карточке произведения.</div>
    <button class="btn btn-primary btn-small" data-action="plan-generate" id="plan-generate-btn" style="margin-top:10px">${state.planLoading ? "Собираем…" : "Собрать план"}</button>
  </div></section>
  <section class="section" id="plan-suggestions"></section>
  <section class="section"><div id="plan-saved"><div class="loading" role="status">Загружаем сохранённые планы…</div></div></section>`;
  renderPlanSuggestions();
  await renderSavedPlans();
}

function renderPlanSuggestions() {
  const box = document.getElementById("plan-suggestions");
  if (!box) return;
  if (!state.planSuggestions.length) {
    box.innerHTML = "";
    return;
  }
  const totalKnown = state.planSuggestions.reduce(
    (sum, s) => sum + (s.estimatedMinutes || 0),
    0,
  );
  const unknown = state.planSuggestions.filter((s) => !s.durationKnown).length;
  box.innerHTML = `${sectionHead("Предложения", "", `Известное время: ${totalKnown} мин.${unknown ? ` · ${unknown} без известной длительности` : ""}`)}
  <div class="progress-list">${state.planSuggestions.map(planSuggestionRow).join("")}</div>
  <button class="btn btn-primary btn-small" data-action="plan-save" style="margin-top:10px">Сохранить план</button>`;
}

function planSuggestionRow(s) {
  const durText = s.durationKnown
    ? `${s.estimatedMinutes} мин.`
    : "длительность неизвестна";
  return `<button type="button" class="progress-row" data-action="detail" data-id="${esc(s.item.id)}">
    <div class="cover">${coverPreview(s.item)}</div>
    <div class="progress-info"><b>${esc(s.item.title)}</b><small>${esc(s.reason)} · ${esc(durText)}</small>
    <small>${esc(typeLabel(s.item.type))}</small></div>
    <span class="chevron" aria-hidden="true">›</span></button>`;
}

async function renderSavedPlans() {
  const box = document.getElementById("plan-saved");
  if (!box) return;
  try {
    const plans = (await api.listPlans()) || [];
    state.savedPlans = plans;
    if (!plans.length) {
      box.innerHTML = `<div class="section-sub">Сохранённых планов пока нет. Собери план и сохрани его — он появится здесь.</div>`;
      return;
    }
    box.innerHTML = `${sectionHead("Сохранённые планы")}
    ${plans
      .map(
        (
          plan,
        ) => `<div class="settings-group"><h3>${esc(plan.title)} · ${esc(plan.planDate)}</h3>
        ${plan.entries
          .map((entry, index) => planEntryRow(plan, entry, index))
          .join("")}
        <div class="detail-actions" style="margin-top:8px"><button class="btn btn-small btn-danger" data-action="plan-delete" data-id="${esc(plan.id)}">Удалить план</button></div></div>`,
      )
      .join("")}`;
  } catch (err) {
    box.innerHTML = `<div class="section-sub">${esc(errorMessage(err, "Не удалось загрузить планы"))}</div>`;
  }
}

function planEntryRow(plan, entry, index) {
  const item = getItem(entry.itemId ?? entry.item_id);
  const title = item?.title || "Произведение удалено";
  const statusMark =
    entry.status === "done" ? "✓" : entry.status === "skipped" ? "×" : "•";
  const actualMinutes = entry.actualMinutes ?? entry.actual_minutes;
  const actual = actualMinutes ? ` · ${actualMinutes} мин.` : "";
  return `<div class="setting-row plan-entry ${entry.status === "done" ? "plan-done" : ""}" data-plan="${esc(plan.id)}" data-index="${index}">
    <div><b><span class="plan-mark">${statusMark}</span> ${esc(title)}</b>
    <small>${entry.status === "done" ? "Выполнено" : entry.status === "skipped" ? "Пропущено" : "Запланировано"}${actual}</small></div>
    <div class="detail-actions" style="margin:0;gap:5px">
      <button class="btn btn-small" data-action="plan-entry-done" data-id="${esc(plan.id)}" data-index="${index}" title="Отметить выполненным">✓</button>
      <button class="btn btn-small" data-action="plan-entry-skip" data-id="${esc(plan.id)}" data-index="${index}" title="Исключить">×</button>
      <button class="btn btn-small" data-action="plan-entry-up" data-id="${esc(plan.id)}" data-index="${index}" title="Выше">↑</button>
      <button class="btn btn-small" data-action="plan-entry-down" data-id="${esc(plan.id)}" data-index="${index}" title="Ниже">↓</button>
    </div></div>`;
}

// ============================================================
// Этап G + E: страница «Коллекции» (ручные + умные + франшизы)
// ============================================================
function collectionSection(id, title, action, label) {
  return `<section class="collection-section" aria-labelledby="${id}-title">
    <div class="section-head">
      <h2 id="${id}-title">${esc(title)}</h2>
      <button class="btn btn-small" data-action="${action}" aria-label="${esc(label)}">${uiIcon("plus", 15)}Создать</button>
    </div>
    <div id="${id}"><div class="loading" role="status">Загружаем…</div></div>
  </section>`;
}

async function renderCollections() {
  view.innerHTML = `<header class="page-header"><h1 class="page-title">Коллекции</h1><button class="text-link" data-action="manage-collections">Управлять</button></header>
  ${collectionSection("collections-list", "Мои коллекции", "new-collection", "Создать коллекцию")}
  ${collectionSection("smart-list", "Умные коллекции", "smart-create", "Создать умную коллекцию")}
  ${collectionSection("franchise-list", "Франшизы", "franchise-create", "Создать франшизу")}`;
  try {
    const collections = (await api.listCollections()) || [];
    state.collections = collections;
    const box = document.getElementById("collections-list");
    if (box) {
      box.innerHTML = collections.length
        ? collections
            .map(
              (c) =>
                `<div class="setting-row"><div>${esc(c.name)}<small>${itemCount(c.itemCount)}${c.description ? " · " + esc(c.description) : ""}</small></div><button class="btn btn-small" data-action="open-collection" data-id="${esc(c.id)}">Открыть</button></div>`,
            )
            .join("")
        : `<div class="section-sub">Соберите избранные книги, фильмы и игры в одну подборку.</div>`;
    }
  } catch (err) {
    const box = document.getElementById("collections-list");
    if (box)
      box.innerHTML = `<div class="section-sub">${esc(errorMessage(err, "Не удалось загрузить коллекции"))}</div>`;
  }
  try {
    const smart = (await api.listSmartCollections()) || [];
    state.smartCollections = smart;
    const box = document.getElementById("smart-list");
    if (box) {
      box.innerHTML = smart.length ? smart.map(smartCollectionRow).join("") : `<div class="section-sub">Задайте фильтры, и подходящие произведения попадут сюда автоматически.</div>`;
    }
  } catch (err) {
    const box = document.getElementById("smart-list");
    if (box)
      box.innerHTML = `<div class="section-sub">${esc(errorMessage(err, "Не удалось загрузить умные коллекции"))}</div>`;
  }
  try {
    const franchises = (await api.listFranchises()) || [];
    state.franchises = franchises;
    const box = document.getElementById("franchise-list");
    if (box) {
      box.innerHTML = franchises.length ? franchises.map(franchiseRow).join("") : `<div class="section-sub">Объедините части одной серии и задайте их порядок.</div>`;
    }
  } catch (err) {
    const box = document.getElementById("franchise-list");
    if (box)
      box.innerHTML = `<div class="section-sub">${esc(errorMessage(err, "Не удалось загрузить франшизы"))}</div>`;
  }
}

function smartCollectionRow(c) {
  const rules = c.rules || {};
  const parts = [];
  if (rules.statuses?.length)
    parts.push(`статусы: ${rules.statuses.map(statusLabel).join(", ")}`);
  if (rules.tags?.length) parts.push(`теги: ${rules.tags.join(", ")}`);
  if (rules.genres?.length) parts.push(`жанры: ${rules.genres.join(", ")}`);
  if (rules.types?.length)
    parts.push(`типы: ${rules.types.map(typeLabel).join(", ")}`);
  if (rules.minRating) parts.push(`оценка ≥ ${rules.minRating}`);
  if (rules.unwatched) parts.push("не просмотренные");
  if (rules.staleDays) parts.push(`без движения ${rules.staleDays}+ дн.`);
  if (rules.minPercent != null || rules.maxPercent != null)
    parts.push(`прогресс ${rules.minPercent ?? 0}–${rules.maxPercent ?? 100}%`);
  return `<div class="setting-row"><div>${esc(c.name)}<small>${c.itemCount} совпадений · ${esc(parts.join(" · ") || "все записи")}</small></div>
  <div class="detail-actions" style="margin:0;gap:5px"><button class="btn btn-small" data-action="smart-open" data-id="${esc(c.id)}">Открыть</button><button class="btn btn-small btn-danger" data-action="smart-delete" data-id="${esc(c.id)}">Удалить</button></div></div>`;
}

function franchiseRow(f) {
  return `<div class="setting-row"><div>${esc(f.title)}<small>${f.partCount} частей${f.description ? " · " + esc(f.description) : ""}${f.orderMode === "official" ? " · официальный порядок" : ""}</small></div>
  <button class="btn btn-small" data-action="go-franchise" data-id="${esc(f.id)}">Открыть</button></div>`;
}

// ============================================================
// Этап E: карточка франшизы
// ============================================================
async function renderFranchisePage() {
  const id = state.franchisePage;
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">Франшиза</h1></div><button class="btn btn-small" data-action="go-collections">К коллекциям</button></div><div id="franchise-body"><div class="loading" role="status">Загружаем…</div></div>`;
  let card;
  try {
    card = await api.getFranchise(id);
  } catch (err) {
    const box = document.getElementById("franchise-body");
    if (box)
      box.innerHTML = `<div class="empty-state"><strong>${esc(errorMessage(err, "Франшиза не найдена"))}</strong></div>`;
    return;
  }
  if (!card) {
    const box = document.getElementById("franchise-body");
    if (box)
      box.innerHTML = `<div class="empty-state"><strong>Франшиза не найдена</strong></div>`;
    return;
  }
  state.franchiseDetail = card;
  const box = document.getElementById("franchise-body");
  if (!box) return;
  const items = card.items;
  view.querySelector(".page-title").textContent = card.franchise.title;
  box.innerHTML = `<div class="detail-meta">${card.franchise.description ? `${esc(card.franchise.description)} · ` : ""}${items.length} частей · порядок: ${card.franchise.orderMode === "official" ? "официальный" : "пользовательский"}</div>
  <div class="detail-actions" style="margin:10px 0"><button class="btn btn-small" data-action="franchise-toggle-order" data-id="${esc(card.franchise.id)}">${card.franchise.orderMode === "official" ? "Показывать пользовательский порядок" : "Показывать официальный порядок"}</button><button class="btn btn-small" data-action="franchise-add-existing" data-id="${esc(card.franchise.id)}">Добавить произведение</button><button class="btn btn-small btn-danger" data-action="franchise-delete" data-id="${esc(card.franchise.id)}">Удалить франшизу</button></div>
  ${
    items.length
      ? items
          .map((item, index) => {
            const done = item.status === "completed";
            return `<div class="setting-row franchise-part ${done ? "plan-done" : ""}">
        <div><b>${index + 1}. ${esc(item.title)}</b><small>${esc(typeLabel(item.type))} · ${esc(statusLabel(item.status))}</small></div>
        <div class="detail-actions" style="margin:0;gap:5px">
          <button class="btn btn-small" data-action="detail" data-id="${esc(item.id)}">Карточка</button>
          ${index > 0 ? `<button class="btn btn-small" data-action="franchise-part-up" data-id="${esc(card.franchise.id)}" data-index="${index}" title="Выше">↑</button>` : ""}
          ${index < items.length - 1 ? `<button class="btn btn-small" data-action="franchise-part-down" data-id="${esc(card.franchise.id)}" data-index="${index}" title="Ниже">↓</button>` : ""}
          <button class="btn btn-small btn-danger" data-action="franchise-part-remove" data-id="${esc(card.franchise.id)}" data-item="${esc(item.id)}" title="Убрать">×</button>
        </div></div>`;
          })
          .join("")
      : `<div class="empty-state"><strong>Пока пусто</strong><p>Добавь произведения из библиотеки кнопкой «Добавить произведение».</p></div>`
  }`;
}

// ============================================================
// Этап F: страница «Статистика»
// ============================================================
function libraryOverview() {
  const stats = state.stats;
  const types = Object.entries(stats.byType || {}).sort((a, b) => b[1] - a[1]).slice(0, 3);
  return `<section class="section">${sectionHead("Вся медиатека")}
    <div class="stats-grid">
      <div class="stat-box"><strong>${stats.total ?? state.items.length}</strong><span>Всего</span></div>
      <div class="stat-box"><strong>${stats.inProgress ?? 0}</strong><span>В процессе</span></div>
      <div class="stat-box"><strong>${stats.completed ?? 0}</strong><span>Завершено · ${stats.completionPercent ?? 0}%</span></div>
      ${stats.averageRating ? `<div class="stat-box"><strong>${Number(stats.averageRating).toFixed(1)}<small>/10</small></strong><span>Средняя · ${stats.rated ?? 0} оценено</span></div>` : ""}
    </div>
    ${types.length ? `<p class="section-sub">${types.map(([type, count]) => `${esc(typeLabel(type))} · ${count}`).join(" / ")}</p>` : ""}
  </section>`;
}

const STAT_PERIODS = [
  ["month", "Месяц"],
  ["quarter", "Квартал"],
  ["year", "Год"],
  ["all", "Всё время"],
];

async function renderStats() {
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">Статистика</h1><div class="page-caption">Завершения, жанры и время по медиатеке</div></div></div>
  ${libraryOverview()}
  <div class="chip-row stats-periods" role="group" aria-label="Период статистики">${STAT_PERIODS.map(([v, l]) => `<button class="chip ${state.statsPeriod === v ? "active" : ""}" data-action="stats-period" data-value="${v}" aria-pressed="${state.statsPeriod === v}">${l}</button>`).join("")}</div>
  <div id="stats-body"><div class="loading" role="status">Считаем…</div></div>`;
  const box = document.getElementById("stats-body");
  const period = state.statsPeriod;
  let stats;
  try {
    stats = await api.getStatsDetailed(period);
     } catch (err) {
    if (box?.isConnected)
      box.innerHTML = `<div class="empty-state"><strong>${esc(errorMessage(err, "Не удалось посчитать статистику"))}</strong><button class="btn" data-action="go-stats">Повторить</button></div>`;
    return;
  }
  if (!box?.isConnected) return;
  const typeCounts = Object.entries(stats.completedByType || {}).sort(
    (a, b) => b[1] - a[1],
  );
  const maxGenre = Math.max(
    1,
    ...(stats.genreDistribution || []).map((g) => g.count),
  );
  const minutesTotal = Object.values(stats.timeByType || {}).reduce(
    (a, b) => a + b,
    0,
  );
  box.innerHTML = `
  <div class="stats-grid stats-tiles">
    <div class="stat-box"><strong>${stats.totalCompleted}</strong><span>Завершено за период</span></div>
    <div class="stat-box"><strong>${stats.watchedMovies}</strong><span>Фильмов просмотрено</span></div>
    <div class="stat-box"><strong>${stats.booksFinished}</strong><span>Книг прочитано</span></div>
    <div class="stat-box"><strong>${stats.gamesCompleted}</strong><span>Игр пройдено</span></div>
  </div>
  ${typeCounts.length ? `<section class="section"><h3 class="section-title">Завершения по типам</h3>${typeCounts.map(([type, count]) => `<div class="setting-row"><div>${esc(typeLabel(type))}</div><span class="chip active">${count}</span></div>`).join("")}</section>` : ""}
  ${
    stats.genreDistribution?.length
      ? `<section class="section"><h3 class="section-title">Жанры завершённого</h3>${stats.genreDistribution
          .slice(0, 8)
          .map(
            (g) =>
              `<div class="stat-genre"><span title="${esc(g.genre)}">${esc(g.genre)}</span><div class="stat-bar"><i style="width:${Math.max(6, (g.count * 100) / maxGenre)}%"></i></div><b>${g.count}</b></div>`,
          )
          .join("")}</section>`
      : ""
  }
  ${stats.mangaChapters > 0 ? `<section class="section"><div class="setting-row"><div>Главы манги<small>по максимальной достигнутой главе</small></div><span class="chip active">${stats.mangaChapters}</span></div></section>` : ""}
  ${
    minutesTotal > 0
      ? `<section class="section"><h3 class="section-title">Известное время</h3>${Object.entries(
          stats.timeByType || {},
        )
          .map(
            ([type, minutes]) =>
              `<div class="setting-row"><div>${esc(typeLabel(type))}</div><span class="chip active">${formatHours(minutes)}</span></div>`,
          )
          .join(
            "",
          )}<div class="section-sub" style="margin-top:6px">Только известные данные: длительность фильмов/видео и указанные тобой часы игр.</div></section>`
      : ""
  }
  ${
    stats.ratingDynamics?.length
      ? `<section class="section"><h3 class="section-title">Динамика оценок</h3>${stats.ratingDynamics
          .slice(-6)
          .map(
            (p) =>
              `<div class="setting-row"><div>${esc(p.month)}</div><small>${p.average != null ? `средняя ${p.average.toFixed(1)} · ${p.count} оценок` : `завершений: ${p.completions ?? 0}`}</small></div>`,
          )
          .join("")}</section>`
      : ""
  }
  ${period === "year" ? `<section class="section"><div class="advent"><div class="advent-top"><span class="advent-label">ИТОГ ГОДА · ${esc(stats.period)}</span></div><h2>${stats.totalCompleted} завершений</h2><p>${stats.topGenre ? `Любимый жанр года — ${esc(stats.topGenre)}. ` : ""}${stats.topType ? `Больше всего завершено ${esc(typeLabel(stats.topType).toLowerCase())}. ` : ""}${stats.averageRating != null ? `Средняя оценка — ${stats.averageRating.toFixed(1)}/10.` : ""}</p></div></section>` : ""}
  ${stats.totalCompleted === 0 && !stats.ratingDynamics?.length ? `<div class="empty-state"><strong>За этот период данных нет</strong><p>Заверши что-нибудь из «Продолжить» — статистика соберётся сама.</p></div>` : ""}`;
}

function formatHours(minutes) {
  if (minutes >= 60) {
    const hours = Math.round((minutes / 60) * 10) / 10;
    return `${hours} ч`;
  }
  return `${minutes} мин`;
}

function openSmartCollectionModal() {
  state.smartDraft = { types: [], statuses: [] };
  openModal(`<div class="modal-head"><h2>Новая умная коллекция</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div class="field"><label>Название</label><input id="smart-name" placeholder="Например: Незавершённые сериалы"></div>
  <div class="field" style="margin-top:8px"><label>Теги (через запятую)</label><input id="smart-tags" placeholder="winter, marathon"></div>
  <div class="field" style="margin-top:8px"><label>Жанры (через запятую)</label><input id="smart-genres" placeholder="Драма, Фантастика"></div>
  <div class="field" style="margin-top:8px"><label>Типы</label><div class="chip-row">${PLAN_TYPES.map(([v, l]) => `<button class="chip" data-action="smart-draft-type" data-value="${v}">${l}</button>`).join("")}</div></div>
  <div class="field" style="margin-top:8px"><label>Статусы</label><div class="chip-row">${[
    ["want", "Хочу"],
    ["in_progress", "В процессе"],
    ["paused", "Пауза"],
    ["deferred", "Отложено"],
  ]
    .map(
      ([v, l]) =>
        `<button class="chip" data-action="smart-draft-status" data-value="${v}">${l}</button>`,
    )
    .join("")}</div></div>
  <div class="form-grid" style="margin-top:8px">
    <div class="field"><label>Оценка не ниже</label><select id="smart-rating"><option value="">любая</option>${Array.from({ length: 10 }, (_, i) => `<option value="${i + 1}">${i + 1}</option>`).join("")}</select></div>
    <div class="field"><label>Без движения, дней</label><input id="smart-stale" type="number" min="1" placeholder="напр. 30"></div>
    <div class="field"><label>Прогресс от, %</label><input id="smart-min-percent" type="number" min="0" max="100"></div>
    <div class="field"><label>Прогресс до, %</label><input id="smart-max-percent" type="number" min="0" max="100"></div>
  </div>
  <label class="check-row" style="margin-top:8px"><input id="smart-unwatched" type="checkbox"> Ещё не просмотренные</label>
  <div class="form-actions"><button class="btn btn-primary" data-action="smart-save">Создать</button></div>`);
}

function openSmartCollectionItems(smart, items) {
  openModal(`<div class="modal-head"><h2>${esc(smart.name)}</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div class="modal-note">Подборка пересчитывается автоматически: добавишь или изменишь произведения — состав обновится.</div>
  ${items.length ? items.map((item) => `<div class="setting-row"><div>${esc(item.title)}<small>${esc(typeLabel(item.type))} · ${esc(statusLabel(item.status))}</small></div><button class="btn btn-small" data-action="detail" data-id="${esc(item.id)}">Карточка</button></div>`).join("") : `<div class="empty-state"><strong>Совпадений нет</strong><p>Изменить библиотеку — подборка обновится сама.</p></div>`}`);
}

function openFranchiseModal() {
  openModal(`<div class="modal-head"><h2>Новая франшиза</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div class="field"><label>Название</label><input id="franchise-title" placeholder="Например: Вселенная Дюны"></div>
  <div class="field" style="margin-top:8px"><label>Описание</label><textarea id="franchise-description" placeholder="Фильмы, книги и игры одной вселенной"></textarea></div>
  <div class="field" style="margin-top:8px"><label>Порядок по умолчанию</label><select id="franchise-order"><option value="custom">Пользовательский</option><option value="official">Официальный</option></select></div>
  <div class="modal-note">Связи создаются вручную — KnigaY не объединяет произведения по совпадению названий.</div>
  <div class="form-actions"><button class="btn btn-primary" data-action="franchise-save">Создать</button></div>`);
}

function openFranchiseAddModal(franchiseId) {
  const memberIds = new Set(state.franchiseDetail?.items.map((item) => item.id) || []);
  const library = state.items.filter((item) => !memberIds.has(item.id));
  openModal(`<div class="modal-head"><h2>Добавить во франшизу</h2><button class="close-btn" data-action="close-modal"></button></div>
  ${library.length ? library.map((item) => `<div class="setting-row"><div>${esc(item.title)}<small>${esc(typeLabel(item.type))}</small></div><button class="btn btn-small" data-action="franchise-add-pick" data-id="${esc(franchiseId)}" data-item="${esc(item.id)}" aria-label="Добавить «${esc(item.title)}»">Добавить</button></div>`).join("") : `<div class="empty-state"><strong>В библиотеке нет новых произведений для этой франшизы</strong></div>`}`);
}

async function renderProgress() {
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">Продолжить</h1><div class="page-caption">Начатые произведения</div></div><button class="btn" data-action="go-plan">${uiIcon("calendar", 16)} План</button></div>
  <div id="continue-list"><div class="loading" role="status">Загружаем…</div></div>
  ${state.items.some((item) => item.status === "completed") ? `<section class="section">${sectionHead("Недавно завершено", "go-completed")}${horizontalCards(state.items.filter((item) => item.status === "completed").slice(0, 6))}</section>` : ""}`;
  const list = document.getElementById("continue-list");
  let entries = [];
  let error = "";
  try {
    entries = ((await api.getContinueItems()) || []).filter(({ item }) => !["completed", "dropped", "deferred"].includes(item.status));
  } catch (err) {
    error = errorMessage(err, "Не удалось загрузить список");
  }
  if (!list?.isConnected) return;
  if (error) {
    list.innerHTML = `<div class="empty-state"><strong>${esc(error)}</strong><button class="btn btn-small" data-action="retry-continue">Повторить</button></div>`;
    return;
  }
  if (!entries.length) {
    state.continueEntries = [];
    list.innerHTML = `<div class="empty-state"><div class="empty-icon">${uiIcon("play", 28)}</div><strong>Пока нечего продолжать</strong><p>Когда начнёшь смотреть или читать что-то из библиотеки, оно появится здесь.</p><button class="btn btn-primary btn-small" data-action="go-library">Открыть полку</button></div>`;
    return;
  }
  state.continueEntries = entries;
  list.innerHTML = `<div class="progress-list">${entries
    .map(continueRow)
    .join("")}</div>`;
}

// Строка раздела «Продолжить» (Этап B): честный прогресс, дата последнего
// взаимодействия и быстрые действия. Завершённые и брошенные сюда не попадают.
function continueRow(entry) {
  const item = entry.item;
  const pct = entry.progressPercent;
  const when = entry.lastInteractionAt
    ? new Date(entry.lastInteractionAt)
    : null;
  const whenText =
    when && !isNaN(when.getTime())
      ? when.toLocaleDateString("ru-RU", {
          day: "numeric",
          month: "short",
        })
      : "";
  const bar = pct != null ? Math.max(0, Math.min(100, pct)) : null;
  return `<article class="progress-row continue-row" data-id="${esc(item.id)}">
    <div class="cover">${coverPreview(item)}</div>
    <div class="progress-info">
      <b>${esc(item.title)}</b>
      <small>${esc(entry.progressSummary)}</small>
      ${bar == null ? "" : `<div class="continue-progress" role="progressbar" aria-label="Прогресс" aria-valuenow="${bar}"><i style="width:${bar}%"></i></div>`}
      <small class="continue-when">${[whenText, pct != null ? `${pct}%` : ""].filter(Boolean).join(" · ")}</small>
    </div>
    <div class="continue-actions">
      <button class="btn btn-primary btn-small" data-action="continue-item" data-id="${esc(item.id)}" title="Продолжить">Продолжить</button>
      <button class="btn btn-small" data-action="detail" data-id="${esc(item.id)}">Прогресс</button>
      <details class="continue-menu">
        <summary class="btn btn-small" aria-label="Ещё действия для произведения «${esc(item.title)}»">Ещё</summary>
        <div class="continue-menu-actions">
          <button class="btn btn-small" data-action="complete-item" data-id="${esc(item.id)}">Завершить</button>
          <button class="btn btn-small" data-action="snooze-item" data-id="${esc(item.id)}">Отложить</button>
          <button class="btn btn-small btn-danger" data-action="drop-item" data-id="${esc(item.id)}">Бросить</button>
        </div>
      </details>
    </div>
  </article>`;
}
const REC_HISTORY_KINDS = {
  shown: "Предложено",
  refreshed: "Подборка обновлена",
  chosen: "Выбрано",
  skipped: "Пропущено",
  started: "Начато",
  completed: "Завершено",
};
async function renderRecHistory() {
  state.recHistoryLoading = true;
  state.recHistoryError = "";
  renderRecHistoryMarkup();
  try {
    state.recHistory = await api.getRecommendationHistory(300);
  } catch (err) {
    state.recHistoryError = errorMessage(err, "Не удалось загрузить историю");
    state.recHistory = [];
  }
  state.recHistoryLoading = false;
  if (state.page === "recHistory") renderRecHistoryMarkup();
}
function renderRecHistoryMarkup() {
  const days = Number(state.preferences.recommendationHistoryDays ?? 90);
  const entries = state.recHistory;
  const rows = entries
    .map((e) => {
      const label = REC_HISTORY_KINDS[e.kind] || e.kind;
      const date = new Date(e.at);
      const when = isNaN(date.getTime())
        ? e.at
        : date.toLocaleString("ru-RU", {
            day: "numeric",
            month: "short",
            hour: "2-digit",
            minute: "2-digit",
          });
      const title = e.itemTitle
        ? `<button type="button" class="text-link" data-action="detail" data-id="${esc(e.itemId)}">${esc(e.itemTitle)}</button>`
        : `<b>${esc(label)}</b>`;
      const reason = e.reason ? `<small>${esc(e.reason)}</small>` : "";
      const score =
        e.score != null ? `<span class="chip active">${e.score}</span>` : "";
      return `<div class="setting-row"><div>${title}<small>${esc(label)} · ${esc(when)}</small>${reason}</div>${score}</div>`;
    })
    .join("");
  view.innerHTML = `<div class="page-header"><div><h1 class="page-title">История рекомендаций</h1><div class="page-caption">Что советник предлагал и что ты решил — данные остаются локально</div></div><button class="btn btn-small" data-action="go-profile">Профиль</button></div>
  <div class="settings-group"><h3>Хранение</h3><div class="setting-row"><div>Срок хранения<small>Старые показы и обновления подборки убираются автоматически</small></div><select id="rec-retention" aria-label="Срок хранения истории">${[30, 90, 180, 365, 0].map((v) => `<option value="${v}" ${days === v ? "selected" : ""}>${v === 0 ? "Бессрочно" : `${v} дней`}</option>`).join("")}</select></div><div class="setting-row"><div>Очистить историю<small>Удалить показы и обновления подборки; оценки и прогресс останутся</small></div><button class="btn btn-small btn-danger" data-action="clear-rec-history">Очистить</button></div></div>
  ${
    state.recHistoryLoading
      ? `<div class="loading" role="status">Загружаем историю…</div>`
      : state.recHistoryError
        ? `<div class="empty-state"><strong>${esc(state.recHistoryError)}</strong><button class="btn btn-small" data-action="retry-rec-history">Повторить</button></div>`
        : entries.length
          ? `<div class="settings-group"><h3>События</h3>${rows}</div>`
          : `<div class="empty-state"><div class="empty-icon">${uiIcon("book", 28)}</div><strong>История пока пуста</strong><p>Здесь появятся предложения советника и твои решения по ним.</p></div>`
  }`;
}
function restoreSettingFocus(button) {
  const { action, value } = button.dataset;
  const replacement = [...view.querySelectorAll(`[data-action="${action}"]`)]
    .find((element) => element.dataset.value === value);
  replacement?.focus({ preventScroll: true });
}

function renderProfile() {
  const expanded = new Set([...view.querySelectorAll(".preferences[open]")].map(d => d.dataset.key));
  const previous = document.activeElement;
  const restore = view.contains(previous) && previous.dataset.action
    ? [previous.dataset.action, previous.dataset.value] : null;
  const scope = state.prefTypeScope || "all";
  const typeGenres = state.preferences.typeGenres || {};
  const scopePrefs = typeGenres[scope] || {};
  const disliked =
    scope === "all"
      ? state.preferences.dislikedGenres || []
      : scopePrefs.disliked || [];
  const weights = state.preferences.recommendationWeights || {};
  const genres = [
    "Фантастика",
    "Фэнтези",
    "Детектив",
    "Драма",
    "Комедия",
    "Приключения",
    "Триллер",
    "История",
    "Анимация",
  ];
  const selected = scope === "all" ? state.preferences.favoriteGenres || [] : scopePrefs.liked || [];
  view.innerHTML = `<header class="page-header"><div><h1 class="page-title">Настройки</h1><p class="page-caption">${state.isDemo ? "Демонстрационная медиатека" : "Локальная медиатека"}</p></div></header>
  <div class="settings-group"><div class="setting-row"><label for="theme-select">Тема приложения</label><select id="theme-select">${filterOptions(Object.entries(themes), theme)}</select></div></div>
  <details class="preferences" data-key="genres" ${expanded.has("genres") ? "open" : ""}><summary>Жанровые предпочтения</summary>
  <div class="settings-group"><div class="chip-row">${[
    ["all", "Все типы"],
    ["book", "Книги"],
    ["movie", "Фильмы"],
    ["series", "Сериалы"],
    ["anime", "Аниме"],
    ["manga", "Манга"],
    ["game", "Игры"],
    ["video", "Видео"],
  ]
    .map(
      ([v, l]) =>
        `<button class="chip ${(state.prefTypeScope || "all") === v ? "active" : ""}" data-action="pref-type" data-value="${v}" aria-pressed="${scope === v}">${l}</button>`,
    )
    .join("")}</div>
  <div class="pref-label">Любимые жанры</div><div class="chip-row pref-genres">${genres.map((g) => `<button class="chip ${selected.includes(g) ? "active" : ""}" data-action="genre-toggle" data-value="${esc(g)}" aria-pressed="${selected.includes(g)}">${esc(g)}</button>`).join("")}</div>
  <div class="pref-disliked"><div class="pref-label">Нежелательные жанры</div><div class="chip-row">${genres.map((g) => `<button class="chip ${(disliked || []).includes(g) ? "active" : ""}" data-action="dislike-genre-toggle" data-value="${esc(g)}" aria-pressed="${disliked.includes(g)}">${esc(g)}</button>`).join("")}</div></div>
  <div class="section-sub pref-note">Настрой жанры отдельно для книг, кино и игр или выбери «Все типы» для всей полки.</div></div>
  </details>
  <details class="preferences" data-key="recs" ${expanded.has("recs") ? "open" : ""}><summary>Настройка подборки</summary>
  <div class="settings-group"><h3>Рекомендации</h3><div class="setting-row"><div>Учитывать время суток<small>Вечер, день, утро и ночь влияют на подборку</small></div><input class="switch" type="checkbox" aria-label="Учитывать время суток" data-setting="useTimeOfDay" ${state.preferences.useTimeOfDay !== false ? "checked" : ""}></div><div class="setting-row"><div>Событийные календари<small>Новый год, Хэллоуин, лето и личные события — по датам и библиотеке</small></div><input class="switch" type="checkbox" aria-label="Событийные календари" data-setting="seasonalCalendar" ${state.preferences.seasonalCalendar !== false ? "checked" : ""}></div><div class="setting-row"><div>История рекомендаций<small>Что предлагалось, по каким причинам и что ты решил</small></div><button class="btn btn-small" data-action="open-rec-history">Открыть</button></div></div>
  <div class="settings-group"><h3>Что влияет на подборку</h3><div class="form-grid">${[
    ["genre", "Жанры"],
    ["history", "История"],
    ["time", "Время"],
    ["favoriteType", "Любимый тип"],
    ["priority", "Приоритет"],
    ["mood", "Настроение"],
  ]
    .map(
      ([key, label]) =>
        `<div class="field"><label for="weight-${key}">${label}</label><select id="weight-${key}" data-weight="${key}">${[
          ["0.5", "Ниже"],
          ["1", "Обычный"],
          ["1.5", "Выше"],
        ]
          .map(
            ([v, l]) =>
              `<option value="${v}" ${String(weights[key] ?? 1) === v ? "selected" : ""}>${l}</option>`,
          )
          .join("")}</select></div>`,
    )
    .join(
      "",
    )}</div><div class="section-sub" style="margin-top:6px">Изменения применяются сразу.</div></div>
  </details>
  <details class="preferences" data-key="hidden" ${expanded.has("hidden") ? "open" : ""}><summary>Скрытые из рекомендаций</summary>
  <div class="settings-group" id="hidden-list"><div class="section-sub">Загружаем…</div></div>
  </details>
  <details class="preferences" data-key="tags" ${expanded.has("tags") ? "open" : ""}><summary>Теги</summary>
  <div class="settings-group">${state.tags.length ? state.tags.map((tag) => `<div class="setting-row"><div>${esc(tag.name)}<small>${itemCount(tag.count)}</small></div><div class="detail-actions" style="margin:0;gap:5px"><button class="btn btn-small" data-action="rename-tag" data-value="${esc(tag.name)}">Переименовать</button><button class="btn btn-small btn-danger" data-action="delete-tag" data-value="${esc(tag.name)}">Удалить</button></div></div>`).join("") : '<div class="section-sub">Теги появятся, когда ты добавишь их произведениям. Теги можно создавать свободно в форме произведения.</div>'}<div class="section-sub" style="margin-top:7px">Переименование и удаление меняют тег во всех произведениях сразу.</div></div>
  </details>
  <details class="preferences" data-key="stats" ${expanded.has("stats") ? "open" : ""}><summary>Статистика</summary>
  <div class="settings-group"><div class="setting-row"><div>Что ты смотрел и читал<small>Завершения, жанры, известное время, итог года</small></div><button class="btn btn-small" data-action="go-stats">Открыть</button></div></div>
  </details>
  <details class="preferences" data-key="data" ${expanded.has("data") ? "open" : ""}><summary>Данные</summary>
  <div class="settings-group"><div class="setting-row" id="repair-covers-row" hidden><div>Обложки не восстановились<small>Файлов обложек нет на диске — скачаем заново из источников</small></div><button class="btn btn-small" data-action="repair-covers" id="repair-covers-btn">Восстановить</button></div><div class="setting-row"><div>Резервная копия<small>Экспортируй библиотеку и предпочтения в JSON</small></div><button class="btn btn-small" data-action="export">Экспорт</button></div><div class="setting-row"><div>Восстановить данные<small>Загрузить резервную копию KnigaY</small></div><button class="btn btn-small" data-action="import">Импорт</button></div><input id="backup-file" type="file" accept=".json,application/json" hidden></div>
  </details>
  <details class="preferences" data-key="updates" ${expanded.has("updates") ? "open" : ""}><summary>Обновления</summary>
  <div class="settings-group"><div class="setting-row"><div>Проверить обновления<small>Новая версия скачивается, ставится сама, и приложение перезапустится</small></div><button class="btn btn-small" data-action="check-updates" id="check-updates-btn">Проверить</button></div><div class="section-sub" id="update-status" style="margin-top:5px">Обновления подписаны и проверяются автоматически</div></div>
  </details>
  <p class="section-sub">Данные хранятся локально.</p>`;
  labelFields(view);
  updateRepairCoversRow();
  void loadHiddenList();
  if (restore) {
    [...view.querySelectorAll("[data-action]")].find(el =>
      el.dataset.action === restore[0] && el.dataset.value === restore[1])?.focus({preventScroll:true});
  }
}

// Скрытые из рекомендаций («не показывать повторно») с возможностью вернуть.
async function loadHiddenList() {
  const box = document.getElementById("hidden-list");
  if (!box) return;
  try {
    const hidden = (await api.getHiddenItems()) || [];
    if (!hidden.length) {
      box.innerHTML = `<div class="section-sub">Скрытых записей нет. Скрыть можно из карточки произведения («Не показывать»).</div>`;
      return;
    }
    const rows = hidden
      .map((id) => {
        const item = getItem(id);
        return item
          ? `<div class="setting-row"><div>${esc(item.title)}</div><button class="btn btn-small" data-action="unhide-item" data-id="${esc(id)}">Вернуть</button></div>`
          : "";
      })
      .join("");
    box.innerHTML = `${rows}`;
  } catch {
    if (box.isConnected) box.innerHTML = '<div class="section-sub">Не удалось загрузить список.</div>';
  }
}

// Строка «Обложки не восстановились» в профиле: видна, только если
// среди открытых обложек есть битые, которые можно перекачать
// (записи с внешним ID провайдера). Ремонт — реальные запросы к источникам.
function updateRepairCoversRow() {
  const row = document.getElementById("repair-covers-row");
  if (!row) return;
  const broken = state.items.filter(
    (item) => brokenCoverIds.has(item.id) && canRefetchCover(item),
  );
  const button = document.getElementById("repair-covers-btn");
  if (!broken.length) {
    row.hidden = true;
    return;
  }
  row.hidden = false;
  if (button) {
    button.textContent = state.repairingCovers
      ? "Обновляем…"
      : `Восстановить (${broken.length})`;
    button.disabled = Boolean(state.repairingCovers);
  }
}

async function repairCovers() {
  if (state.repairingCovers) return;
  const targets = state.items.filter(
    (item) => brokenCoverIds.has(item.id) && canRefetchCover(item),
  );
  if (!targets.length) {
    notify("Сломанных обложек не найдено");
    return;
  }
  state.repairingCovers = true;
  updateRepairCoversRow();
  let repaired = 0;
  for (const item of targets) {
    try {
      const outcome = await api.refetchItemCover(item.id);
      // Обложка реально перекачана из источника → запись больше не битая.
      // Путь кеша детерминирован по URL и мог совпасть со старым, поэтому
      // ориентируемся на refreshed, а не на изменение пути.
      if (outcome?.refreshed) {
        repaired += 1;
        brokenCoverIds.delete(item.id);
      }
    } catch {
      // Источник недоступен — запись пропускается, остальные продолжаются.
    }
  }
  state.repairingCovers = false;
  await refresh();
  // Пользователь мог уйти с профиля во время перекачки — тогда
  // перерисовываем только данные, без принудительной навигации.
  if (state.page === "profile") renderProfile();
  notify(
    repaired === targets.length
      ? `Обложки восстановлены: ${repaired}`
      : `Восстановлено обложек: ${repaired} из ${targets.length}`,
  );
}

let modalOpener;
let fieldId = 0;

function labelFields(container) {
  for (const field of container.querySelectorAll(".field")) {
    const label = field.querySelector(":scope > label:first-child");
    if (!label || label.htmlFor || label.querySelector("input")) continue;
    const input = field.querySelector(":scope > input, :scope > select, :scope > textarea, :scope > div > input");
    if (!input) continue;
    if (!input.id) input.id = `field-${++fieldId}`;
    label.htmlFor = input.id;
  }
}

function openModal(html, className = "") {
  if (!state.modal) modalOpener = document.activeElement;
  if (state.selectedItem && className !== "detail-modal") {
    void progressAutoSave.flush();
    state.selectedItem = null;
  }
  modalRoot.innerHTML = `<div class="modal-backdrop show" data-action="backdrop-close"><div class="modal ${className}" role="dialog" aria-modal="true" aria-labelledby="dialog-title" tabindex="-1">${html}</div></div>`;
  const dialog = modalRoot.querySelector(".modal");
  const heading = dialog.querySelector(".modal-head h2");
  if (heading) heading.id = "dialog-title";
  else dialog.removeAttribute("aria-labelledby");
  dialog.querySelector(".close-btn")?.setAttribute("aria-label", "Закрыть");
  labelFields(dialog);
  state.modal = "open";
  for (const region of [appBar, workspaceNav, view]) region.inert = true;
  (dialog.querySelector("[autofocus]") || dialog).focus({ preventScroll: true });
}

function closeModal() {
  if (!state.modal) return;
  void progressAutoSave.flush();
  if (state.catalogSearchTimer) clearTimeout(state.catalogSearchTimer);
  state.catalogSearchTimer = null;
  state.catalogSearchSequence += 1;
  state.catalogSearchLoading = false;
  state.catalogProvidersDone = [];
  modalRoot.innerHTML = "";
  state.modal = null;
  state.selectedItem = null;
  state.modalCalendar = null;
  state.rating = 0;
  for (const region of [appBar, workspaceNav, view]) region.inert = false;
  if (modalOpener?.isConnected) modalOpener.focus({ preventScroll: true });
  else view.focus({ preventScroll: true });
  modalOpener = null;
}
function openAdd(prefill = null) {
  state.draft = prefill ? { ...prefill } : null;
  state.modalTab = prefill ? "manual" : "catalog";
  if (state.catalogSearchTimer) clearTimeout(state.catalogSearchTimer);
  state.catalogSearchTimer = null;
  state.catalogSearchSequence += 1;
  state.catalogResults = [];
  state.catalogQuery = "";
  state.catalogType = "all";
  state.catalogSearchError = "";
  state.catalogSearchLoading = false;
  state.catalogProvidersDone = [];
  renderAddModal();
}
function catalogResultsMarkup() {
  const results = state.catalogResults || [];
  if (results.length) {
    return results
      .map((x, i) => {
        // Оригинальное название рядом с русским: выдача разных
        // источников смешивает языки — дублирующая строка помогает
        // узнать нужное произведение (жалоба №5).
        const original =
          x.originalTitle && x.originalTitle !== x.title
            ? `<small class="catalog-original">${esc(x.originalTitle)}</small>`
            : "";
        return (
          '<article class="catalog-result-card">' +
          coverPreview(x, "catalog-cover") +
          '<div class="catalog-result-info"><b>' +
          esc(x.title) +
          "</b>" +
          original +
          "<small>" +
          esc(
            [typeLabel(x.type), x.year, (x.genres || []).slice(0, 2).join(", ")]
              .filter(Boolean)
              .join(" · "),
          ) +
          '</small><small class="catalog-source">' +
          esc(providerLabel(x.provider)) +
          '</small></div><button type="button" class="btn btn-primary btn-small" data-action="catalog-add" data-index="' +
          i +
          '">Добавить</button></article>'
        );
      })
      .join("");
  }
  if (state.catalogSearchLoading)
    return '<div class="catalog-status">Ищем в каталогах…</div>';
  if (state.catalogSearchError) {
    return (
      '<div class="catalog-status catalog-status-error">' +
      esc(state.catalogSearchError) +
      "</div>"
    );
  }
  if (state.catalogQuery.trim().length >= 2) {
    return '<div class="catalog-status">Ничего не найдено. Попробуй другое название — или добавь вручную, книга/тайтл может просто не быть в каталоге.</div>';
  }
  return '<div class="catalog-status">Введи название или вставь ссылку на произведение.</div>';
}
// Релевантность выдачи: точное совпадение → совпадение с начала
// названия → все слова запроса в названии → хотя бы одно слово →
// остальное. Партии источников приходят по мере готовности, и без
// сортировки «мусор» первого ответившего висит сверху (жалоба №4:
// «при поиске ведьмак 3 мне выдаёт вообще не ведьмак 3»). Зеркало
// sort_catalog_results из Rust, уточнённое пословным рангом.
function catalogTitleRank(item, normalizedQuery) {
  const title = String(item.title || "")
    .trim()
    .toLocaleLowerCase("ru");
  const original = String(item.originalTitle || item.original_title || "")
    .trim()
    .toLocaleLowerCase("ru");
  if (!title) return 4;
  if (title === normalizedQuery || (original && original === normalizedQuery))
    return 0;
  if (
    title.startsWith(normalizedQuery) ||
    (original && original.startsWith(normalizedQuery))
  )
    return 1;
  const words = normalizedQuery
    .split(/\s+/)
    .filter((w) => w.replace(/\W/g, "").length >= 3);
  const haystack = title + " " + original;
  if (!words.length) return 4;
  const hits = words.filter((w) => haystack.includes(w)).length;
  if (hits === words.length) return 2;
  if (hits > 0) return 3;
  return 4;
}
function sortCatalogResultsForDisplay(results, query) {
  const normalized = String(query || "")
    .trim()
    .toLocaleLowerCase("ru");
  if (!normalized) return [...(results || [])];
  return [...(results || [])].sort(
    (a, b) => catalogTitleRank(a, normalized) - catalogTitleRank(b, normalized),
  );
}
function updateCatalogResults() {
  const target = modalRoot.querySelector(".catalog-results");
  if (target) {
    state.catalogResults = sortCatalogResultsForDisplay(
      state.catalogResults,
      state.catalogQuery,
    );
    // Результаты приходят потоково: если пользователь уже скроллит выдачу,
    // новая партия не должна сбрасывать его прокрутку наверх.
    const keepScroll = target.scrollTop;
    target.innerHTML = catalogResultsMarkup();
    target.scrollTop = keepScroll;
  }
}
function renderAddModal() {
  const d = state.draft || {};
  const resultCards = catalogResultsMarkup();
  const manual =
    '<form id="item-form"><div class="form-grid"><div class="field full"><label>Название *</label><input name="title" required maxlength="180" value="' +
    esc(d.title || "") +
    '" placeholder="Название произведения"></div><div class="field"><label>Тип *</label><select name="type" required>' +
    Object.entries(TYPE_LABELS)
      .map(
        ([v, l]) =>
          '<option value="' +
          v +
          '" ' +
          ((d.type || "movie") === v ? "selected" : "") +
          ">" +
          l +
          "</option>",
      )
      .join("") +
    '</select></div><div class="field"><label>Год</label><input name="year" type="number" min="1800" max="2100" value="' +
    esc(d.year || "") +
    '"></div><div class="field" data-season-field style="' +
    (["series", "anime"].includes(d.type || "movie") ? "" : "display:none") +
    '"><label>Сезон</label><input name="season" type="number" min="1" step="1" value="' +
    esc(d.season || d.progress?.season || "") +
    '" placeholder="Например: 3"></div><div class="field"><label>Продолжительность, мин.</label><input name="runtime" type="number" min="1" value="' +
    esc(d.runtime || "") +
    '"></div><div class="field"><label>Страниц, глав или серий</label><input name="length" type="number" min="1" value="' +
    esc(d.pages || d.totalChapters || d.totalEpisodes || "") +
    '"></div><div class="field full"><label>Жанры</label><input name="genres" value="' +
    esc((d.genres || []).join(", ")) +
    '"></div><div class="field full"><label>Теги (необязательно)</label><input name="tags" value="' +
    esc((d.tags || []).join(", ")) +
    '"></div><div class="field full"><label>Обложка</label><input name="cover" value="' +
    esc(d.cover || "") +
    '"></div><div class="field full"><label>Ссылка на источник</label><input name="sourceUrl" value="' +
    esc(d.sourceUrl || "") +
    '"></div><div class="field full"><label>Описание / заметка</label><textarea name="description">' +
    esc(d.description || "") +
    '</textarea></div><div class="field"><label>Приоритет</label><select name="priority"><option value="1" ' +
    (d.priority === 1 ? "selected" : "") +
    '>Обычный</option><option value="2" ' +
    (!d.priority || d.priority === 2 ? "selected" : "") +
    '>Повышенный</option><option value="3" ' +
    (d.priority === 3 ? "selected" : "") +
    '>Очень хочу</option></select></div><div class="field"><label>Статус</label><select name="status">' +
    Object.entries(STATUS_LABELS)
      .map(
        ([v, l]) =>
          '<option value="' +
          v +
          '" ' +
          ((d.status || "want") === v ? "selected" : "") +
          ">" +
          l +
          "</option>",
      )
      .join("") +
    '</select></div></div><div class="form-actions"><button type="button" class="btn" data-action="' + (d.id ? 'close-modal">Отмена' : 'back-catalog">Назад к поиску') + '</button><button class="btn btn-primary" type="submit">' +
    (d.id ? "Сохранить" : "Добавить") +
    "</button></div></form>";
  const catalogTypes = [
    ["all", "Всё"],
    ["movie", "Фильмы"],
    ["series", "Сериалы"],
    ["anime", "Аниме"],
    ["manga", "Манга"],
    ["book", "Книги"],
    ["game", "Игры"],
  ];
  const typeChips =
    '<div class="filter-line catalog-type-row">' +
    catalogTypes
      .map(
        ([v, l]) =>
          '<button type="button" class="select-filter ' +
          (state.catalogType === v ? "active" : "") +
          '" data-action="catalog-type" data-value="' +
          v +
          '">' +
          l +
          "</button>",
      )
      .join("") +
    "</div>";
  const catalog =
    '<form id="catalog-search-form"><div class="catalog-search-form"><div class="field"><label for="catalog-query">Название или ссылка</label><input id="catalog-query" name="query" value="' +
    esc(state.catalogQuery) +
    '" placeholder="Например, название книги или ссылка Steam" autocomplete="off" autofocus></div>' +
    typeChips +
    '</div><div class="catalog-results">' +
    resultCards +
    '</div><div class="form-actions"><button type="button" class="btn" data-action="manual-add">Добавить вручную</button></div></form>';
  openModal(
    '<div class="modal-head"><h2>' +
      // В заголовке не повторяем имя приложения: «добавить в KnigaY»
      // в окне самого KnigaY — лишние слова (жалоба №3).
      (d.id ? "Изменить произведение" : "Добавить произведение") +
      '</h2><button class="close-btn" data-action="close-modal"></button></div>' +
      (state.modalTab === "manual" ? manual : catalog),
  );
}
function openDetail(item) {
  if (!item) return;
  if (item.id !== state.selectedItem?.id) void progressAutoSave.flush();
  state.selectedItem = item;
  state.rating = Number(item.rating || 0);
  const progress = item.progress || {};
  let progressFields = "";
  if (item.type === "series")
    progressFields = `<div class="form-grid" style="margin-top:10px"><div class="field"><label>Сезон</label><input id="progress-season" type="number" min="1" value="${esc(progress.season || 1)}"></div><div class="field"><label>Серия</label><input id="progress-episode" type="number" min="1" value="${esc(progress.episode || 1)}"></div><div class="field"><label>Просмотрено серий всего</label><input id="progress-episodes-watched" type="number" min="0" value="${esc(progress.episodesWatched || 0)}"></div></div>`;
  else if (item.type === "anime")
    progressFields = `<div class="form-grid" style="margin-top:10px"><div class="field"><label>Сезон</label><input id="progress-season" type="number" min="1" value="${esc(progress.season || 1)}"></div><div class="field"><label>Серия</label><input id="progress-episode" type="number" min="1" value="${esc(progress.episode || 1)}"></div></div><label class="check-row" style="margin-top:8px"><input id="progress-season-completed" type="checkbox" ${progress.seasonCompleted ? "checked" : ""}> Текущий сезон завершён</label>`;
  else if (item.type === "manga")
    progressFields = `<div class="form-grid" style="margin-top:10px"><div class="field"><label>Глава</label><input id="progress-chapter" type="number" min="0" value="${esc(progress.chapter || 0)}"></div><div class="field"><label>Том</label><input id="progress-volume" type="number" min="0" value="${esc(progress.volume || 0)}"></div></div>`;
  else if (item.type === "book")
    progressFields = `<div class="form-grid" style="margin-top:10px"><div class="field"><label>Страница</label><input id="progress-page" type="number" min="0" value="${esc(progress.page || 0)}"></div><div class="field"><label>Процент</label><input id="progress-percent" type="number" min="0" max="100" value="${esc(progress.percent || 0)}"></div></div>`;
  else if (item.type === "movie")
    progressFields = `<div class="form-grid" style="margin-top:10px"><label class="check-row"><input id="progress-watched" type="checkbox" ${progress.watched ? "checked" : ""}> Просмотрен</label><div class="field"><label>Дата просмотра</label><input id="progress-watched-at" type="date" value="${esc(dateOnly(progress.watchedAt))}"></div><div class="field"><label>Повторные просмотры</label><input id="progress-replays" type="number" min="0" value="${esc(progress.replays || 0)}"></div></div>`;
  else if (item.type === "video")
    progressFields = `<label class="check-row" style="margin-top:10px"><input id="progress-watched" type="checkbox" ${progress.watched ? "checked" : ""}> Просмотрено</label><div class="field" style="margin-top:8px"><label>Дата просмотра</label><input id="progress-watched-at" type="date" value="${esc(dateOnly(progress.watchedAt))}"></div><div class="field" style="margin-top:8px"><label>Заметка</label><textarea id="progress-note" placeholder="Что это было">${esc(progress.note || "")}</textarea></div>`;
  else if (item.type === "game")
    progressFields = `<div class="form-grid" style="margin-top:10px"><div class="field"><label>Статус прохождения</label><select id="progress-play-status">${[
      "not_started",
      "playing",
      "on_hold",
      "completed",
      "abandoned",
      "completed_100",
    ]
      .map((v) => {
        const labels = {
          not_started: "Не начата",
          playing: "Проходится",
          on_hold: "Приостановлена",
          completed: "Пройдена",
          abandoned: "Заброшена",
          completed_100: "Пройдена на 100%",
        };
        return `<option value="${v}" ${(progress.playStatus || "playing") === v ? "selected" : ""}>${labels[v]}</option>`;
      })
      .join(
        "",
      )}</select></div><div class="field"><label>Часов (примерно)</label><input id="progress-hours" type="number" min="0" step="0.5" value="${esc(progress.hoursPlayed ?? "")}"></div><div class="field"><label>Начата</label><input id="progress-started-at" type="date" value="${esc(dateOnly(progress.startedAt))}"></div><div class="field"><label>Завершена</label><input id="progress-completed-at" type="date" value="${esc(dateOnly(progress.completedAt))}"></div></div><div class="field" style="margin-top:8px"><label>Заметка о прогрессе</label><textarea id="progress-note" placeholder="Где ты сейчас в игре">${esc(progress.note || "")}</textarea></div>`;
  openModal(`<div class="modal-head"><h2>${esc(item.title)}</h2><button class="close-btn" data-action="close-modal"></button></div>
  <div class="detail-layout"><div class="detail-cover">${coverPreview(item, "detail-cover-image")}</div><div><div class="detail-meta">${esc(metadata(item))}</div>${item.originalTitle && item.originalTitle !== item.title ? `<p class="detail-meta">${esc(item.originalTitle)}</p>` : ""}${item.description ? `<p class="detail-desc">${esc(item.description)}</p>` : ""}<div class="tag-list">${(item.genres || []).map((g) => `<span class="tag">${esc(g)}</span>`).join("")}${(item.tags || []).map((t) => `<span class="tag" style="opacity:.8">#${esc(t)}</span>`).join("")}</div><div class="modal-note">Статус: ${esc(statusLabel(item.status))}${item.rating ? ` · Твоя оценка: ${item.rating}/10` : ""}</div></div></div>
  <div class="detail-actions"><button class="btn btn-primary" data-action="start-item" data-id="${esc(item.id)}">${item.status === "in_progress" ? "Продолжить" : "Начать"}</button><button class="btn" data-action="complete-item" data-id="${esc(item.id)}">Завершить</button><button class="btn" data-action="snooze-item" data-id="${esc(item.id)}">Отложить</button><button class="btn" data-action="skip-item" data-id="${esc(item.id)}">Не сейчас</button></div>
  ${progressFields ? `<section class="settings-group"><h3>Прогресс</h3><p class="section-sub">Изменения сохраняются автоматически.</p>${progressFields}</section>` : ""}
  <details class="detail-section"><summary>Рекомендации и длительность</summary>
  <div class="settings-group"><div class="chip-row">
    <button class="chip" data-action="feedback" data-kind="liked" data-id="${esc(item.id)}">Понравилось</button>
    <button class="chip" data-action="feedback" data-kind="disliked" data-id="${esc(item.id)}">Не понравилось</button>
    <button class="chip" data-action="feedback" data-kind="want_later" data-id="${esc(item.id)}">Хочу позже</button>
    <button class="chip" data-action="feedback" data-kind="dislike_similar" data-id="${esc(item.id)}">Не предлагать подобное</button>
    <button class="chip" data-action="feedback" data-kind="hidden" data-id="${esc(item.id)}">Не показывать</button>
  </div><div class="section-sub" style="margin-top:6px">Обратная связь влияет на будущие рекомендации по этому жанру и типу.</div>
  ${(item.estimatedMinutes || 0) > 0 || ["book", "manga", "game"].includes(item.type) ? `<div class="form-grid" style="margin-top:8px"><div class="field"><label>Моя оценка длительности, мин</label><div style="display:flex;gap:6px"><input id="est-minutes" type="number" min="0" step="5" value="${esc(item.estimatedMinutes || "")}" placeholder="напр. 40"><button class="btn btn-small" data-action="est-minutes-save" data-id="${esc(item.id)}">ОК</button></div></div></div><div class="section-sub">Учитывается планировщиком для книг, манги и игр без фактической длительности.</div>` : ""}
  </div></details>
  <details class="detail-section"><summary>История прогресса и франшизы</summary><div class="settings-group" id="franchise-membership"><h3>Франшизы</h3><div class="section-sub">Загружаем…</div></div>
  <div class="settings-group" id="progress-history"><h3>История прогресса</h3><div class="section-sub">Загружаем…</div></div></details><div class="settings-group"><h3>Твоя оценка</h3><div class="rating-picker">${Array.from({ length: 10 }, (_, i) => `<button data-action="rating" data-value="${i + 1}" class="${state.rating === i + 1 ? "selected" : ""}">${i + 1}</button>`).join("")}</div><div class="field" style="margin-top:8px"><label>Личная заметка (необязательно)</label><textarea id="rating-note" placeholder="Что понравилось или запомнилось">${esc(item.ratingNote || "")}</textarea></div><button class="btn btn-primary btn-small" data-action="save-rating" data-id="${esc(item.id)}">Сохранить оценку</button></div>
  <div class="form-actions"><button class="btn" data-action="add-to-collection" data-id="${esc(item.id)}">В коллекцию</button><button class="btn" data-action="edit-item" data-id="${esc(item.id)}">Изменить</button>${canRefetchCover(item) ? `<button class="btn" data-action="refetch-cover" data-id="${esc(item.id)}" ${state.refetchingCover ? "disabled" : ""}>${state.refetchingCover ? "Обновляем…" : "Обновить обложку"}</button>` : ""}<button class="btn btn-danger" data-action="delete-item" data-id="${esc(item.id)}">Удалить</button></div>`, "detail-modal");
  void loadDetailExtras(item);
}

// Догрузка карточки: франшизы записи и история значимых изменений прогресса.
async function loadDetailExtras(item) {
  const membershipBox = document.getElementById("franchise-membership");
  const historyBox = document.getElementById("progress-history");
  try {
    const memberships = (await api.franchisesOfItem(item.id)) || [];
    const box = membershipBox;
    if (box?.isConnected) {
      box.innerHTML = `<h3>Франшизы</h3>${memberships.length ? memberships.map((f) => `<div class="setting-row"><div>${esc(f.title)}<small>${f.partCount} частей</small></div><button class="btn btn-small" data-action="go-franchise" data-id="${esc(f.id)}">Открыть</button></div>`).join("") : `<div class="section-sub">Франшизы не назначены.</div>`}`;
    }
  } catch {
    if (membershipBox?.isConnected) membershipBox.textContent = "Не удалось загрузить франшизы.";
  }
  try {
    const history = (await api.getProgressHistory(item.id)) || [];
    const box = historyBox;
    if (box?.isConnected) {
      box.innerHTML = `<h3>История прогресса</h3>${
        history.length
          ? history
              .slice(0, 8)
              .map((h) => {
                const to = h.to
                  ? Object.entries(h.to)
                      .map(([k, v]) => `${k}: ${v}`)
                      .join(", ")
                  : "";
                const when = new Date(h.changedAt).toLocaleString("ru-RU", {
                  day: "numeric",
                  month: "short",
                  hour: "2-digit",
                  minute: "2-digit",
                });
                return `<div class="setting-row"><div>${esc(to || "изменение")}</div><small>${esc(when)}</small></div>`;
              })
              .join("")
          : `<div class="section-sub">Пока изменений не было — они появятся при сохранении прогресса.</div>`
      }`;
    }
  } catch {
    if (historyBox?.isConnected) historyBox.textContent = "Не удалось загрузить историю прогресса.";
  }
}
function openAdvent(calendar = state.seasonal) {
  const cal = calendar;
  if (!cal?.active) {
    notify("Событийный календарь сейчас не активен");
    return;
  }
  state.modalCalendar = cal;
  const days = (cal.days || [])
    .map(
      (d) =>
        `<button class="${d.opened ? "open" : ""}" data-action="advent-day" data-slot="${d.slot}" ${d.locked ? "disabled" : ""} title="${d.locked ? "Откроется позже" : "Открыть день " + (d.slot + 1)}">${d.slot + 1}</button>`,
    )
    .join("");
  openModal(
    `<div class="modal-head"><h2>${esc(cal.eventName || "Событийный календарь")}</h2><button class="close-btn" data-action="close-modal"></button></div><div class="advent-modal-hero"><strong>${cal.days?.length || 0} дней события${cal.endDate ? ` · до ${esc(cal.endDate)}` : ""}</strong></div><p class="modal-note">${esc(cal.description || "Каждый день открывай одно произведение из своей библиотеки по теме события. Прошедшие дни остаются доступны.")}</p><div class="advent-calendar">${days}</div><div id="advent-picked"></div>`,
  );
}

async function handleClick(e) {
  const button = e.target.closest("[data-action]");
  if (!button) return;
  const action = button.dataset.action;
  const id = button.dataset.id;
  const item = id ? getItem(id) : null;
  try {
    if (action === "rail-back" || action === "rail-next") {
      const row = button.parentElement.querySelector(".horizontal-row");
      const step = row.children[1] ? row.children[1].offsetLeft - row.children[0].offsetLeft : row.clientWidth;
      const distance = step * Math.max(1, Math.floor(row.clientWidth / step));
      row.scrollBy({left: action === "rail-back" ? -distance : distance,
        behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth"});
    } else if (action === "toggle-tuning") {
      state.tuneOpen = !state.tuneOpen;
      button.setAttribute("aria-expanded", String(state.tuneOpen));
      document.getElementById("rec-options").hidden = !state.tuneOpen;
    } else if (action === "toggle-filters") {
      state.filtersOpen = !state.filtersOpen;
      button.setAttribute("aria-expanded", String(state.filtersOpen));
      document.getElementById("filter-panel").dataset.open = String(state.filtersOpen);
    } else if (action === "reset-options") {
      state.sort = "added";
      state.libraryType = state.libraryStatus = "all";
      state.query = "";
      renderLibrary();
      document.getElementById("library-search").focus();
    } else if (action === "retry") {
      await init();
    } else if (action === "check-updates") {
      const status = document.getElementById("update-status");
      const tauri = window.__TAURI__;
      if (!tauri || !tauri.updater) {
        if (status)
          status.textContent =
            "Обновления работают в приложении, не в браузерном предпросмотре";
        return;
      }
      button.disabled = true;
      if (status) status.textContent = "Проверяем…";
      try {
        const update = await tauri.updater.check();
        if (!update || !update.available) {
          if (status) status.textContent = "У тебя последняя версия";
          return;
        }
        if (status) status.textContent = "Скачиваем " + update.version + "…";
        await update.downloadAndInstall();
        if (status)
          status.textContent =
            "Версия " + update.version + " установлена — перезапускаемся";
        await new Promise((r) => setTimeout(r, 900));
        await tauri.process.relaunch();
      } catch (updateError) {
        if (status)
          status.textContent =
            "Не получилось: " +
            String((updateError && updateError.message) || updateError);
      } finally {
        button.disabled = false;
      }
    } else if (action === "go-library") {
      await navigate("library");
    } else if (action === "go-progress") {
      await navigate("progress");
    } else if (action === "go-profile") {
      await navigate("profile");
    } else if (action === "go-events") {
      await navigate("events");
    } else if (action === "go-plan") {
      await navigate("plan");
    } else if (action === "go-collections") {
      await navigate("collections");
    } else if (action === "go-stats") {
      await navigate("stats");
    } else if (action === "go-franchise") {
      closeModal();
      state.collectionPage = null;
      state.franchisePage = id;
      state.page = "franchise";
      await render();
    } else if (action === "go-completed") {
      state.libraryStatus = "completed";
      state.libraryType = "all";
      state.query = "";
      await navigate("library");
    } else if (action === "add") {
      openAdd();
    } else if (action === "search") {
      if (state.page !== "library" || state.collectionPage) await navigate("library");
      const search = document.getElementById("library-search");
      search?.focus();
      search?.select();
    } else if (action === "detail") {
      openDetail(item);
    }
    // Один жест = одна транзакционная команда backend (PROMPT §1):
    // статус, прогресс и событие записи атомарно на стороне Rust.
    else if (action === "choose" && item) {
      await api.chooseItem(item.id, { progress: item.progress || {} });
      await refresh();
      await render();
      notify("Добавлено в «Продолжить»");
    } else if (action === "refresh-recs") {
      const previousItemIds = state.recommendations.map((item) => item.id);
      await api.recordAction(null, "recommendations_refreshed", {
        context: currentContext(),
        previousItemIds,
      });
      if (state.page === "home") await renderHome();
    } else if (action === "cancel-recs") {
      cancelRecommendations();
    } else if (action === "retry-recs") {
      await loadRecommendations();
    } else if (action === "open-rec-history") {
      state.page = "recHistory";
      await render();
    } else if (action === "retry-rec-history") {
      await renderRecHistory();
    } else if (action === "clear-rec-history") {
      const ok = await confirmDialog(
        "Очистить историю рекомендаций? Оценки, прогресс и статусы не пострадают.",
        "Очистить",
      );
      if (!ok) return;
      try {
        await api.clearRecommendationHistory();
        await renderRecHistory();
        notify("История рекомендаций очищена");
      } catch (err) {
        notify(errorMessage(err, "Не удалось очистить историю"));
      }
    } else if (action === "clear-library-filters") {
      state.libraryType = "all";
      state.libraryStatus = "all";
      state.query = "";
      renderLibrary();
      document.getElementById("library-search")?.focus();
    } else if (action === "library-view") {
      state.libraryView = button.dataset.value;
      try { localStorage.setItem("knigay.shelfView", state.libraryView); } catch { /* Session only */ }
      for (const option of view.querySelectorAll("[data-action='library-view']")) {
        option.setAttribute("aria-pressed", String(option === button));
      }
      updateLibraryResults();
    } else if (action === "add-tab") {
      state.modalTab = button.dataset.value;
      renderAddModal();
    } else if (action === "close-modal") {
      closeModal();
    } else if (action === "catalog-search") {
      await catalogSearch();
    } else if (action === "catalog-add") {
      const found = state.catalogResults[Number(button.dataset.index)];
      if (!found) return;
      // Кандидат из метаданных произвольной страницы: сначала форма
      // предзаполнения — тип/год с обычного сайта угадываются, и
      // пользователь подтверждает их перед добавлением в библиотеку.
      if (found.provider === "web") {
        state.draft = {
          ...found,
          status: "want",
          priority: 2,
          _fromCatalog: true,
        };
        state.modalTab = "manual";
        renderAddModal();
        return;
      }
      // Сериалы и аниме открывают форму с полем «Сезон»: пользователь может
      // сразу указать, с какого сезона начинает смотреть (жалоба №8/№9 —
      // «хочу добавить 3 сезон и чтобы он сразу был 3»), а не добавлять
      // абстрактное произведение и потом дорабатывать прогресс.
      if (["series", "anime"].includes(found.type)) {
        state.draft = {
          ...found,
          status: "want",
          priority: 2,
          _fromCatalog: true,
        };
        state.modalTab = "manual";
        renderAddModal();
        return;
      }
      await addCatalogResult(button.dataset.index);
    } else if (action === "catalog-type") {
      // Чипы типа в поиске добавления: сужают выдачу нужному источнику —
      // «отдельный фильм» становится выбираемым, а не тонет в общем
      // списке (жалоба №11).
      state.catalogType = button.dataset.value;
      state.catalogResults = [];
      state.catalogSearchError = "";
      renderAddModal();
      const query = state.catalogQuery.trim();
      if (query.length >= 2) void catalogSearch(query);
    } else if (action === "manual-add") {
      state.modalTab = "manual";
      state.draft = null;
      renderAddModal();
    } else if (action === "back-catalog") {
      state.modalTab = "catalog";
      state.draft = null;
      renderAddModal();
    }
    // Выбор результата каталога: форма предзаполняется, но метаданные
    // провайдера (provider, providerId, sourceUrl, originalTitle) сохраняются
    // в draft и уходят в create_item_from_catalog (PROMPT §4).
    else if (action === "catalog-pick") {
      const x = state.catalogResults[Number(button.dataset.index)];
      if (x) {
        state.draft = { ...x, status: "want", priority: 2, _fromCatalog: true };
        state.modalTab = "manual";
        renderAddModal();
      }
    } else if (action === "start-item" && item) {
      await progressAutoSave.flush();
      const latest = getItem(item.id) || item;
      const defaults = { series: { season: 1, episode: 1 }, anime: { season: 1, episode: 1 }, manga: { chapter: 0 }, book: { page: 0 } };
      await api.startItem(item.id, { progress: latest.progress || defaults[item.type] });
      await afterItemChange();
      notify("Перемещено в «Продолжить»");
    } else if (action === "continue-item" && item) {
      const extra = {};
      if (["series", "anime"].includes(item.type))
        extra.progress = item.progress || { season: 1, episode: 1 };
      if (item.type === "manga")
        extra.progress = item.progress || { chapter: 0 };
      if (item.type === "book")
        extra.progress = item.progress || { page: 0, percent: 0 };
      await api.startItem(item.id, extra);
      await afterItemChange();
      notify("Продолжаем");
    } else if (action === "drop-item" && item) {
      await api.setStatus(item.id, "dropped");
      await afterItemChange();
      notify("Помечено как брошенное — всегда можно вернуть в полке");
    } else if (action === "retry-continue") {
      await render();

    } else if (action === "plan-type") {
      const value = button.dataset.value;
      const list = state.planDraft.types;
      const index = list.indexOf(value);
      if (index >= 0) list.splice(index, 1);
      else list.push(value);
      await renderPlan();
    } else if (action === "plan-generate") {
      progressAutoSave.flush();
      state.planDraft.timeMinutes = Math.max(
        15,
        Number(document.getElementById("plan-time")?.value || 120),
      );
      state.planDraft.date = document.getElementById("plan-date")?.value || localDate();
      state.planDraft.mood =
        document.getElementById("plan-mood")?.value || "any";
      state.planDraft.count = Number(
        document.getElementById("plan-count")?.value || 3,
      );
      state.planLoading = true;
      const btn = document.getElementById("plan-generate-btn");
      if (btn) {
        btn.disabled = true;
        btn.textContent = "Собираем…";
      }
      try {
        const mood =
          state.planDraft.mood === "any" ? null : state.planDraft.mood;
        state.planSuggestions = await api.generatePlan({
          time_minutes: state.planDraft.timeMinutes,
          date: state.planDraft.date,
          mood,
          types: state.planDraft.types,
          count: state.planDraft.count,
        });
      } catch (err) {
        notify(errorMessage(err, "Не удалось собрать план"));
      }
      state.planLoading = false;
      if (btn?.isConnected) {
        btn.disabled = false;
        btn.textContent = "Собрать план";
      }
      renderPlanSuggestions();
      if (!state.planSuggestions.length) notify("Подходящих произведений для плана нет");
    } else if (action === "plan-save") {
      if (!state.planSuggestions.length) return;
      const entries = state.planSuggestions.map((s, index) => ({
        item_id: s.item.id,
        status: "planned",
        position: index,
        actual_minutes: null,
      }));
      const mood = state.planDraft.mood === "any" ? null : state.planDraft.mood;
      try {
        await api.savePlan(
          `План на ${state.planDraft.date}`,
          state.planDraft.date,
          {
            time_minutes: state.planDraft.timeMinutes,
            date: state.planDraft.date,
            mood,
            types: state.planDraft.types,
            count: state.planDraft.count,
          },
          entries,
        );
        state.planSuggestions = [];
        await renderSavedPlans();
        renderPlanSuggestions();
        notify("План сохранён");
      } catch (err) {
        notify(errorMessage(err, "Не удалось сохранить план"));
      }
    } else if (action === "plan-delete") {
      const ok = await confirmDialog("Удалить этот план?", "Удалить");
      if (!ok) return;
      await api.deletePlan(id);
      await renderSavedPlans();
      notify("План удалён");
    } else if (action === "plan-entry-done" || action === "plan-entry-skip") {
      const plan = (state.savedPlans || []).find((p) => p.id === id);
      if (!plan) return;
      const index = Number(button.dataset.index);
      const entries = plan.entries.map((entry) => ({ ...entry }));
      if (action === "plan-entry-done") {
        entries[index].status =
          entries[index].status === "done" ? "planned" : "done";
        // Фактическое время: пользовательская оценка или runtime, если известны.
        const item = getItem(entries[index].itemId ?? entries[index].item_id);
        const minutes =
          item?.estimatedMinutes ||
          (["movie", "video", "game", "series", "anime"].includes(item?.type)
            ? item?.runtime
            : null);
        entries[index].actualMinutes =
          entries[index].status === "done" && minutes ? minutes : null;
      } else {
        entries[index].status =
          entries[index].status === "skipped" ? "planned" : "skipped";
      }
      try {
        const updated = await api.updatePlan(id, entries);
        plan.entries = updated?.entries || entries;
        await renderSavedPlans();
      } catch (err) {
        notify(errorMessage(err, "Не удалось обновить план"));
      }
    } else if (action === "plan-entry-up" || action === "plan-entry-down") {
      const plan = (state.savedPlans || []).find((p) => p.id === id);
      if (!plan) return;
      const index = Number(button.dataset.index);
      const swap = action === "plan-entry-up" ? index - 1 : index + 1;
      if (swap < 0 || swap >= plan.entries.length) return;
      const entries = plan.entries.map((entry) => ({ ...entry }));
      const position = entries[index].position;
      entries[index].position = entries[swap].position;
      entries[swap].position = position;
      const reordered = entries.sort((a, b) => a.position - b.position);
      try {
        const updated = await api.updatePlan(id, reordered);
        plan.entries = updated?.entries || reordered;
        await renderSavedPlans();
      } catch (err) {
        notify(errorMessage(err, "Не удалось изменить порядок"));
      }
    } else if (action === "smart-create") {
      openSmartCollectionModal();
    } else if (action === "smart-open" && state.smartCollections?.length) {
      const smart = state.smartCollections.find((c) => c.id === id);
      if (!smart) return;
      try {
        const items = await api.getSmartCollectionItems(id);
        openSmartCollectionItems(smart, items);
      } catch (err) {
        notify(errorMessage(err, "Не удалось открыть подборку"));
      }
    } else if (action === "smart-delete") {
      const ok = await confirmDialog("Удалить умную коллекцию?", "Удалить");
      if (!ok) return;
      await api.deleteSmartCollection(id);
      await renderCollections();
      notify("Умная коллекция удалена");
    } else if (action === "franchise-create") {
      openFranchiseModal();
    } else if (action === "franchise-toggle-order") {
      const card = state.franchiseDetail;
      if (!card) return;
      await api.updateFranchise(id, {
        title: card.franchise.title,
        description: card.franchise.description,
        cover: card.franchise.cover,
        orderMode:
          card.franchise.orderMode === "official" ? "custom" : "official",
      });
      await renderFranchisePage();
    } else if (action === "franchise-add-existing") {
      openFranchiseAddModal(id);
    } else if (action === "franchise-delete") {
      const ok = await confirmDialog(
        "Удалить франшизу? Сами произведения останутся в библиотеке.",
        "Удалить",
      );
      if (!ok) return;
      await api.deleteFranchise(id);
      state.page = "collections";
      state.franchisePage = null;
      await renderCollections();
      notify("Франшиза удалена");
    } else if (
      action === "franchise-part-up" ||
      action === "franchise-part-down"
    ) {
      const card = state.franchiseDetail;
      if (!card) return;
      const index = Number(button.dataset.index);
      const swap = action === "franchise-part-up" ? index - 1 : index + 1;
      if (swap < 0 || swap >= card.items.length) return;
      const ids = card.items.map((x) => x.id);
      const tmp = ids[index];
      ids[index] = ids[swap];
      ids[swap] = tmp;
      await api.reorderFranchise(id, ids);
      await renderFranchisePage();
    } else if (action === "franchise-part-remove") {
      const itemId = button.dataset.item;
      await api.removeItemFromFranchise(id, itemId);
      await renderFranchisePage();
      notify("Произведение убрано из франшизы (из библиотеки не удалено)");
    } else if (action === "franchise-add-pick") {
      const franchiseId = button.dataset.id;
      const itemId = button.dataset.item;
      await api.addItemToFranchise(franchiseId, itemId, null);
      closeModal();
      await renderFranchisePage();
      notify("Добавлено во франшизу");
    } else if (action === "franchise-save") {
      const title = document.getElementById("franchise-title")?.value || "";
      const description =
        document.getElementById("franchise-description")?.value || "";
      const orderMode =
        document.getElementById("franchise-order")?.value || "custom";
      if (!title.trim()) {
        notify("Название обязательно");
        return;
      }
      try {
        await api.createFranchise({
          title: title.trim(),
          description: description.trim() || null,
          orderMode,
        });
        closeModal();
        await renderCollections();
        notify("Франшиза создана");
      } catch (err) {
        notify(errorMessage(err, "Не удалось создать франшизу"));
      }
    } else if (action === "smart-save") {
      const name = document.getElementById("smart-name")?.value || "";
      if (!name.trim()) {
        notify("Название обязательно");
        return;
      }
      const rules = {
        tags: splitChips("smart-tags"),
        genres: splitChips("smart-genres"),
        types: state.smartDraft.types,
        statuses: state.smartDraft.statuses,
      };
      const minRating = Number(
        document.getElementById("smart-rating")?.value || 0,
      );
      if (minRating >= 1) rules.minRating = minRating;
      const unwatched = document.getElementById("smart-unwatched")?.checked;
      if (unwatched) rules.unwatched = true;
      const staleDays = Number(
        document.getElementById("smart-stale")?.value || 0,
      );
      if (staleDays > 0) rules.staleDays = staleDays;
      const minPercent = Number(
        document.getElementById("smart-min-percent")?.value || "",
      );
      if (
        !Number.isNaN(minPercent) &&
        document.getElementById("smart-min-percent")?.value !== ""
      )
        rules.minPercent = Math.max(0, Math.min(100, minPercent));
      const maxPercent = Number(
        document.getElementById("smart-max-percent")?.value || "",
      );
      if (
        !Number.isNaN(maxPercent) &&
        document.getElementById("smart-max-percent")?.value !== ""
      )
        rules.maxPercent = Math.max(0, Math.min(100, maxPercent));
      try {
        await api.createSmartCollection({
          name: name.trim(),
          description: null,
          rules,
        });
        closeModal();
        await renderCollections();
        notify("Умная коллекция создана");
      } catch (err) {
        notify(errorMessage(err, "Не удалось создать коллекцию"));
      }
    } else if (
      action === "smart-draft-type" ||
      action === "smart-draft-status"
    ) {
      const value = button.dataset.value;
      const key = action === "smart-draft-type" ? "types" : "statuses";
      const list = state.smartDraft[key];
      const index = list.indexOf(value);
      if (index >= 0) list.splice(index, 1);
      else list.push(value);
      button.classList.toggle("active", list.includes(value));
    } else if (action === "stats-period") {
      state.statsPeriod = button.dataset.value;
      await renderStats();
    } else if (action === "feedback" && item) {
      const kind = button.dataset.kind;
      await api.setItemFeedback(item.id, kind);
      const messages = {
        liked: "Учтём: подобное — чаще",
        disliked: "Учтём: подобное — реже",
        want_later: "Вернёмся к этому позже",
        hidden: "Скрыто из рекомендаций",
        dislike_similar: "Жанры добавлены в нежелательные",
      };
      notify(messages[kind] || "Учтено");
      closeModal();
      await refresh();
      await render();
    } else if (action === "unhide-item" && item) {
      await api.unhideItem(item.id);
      await refresh();
      renderProfile();
      notify("Вернули в рекомендации");
    } else if (action === "est-minutes-save" && item) {
      const minutes = Number(
        document.getElementById("est-minutes")?.value || 0,
      );
      const updated = await api.updateItem(item.id, {
        estimatedMinutes: minutes > 0 ? minutes : null,
      });
      applyItemUpdate(updated);
      notify("Оценка длительности сохранена");
    } else if (action === "pref-type") {
      state.prefTypeScope = button.dataset.value;
      renderProfile();
      restoreSettingFocus(button);
    } else if (action === "complete-item" && item) {
      await progressAutoSave.flush();
      closeModal();
      await api.completeItem(item.id);
      await refresh();
      await render();
      openDetail(getItem(id));
      notify("Отмечено как завершённое");
    } else if (action === "snooze-item" && item) {
      await progressAutoSave.flush();
      await api.snoozeItem(item.id, {});
      await afterItemChange();
      notify("Отложено на потом");
    } else if (action === "skip-item" && item) {
      await progressAutoSave.flush();
      await api.skipItem(item.id);
      // Возвращаемся на текущий экран с обновлёнными данными, а не
      // уводим пользователя на главную откуда бы то ни было.
      closeModal();
      await refresh();
      await render();
      notify("Учтём, что сейчас не хочется");
    } else if (action === "rating") {
      state.rating = Number(button.dataset.value);
      modalRoot
        .querySelectorAll('[data-action="rating"]')
        .forEach((b) =>
          b.classList.toggle(
            "selected",
            Number(b.dataset.value) === state.rating,
          ),
        );
    } else if (action === "save-rating" && item) {
      const note = document.getElementById("rating-note")?.value || "";
      if (!state.rating) {
        notify("Выбери оценку от 1 до 10");
        return;
      }
      await progressAutoSave.flush();
      await api.rateItem(item.id, state.rating, note);
      await refresh();
      openDetail(getItem(id));
      notify("Оценка сохранена");
    } else if (action === "refetch-cover" && item) {
      await progressAutoSave.flush();
      await refetchCover(item.id);
    } else if (action === "edit-item" && item) {
      closeModal();
      openAdd(item);
    } else if (action === "delete-item" && item) {
      const ok = await confirmDialog(
        `Удалить «${item.title}» из библиотеки?`,
        "Удалить",
      );
      if (!ok) return;
      await progressAutoSave.flush();
      await api.deleteItem(item.id);
      closeModal();
      await refresh();
      await render();
      // Undo: удаление мягкое, запись возвращается одной командой.
      notifyWithAction(`Удалено: ${item.title}`, "Вернуть", async () => {
        try {
          await api.restoreItem(item.id);
          await refresh();
          await render();
          notify("Произведение возвращено на полку");
        } catch (err) {
          notify(errorMessage(err, "Не удалось восстановить"));
        }
      });
    } else if (action === "advent-day") {
      const slot = Number(button.dataset.slot);
      await openAdventDay(slot);
    } else if (action === "open-advent") {
      openAdvent();
    } else if (action === "open-event") {
      await openEventCalendar(button.dataset.id);
    } else if (action === "new-event") {
      openEventModal();
    } else if (action === "edit-event") {
      const ev = state.userEvents.find((x) => x.id === id);
      if (ev) openEventModal(ev);
    } else if (action === "delete-event") {
      const ev = state.userEvents.find((x) => x.id === id);
      const ok = await confirmDialog(
        `Удалить событие «${ev?.name || ""}» и его календарь?`,
        "Удалить",
      );
      if (!ok) return;
      await api.deleteUserEvent(id);
      closeModal();
      await refresh();
      await renderEvents();
      notify("Событие удалено");
    } else if (action === "manage-collections") {
      renderCollectionsModal();
    } else if (action === "new-collection") {
      collectionModalForm();
    } else if (action === "edit-collection") {
      const col = state.collections.find((x) => x.id === id);
      if (col) collectionModalForm(col);
    } else if (action === "open-collection") {
      closeModal();
      state.page = "library";
      state.collectionPage = id;
      await render();
    } else if (action === "library") {
      state.collectionPage = null;
      state.page = "library";
      await render();
    } else if (action === "delete-collection") {
      const col = state.collections.find((x) => x.id === id);
      const ok = await confirmDialog(
        `Удалить коллекцию «${col?.name || ""}»? Произведения останутся на полке.`,
        "Удалить",
      );
      if (!ok) return;
      try {
        await api.deleteCollection(id);
        await refresh();
        await render();
        renderCollectionsModal();
        notify("Коллекция удалена");
      } catch (err) {
        notify(errorMessage(err, "Не удалось удалить коллекцию"));
      }
    } else if (action === "add-to-collection" && item) {
      // Из деталей произведения: добавление в коллекцию.
      state.addToCollectionItem = item.id;
      if (!state.collections.length) {
        // Нет коллекций — сразу форма создания, запись добавится автоматически.
        collectionModalForm(null, item.id);
        return;
      }
      openAddToCollection(item.id);
    } else if (action === "pick-collection") {
      const itemId = state.addToCollectionItem;
      if (!itemId) return;
      try {
        await api.addItemToCollection(id, itemId);
        await refresh();
        closeModal();
        await render();
        notify("Добавлено в коллекцию");
      } catch (err) {
        notify(errorMessage(err, "Не удалось добавить в коллекцию"));
      }
    } else if (action === "new-collection-for-item") {
      collectionModalForm(null, state.addToCollectionItem);
    } else if (action === "collection-add-items") {
      // Состав коллекции: добавить/убрать произведения прямо из менеджера.
      await renderCollectionItemsModal(id);
    } else if (action === "toggle-collection-item") {
      await toggleCollectionItem(
        button.dataset.collection,
        button.dataset.id,
        button,
      );
    } else if (action === "form-tag") {
      const input = document.getElementById("tags-input");
      if (input) {
        const tag = button.dataset.value;
        const list = new Set(
          input.value
            .split(",")
            .map((x) => x.trim())
            .filter(Boolean),
        );
        list.has(tag) ? list.delete(tag) : list.add(tag);
        input.value = [...list].join(", ");
        button.classList.toggle("active");
      }
    } else if (action === "rename-tag") {
      const oldName = button.dataset.value;
      const next = await promptDialog(`Новое имя тега «${oldName}»`, oldName);
      if (next && next !== oldName) {
        await api.renameTag(oldName, next);
        await refresh();
        renderProfile();
        notify("Тег переименован");
      }
    } else if (action === "delete-tag") {
      const tag = button.dataset.value;
      const ok = await confirmDialog(
        `Удалить тег «${tag}» у всех произведений?`,
        "Удалить",
      );
      if (!ok) return;
      await api.deleteTag(tag);
      await refresh();
      renderProfile();
      notify("Тег удалён");
    } else if (action === "repair-covers") {
      await repairCovers();
    } else if (action === "export") {
      await api.exportBackup();
      notify("Резервная копия подготовлена");
    } else if (action === "import") {
      document.getElementById("backup-file")?.click();
    } else if (action === "dislike-genre-toggle") {
      const genre = button.dataset.value;
      const prefsPayload = {};
      if ((state.prefTypeScope || "all") === "all") {
        const list = [...(state.preferences.dislikedGenres || [])];
        const index = list.findIndex((g) => g === genre);
        if (index >= 0) list.splice(index, 1);
        else list.push(genre);
        prefsPayload.dislikedGenres = list;
      } else {
        const typeGenres = { ...(state.preferences.typeGenres || {}) };
        const scopePrefs = { ...(typeGenres[state.prefTypeScope] || {}) };
        const list = [...(scopePrefs.disliked || [])];
        const index = list.findIndex((g) => g === genre);
        if (index >= 0) list.splice(index, 1);
        else list.push(genre);
        scopePrefs.disliked = list;
        typeGenres[state.prefTypeScope] = scopePrefs;
        prefsPayload.typeGenres = typeGenres;
      }
      const updated = await api.updatePreferences(prefsPayload);
      state.preferences = updated;
      if (state.page === "profile") {
        renderProfile();
        restoreSettingFocus(button);
      }
    } else if (action === "genre-toggle") {
      const g = button.dataset.value;
      let payload;
      if ((state.prefTypeScope || "all") === "all") {
        const list = new Set(state.preferences.favoriteGenres || []);
        list.has(g) ? list.delete(g) : list.add(g);
        payload = { favoriteGenres: [...list] };
      } else {
        const typeGenres = { ...(state.preferences.typeGenres || {}) };
        const scopePrefs = { ...(typeGenres[state.prefTypeScope] || {}) };
        const list = new Set(scopePrefs.liked || []);
        list.has(g) ? list.delete(g) : list.add(g);
        scopePrefs.liked = [...list];
        typeGenres[state.prefTypeScope] = scopePrefs;
        payload = { typeGenres };
      }
      state.preferences = await api.updatePreferences(payload);
      if (state.page === "profile") {
        renderProfile();
        restoreSettingFocus(button);
      }
      notify("Предпочтения обновлены");
    } else if (
      action === "backdrop-close" &&
      e.target.classList.contains("modal-backdrop")
    )
      closeModal();
  } catch (err) {
    console.error(err);
    notify(errorMessage(err));
  }
}
// Добавить/убрать произведение в коллекции из модалки состава.
// Кнопка обновляется на месте, счётчики в менеджере — через refresh().
async function toggleCollectionItem(collectionId, itemId, button) {
  const isMember = button.classList.contains("member");
  const stateLabel = button.querySelector(".collection-pick-state");
  try {
    if (isMember) {
      await api.removeItemFromCollection(collectionId, itemId);
      button.classList.remove("member");
      if (stateLabel) stateLabel.textContent = "Добавить";
    } else {
      await api.addItemToCollection(collectionId, itemId);
      button.classList.add("member");
      if (stateLabel) stateLabel.textContent = "В коллекции";
    }
    await refresh();
  } catch (err) {
    notify(errorMessage(err, "Не удалось изменить коллекцию"));
  }
}

async function openAdventDay(slot) {
  try {
    const eventId =
      state.modalCalendar?.eventId || state.seasonal?.eventId || "new_year";
    const item = await api.openEventDay(eventId, slot);
    closeModal();
    await refresh();
    openDetail(item);
  } catch (err) {
    notify(errorMessage(err, "Этот день пока закрыт"));
  }
}

// Открытие календаря конкретного события из раздела «События».
async function openEventCalendar(eventId) {
  try {
    const calendar = await api.getEventCalendar(eventId);
    if (!calendar?.active) {
      notify("У события нет подходящих произведений");
      return;
    }
    openAdvent(calendar);
  } catch (err) {
    notify(errorMessage(err, "Не удалось открыть календарь события"));
  }
}
async function catalogSearch(queryOverride = null) {
  const query = String(
    queryOverride ??
      document.getElementById("catalog-query")?.value ??
      state.catalogQuery,
  ).trim();
  if (query.length < 2) {
    state.catalogResults = [];
    state.catalogProvidersDone = [];
    state.catalogSearchError = query ? "Введи хотя бы два символа." : "";
    updateCatalogResults();
    return;
  }

  // ID запроса: события и ответы с чужим ID игнорируются — новый запрос
  // никогда не перезаписывается результатами старого (устаревшего).
  const requestId = api.nextCatalogRequestId();
  const sequence = ++state.catalogSearchSequence;
  state.catalogQuery = query;
  state.catalogResults = [];
  state.catalogProvidersDone = [];
  state.catalogSearchError = "";
  state.catalogSearchLoading = true;
  updateCatalogResults();

  try {
    const results = await api.searchCatalog(
      query,
      state.catalogType || "all",
      requestId,
    );
    if (
      sequence !== state.catalogSearchSequence ||
      query !== state.catalogQuery.trim()
    )
      return;
    // Итоговый список из backend — авторитетный: он объединяет кеш и все
    // партии, отсортирован и уже без кросс-провайдерных дубликатов (один
    // фильм от Cinemeta и TMDB — одна карточка). Стриминговые карточки
    // были живым превью до его готовности, поэтому заменяем, а не дописываем.
    const finalList = Array.isArray(results) ? results : [];
    state.catalogResults = finalList.length
      ? mergeCatalogResults(finalList, [])
      : mergeCatalogResults(state.catalogResults, []);
    if (!state.catalogResults.length) {
      state.catalogSearchError = "Ничего не найдено. Попробуй другое название.";
    }
  } catch (err) {
    if (
      sequence !== state.catalogSearchSequence ||
      query !== state.catalogQuery.trim()
    )
      return;
    state.catalogSearchError = errorMessage(
      err,
      "Каталоги сейчас недоступны. Проверь интернет и попробуй ещё раз.",
    );
  } finally {
    if (sequence === state.catalogSearchSequence) {
      state.catalogSearchLoading = false;
      updateCatalogResults();
    }
  }
}

// Потоковые результаты: источник ответил — карточки дорисовываются сразу,
// не дожидаясь остальных каталогов. Событие чужого запроса игнорируется.
function mergeCatalogResults(existing, incoming) {
  const merged = [];
  const seen = new Set();
  for (const item of [...(existing || []), ...(incoming || [])]) {
    if (!item) continue;
    const provider = String(item.provider || "").toLowerCase();
    const providerId = String(item.providerId ?? item.provider_id ?? "");
    const fallback = `${String(item.type || item.itemType || "").toLowerCase()}:${String(
      item.title || "",
    )
      .trim()
      .toLowerCase()}`;
    const key = provider && providerId ? `${provider}:${providerId}` : fallback;
    if (seen.has(key)) continue;
    seen.add(key);
    merged.push(item);
  }
  return merged;
}

async function handleCatalogProgress(payload) {
  if (!payload || Number(payload.requestId) !== api._catalogRequestSeq) return;
  if (!state.catalogSearchLoading) return;
  const provider = String(payload.provider || "");
  if (provider && !state.catalogProvidersDone.includes(provider)) {
    state.catalogProvidersDone.push(provider);
  }
  // Каждая партия приходит вместе с событием: показываем её сразу,
  // а итоговый invoke позже только дополнит список без дубликатов.
  if (Array.isArray(payload.items) && payload.items.length) {
    state.catalogResults = mergeCatalogResults(
      state.catalogResults,
      payload.items,
    );
    state.catalogSearchError = "";
    updateCatalogResults();
  }
  updateCatalogStatus();
}

// Все источники завершились: скрываем спиннер (финальный список уже
// отрисован по завершении invoke).
async function handleCatalogDone(payload) {
  if (!payload || Number(payload.requestId) !== api._catalogRequestSeq) return;
  state.catalogSearchLoading = false;
  updateCatalogResults();
}

// Строка статуса поиска: сколько источников уже ответило.
function updateCatalogStatus() {
  const target = modalRoot.querySelector(".catalog-status");
  const done = state.catalogProvidersDone.length;
  if (state.catalogSearchLoading) {
    const text =
      done > 0
        ? `Ищем в каталогах… ${done} источник(ов) уже ответил(и)`
        : "Ищем в каталогах…";
    if (target) {
      target.textContent = text;
    }
  }
}
async function addCatalogResult(index) {
  const found = state.catalogResults[Number(index)];
  if (!found) return;
  try {
    await api.createItemFromCatalog(found, { status: "want", priority: 2 });
    closeModal();
    await refresh();
    state.page = "library";
    state.collectionPage = null;
    state.libraryType = "all";
    state.libraryStatus = "all";
    state.query = "";
    await render();
    notify("Добавлено в библиотеку");
  } catch (err) {
    notify(errorMessage(err, "Не удалось добавить произведение"));
  }
}
async function afterItemChange() {
  closeModal();
  await refresh();
  await render();
}

const savingForms = new WeakSet();

async function handleSubmit(e) {
  if (e.target.id === "catalog-search-form") {
    e.preventDefault();
    await catalogSearch();
    return;
  }
  if (e.target.id === "collection-form") {
    e.preventDefault();
    const f = new FormData(e.target);
    const d = Object.fromEntries(f.entries());
    const name = String(d.name || "").trim();
    if (!name) {
      notify("Введи название коллекции");
      return;
    }
    try {
      if (state.collectionDraft?.id) {
        await api.updateCollection(state.collectionDraft.id, {
          name,
          description: d.description?.trim() || null,
        });
        notify("Коллекция обновлена");
      } else {
        const created = await api.createCollection({
          name,
          description: d.description?.trim() || null,
        });
        // Создана из деталей произведения — сразу положить его туда.
        if (state.addToCollectionItem) {
          try {
            await api.addItemToCollection(
              created.id,
              state.addToCollectionItem,
            );
          } catch {
            notify("Коллекция создана, но произведение добавить не удалось");
          }
        }
        notify("Коллекция создана");
      }
      state.collectionDraft = null;
      state.addToCollectionItem = null;
      closeModal();
      await refresh();
      await render();
    } catch (err) {
      notify(errorMessage(err, "Не удалось сохранить коллекцию"));
    }
    return;
  }
  if (e.target.id !== "item-form") return;
  e.preventDefault();
  const form = e.target;
  if (savingForms.has(form)) return;
  const f = new FormData(form);
  const d = Object.fromEntries(f.entries());
  const payload = {
    title: d.title.trim(),
    type: d.type,
    year: d.year ? Number(d.year) : null,
    runtime: d.runtime ? Number(d.runtime) : null,
    genres: splitList(d.genres),
    description: d.description.trim(),
    cover: d.cover.trim() || "assets/poster-generic.svg",
    sourceUrl: d.sourceUrl.trim() || null,
    priority: Number(d.priority),
    status: d.status || "want",
    tags: splitList(d.tags),
  };
  const length = d.length ? Number(d.length) : null;
  if (payload.type === "book") payload.pages = length;
  else if (payload.type === "manga") payload.totalChapters = length;
  else if (["series", "anime"].includes(payload.type))
    payload.totalEpisodes = length;
  // Указанный сезон сразу попадает в прогресс: добавил 3 сезон —
  // приложение начинает отсчёт с него, без дожимания кнопок после
  // добавления (жалоба №8/№9).
  if (["series", "anime"].includes(payload.type) && d.season) {
    const season = Math.max(1, Number(d.season) || 1);
    payload.progress = {
      ...(state.draft?.progress || {}),
      season,
      episode: state.draft?.progress?.episode || 1,
    };
  }
  if (!payload.title) {
    notify("Введи название произведения");
    return;
  }
  savingForms.add(form);
  const submit = form.querySelector('button[type="submit"]');
  submit.disabled = true;
  try {
    if (state.draft?.id) {
      await api.updateItem(state.draft.id, payload);
    }
    // Выбрано из каталога: уходит одной командой create_item_from_catalog —
    // backend сохранит originalTitle, provider, providerId, sourceUrl, жанры
    // и скачает обложку в локальный кеш (PROMPT §4).
    else if (state.draft?._fromCatalog) {
      const found = {
        title: state.draft.title,
        originalTitle: state.draft.originalTitle || null,
        type: payload.type,
        year: payload.year,
        description: payload.description,
        cover: state.draft.cover,
        genres: payload.genres,
        runtime: payload.runtime,
        pages: payload.pages || null,
        totalChapters: payload.totalChapters || null,
        totalEpisodes: payload.totalEpisodes || null,
        seasons: state.draft.seasons || null,
        provider: state.draft.provider || "",
        providerId: state.draft.providerId || "",
        sourceUrl: payload.sourceUrl,
      };
      await api.createItemFromCatalog(found, {
        title: payload.title,
        type: payload.type,
        status: payload.status,
        priority: payload.priority,
        tags: payload.tags,
        genres: payload.genres,
        description: payload.description,
        // Сезон из формы уходит в прогресс вместе с метаданными каталога.
        progress: payload.progress || null,
      });
    } else await api.createItem(payload);
    closeModal();
    await refresh();
    state.page = "library";
    state.libraryType = "all";
    state.libraryStatus = "all";
    state.query = "";
    await render();
    notify(state.draft?.id ? "Изменения сохранены" : "Добавлено в библиотеку");
    state.draft = null;
  } catch (err) {
    notify(errorMessage(err, "Не удалось сохранить произведение"));
  } finally {
    savingForms.delete(form);
    submit.disabled = false;
  }
}
async function handleInput(e) {
  if (e.target.id === "catalog-query") {
    state.catalogQuery = e.target.value;
    if (state.catalogSearchTimer) clearTimeout(state.catalogSearchTimer);
    state.catalogSearchTimer = null;
    state.catalogSearchSequence += 1;
    state.catalogResults = [];
    state.catalogSearchError = "";
    state.catalogSearchLoading = false;
    updateCatalogResults();

    const query = state.catalogQuery.trim();
    if (query.length >= 2) {
      state.catalogSearchTimer = setTimeout(() => {
        state.catalogSearchTimer = null;
        void catalogSearch(query);
      }, 450);
    }
    return;
  }
  if (e.target.id === "library-search") {
    // Обновляем только сетку результатов: сам ввод не пересобирается,
    // фокус и прокрутка остаются на месте (жалоба №2).
    state.query = e.target.value;
    updateLibraryResults();
  }
}
async function handleChange(e) {
  // Что влияет на подборку (Этап C): селекты «Ниже/Обычный/Выше».
  const weightSelect = e.target.closest?.("[data-weight]");
  if (weightSelect) {
    const key = weightSelect.dataset.weight;
    const weights = {
      ...(state.preferences.recommendationWeights || {}),
      [key]: Number(weightSelect.value),
    };
    state.preferences = await api.updatePreferences({
      recommendationWeights: weights,
    });
    notify("Веса обновлены");
    return;
  }
  if (e.target.id === "theme-select") {
    theme = applyTheme(e.target.value);
    try { localStorage.setItem(themeKey, theme); } catch { notify("Тема сохранена до закрытия окна"); }
  } else if (e.target.id === "recommendation-time" || e.target.id === "recommendation-mood") {
    if (e.target.id === "recommendation-time") state.timeMinutes = Number(e.target.value);
    else state.mood = e.target.value;
    await renderHome();
  } else if (["sort-select", "type-select", "status-select"].includes(e.target.id)) {
    const keys = { "sort-select": "sort", "type-select": "libraryType", "status-select": "libraryStatus" };
    state[keys[e.target.id]] = e.target.value;
    updateLibraryResults();
  } else if (e.target.id === "rec-retention") {
    try {
      state.preferences = await api.updatePreferences({
        recommendationHistoryDays: Number(e.target.value),
      });
      notify("Срок хранения истории сохранён");
    } catch (err) {
      notify(errorMessage(err, "Не удалось сохранить настройку"));
    }
  } else if (e.target.matches("[data-setting]")) {
    const key = e.target.dataset.setting;
    state.preferences = await api.updatePreferences({
      [key]: e.target.checked,
    });
    await refresh();
    if (state.page === "profile") {
      renderProfile();
      view.querySelector(`[data-setting="${key}"]`)?.focus({ preventScroll: true });
    }
    notify("Настройка сохранена");
  } else if (
    // Смена типа в форме добавления показывает/прячет поле «Сезон» —
    // оно нужно только сериалам и аниме.
    e.target.closest?.("#item-form") &&
    e.target.name === "type" &&
    e.target.tagName === "SELECT"
  ) {
    const form = e.target.closest("#item-form");
    const seasonField = form?.querySelector("[data-season-field]");
    if (seasonField)
      seasonField.style.display = ["series", "anime"].includes(e.target.value)
        ? ""
        : "none";
  } else if (e.target.id === "backup-file" && e.target.files?.[0]) {
    try {
      await api.importBackup(e.target.files[0]);
      await refresh();
      state.page = "home";
      state.collectionPage = null;
      await render();
      notify("Резервная копия восстановлена");
    } catch (err) {
      notify(errorMessage(err, "Не удалось восстановить копию"));
    }
  }
}

async function navigate(page) {
  closeModal();
  state.collectionPage = null;
  state.franchisePage = null;
  state.page = page;
  await render();
}

function activeDialog() {
  return document.querySelector("body > .modal-backdrop .modal") || modalRoot.querySelector(".modal");
}

document.addEventListener("keydown", (event) => {
  const dialog = activeDialog();
  if (dialog && event.key === "Escape") {
    event.preventDefault();
    const cancel = dialog.querySelector("[data-x='no']");
    if (cancel) cancel.click();
    else closeModal();
    return;
  }
  if (dialog && event.key === "Tab") {
    const controls = [...dialog.querySelectorAll("button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, a[href], [tabindex='0']")]
      .filter((element) => element.tabIndex >= 0 && element.getClientRects().length);
    const first = controls[0];
    const last = controls.at(-1);
    const current = document.activeElement;
    if (!controls.includes(current) || (event.shiftKey ? current === first : current === last)) {
      event.preventDefault();
      (event.shiftKey ? last : first)?.focus();
    }
    return;
  }
  const disclosure = event.target.closest?.(".continue-menu[open]");
  if (!dialog && event.key === "Escape" && disclosure) {
    event.preventDefault();
    disclosure.open = false;
    disclosure.querySelector("summary").focus();
    return;
  }
  if (!dialog && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
    event.preventDefault();
    appBar.querySelector("[data-action='search']").click();
  }
});

view.addEventListener("click", handleClick);
modalRoot.addEventListener("click", handleClick);
appBar.addEventListener("click", handleClick);
workspaceNav.addEventListener("click", async (event) => {
  const button = event.target.closest("[data-page]");
  if (!button || (state.page === button.dataset.page && !state.collectionPage)) return;
  await navigate(button.dataset.page);
});

const appWindow = window.__TAURI__?.window?.getCurrentWindow?.();
appBar.addEventListener("click", async (event) => {
  const action = event.target.closest("[data-window]")?.dataset.window;
  if (!action || !appWindow) return;
  try {
    if (action === "close") await progressAutoSave.flush();
    await appWindow[action]();
  } catch (error) {
    notify(errorMessage(error, "Не удалось изменить состояние окна"));
  }
});

view.addEventListener("submit", handleSubmit);
modalRoot.addEventListener("submit", handleSubmit);
view.addEventListener("submit", handleEventSubmit);
modalRoot.addEventListener("submit", handleEventSubmit);
view.addEventListener("input", handleInput);
modalRoot.addEventListener("input", handleInput);
function applyControlChange(event) {
  void handleChange(event).catch((error) => {
    const field = event.target;
    if (field.matches("[data-setting]")) field.checked = state.preferences[field.dataset.setting] !== false;
    if (field.matches("[data-weight]")) field.value = state.preferences.recommendationWeights?.[field.dataset.weight] ?? 1;
    notify(errorMessage(error, "Не удалось сохранить настройку"));
  });
}
view.addEventListener("change", applyControlChange);
modalRoot.addEventListener("change", applyControlChange);

// Прогресс в карточке произведения сохраняется сам — по мере ввода и при
// закрытии окна. Кнопка «Сохранить прогресс» убрана: «я ввёл 4 и закрыл,
// этого достаточно» (жалоба №10). Каждое сохранение — та же одна
// транзакционная команда update_progress: прогресс + событие
// progress_updated атомарно пишутся вместе.
const progressAutoSave = {
  timer: null,
  dirty: false,
  pending: Promise.resolve(),
  inputIds:
    "#progress-season,#progress-episode,#progress-chapter,#progress-volume,#progress-page,#progress-percent,#progress-episodes-watched,#progress-watched,#progress-watched-at,#progress-replays,#progress-season-completed,#progress-play-status,#progress-started-at,#progress-completed-at,#progress-hours,#progress-note",
  collect() {
    const item = state.selectedItem;
    if (!item) return null;
    const progress = { ...(item.progress || {}) };
    const num = (id, fallback) => {
      const field = document.getElementById(id);
      return Number.isFinite(field?.valueAsNumber) ? field.valueAsNumber : fallback;
    };
    const dateVal = (id) => {
      const raw = document.getElementById(id)?.value || "";
      return raw.length >= 10 ? `${raw}T12:00:00Z` : null;
    };
    if (["series", "anime"].includes(item.type)) {
      progress.season = Math.max(
        1,
        num("progress-season", progress.season || 1),
      );
      progress.episode = Math.max(
        1,
        num("progress-episode", progress.episode || 1),
      );
      if (item.type === "series") {
        const watched = document.getElementById("progress-episodes-watched");
        progress.episodesWatched = Math.max(
          0,
          Number(watched?.value || "") || 0,
        );
      }
      if (item.type === "anime") {
        progress.seasonCompleted = Boolean(
          document.getElementById("progress-season-completed")?.checked,
        );
      }
    } else if (item.type === "manga") {
      progress.chapter = Math.max(
        0,
        num("progress-chapter", progress.chapter || 0),
      );
      const volume = document.getElementById("progress-volume")?.value || "";
      progress.volume = volume === "" ? null : Math.max(0, Number(volume));
    } else if (item.type === "book") {
      progress.page = Math.max(0, num("progress-page", progress.page || 0));
      progress.percent = Math.min(
        100,
        Math.max(0, num("progress-percent", progress.percent || 0)),
      );
    } else if (item.type === "movie") {
      const watchedEl = document.getElementById("progress-watched");
      const watched = Boolean(watchedEl?.checked);
      progress.watched = watched;
      const at = dateVal("progress-watched-at");
      if (watched) {
        if (at) progress.watchedAt = at;
        else delete progress.watchedAt;
        progress.replays = Math.max(
          0,
          num("progress-replays", progress.replays || 0),
        );
      } else {
        // Непросмотренный фильм не может хранить дату просмотра.
        delete progress.watchedAt;
        progress.replays = 0;
      }
    } else if (item.type === "video") {
      progress.watched = Boolean(
        document.getElementById("progress-watched")?.checked,
      );
      const at = dateVal("progress-watched-at");
      if (at) progress.watchedAt = at;
      else delete progress.watchedAt;
      const note = document.getElementById("progress-note")?.value;
      progress.note = note && note.trim() ? note.trim() : null;
    } else if (item.type === "game") {
      const status = document.getElementById("progress-play-status")?.value;
      if (status) progress.playStatus = status;
      const started = dateVal("progress-started-at");
      if (started) progress.startedAt = started;
      else delete progress.startedAt;
      const completed = dateVal("progress-completed-at");
      if (completed) progress.completedAt = completed;
      else delete progress.completedAt;
      const hoursRaw = document.getElementById("progress-hours")?.value || "";
      progress.hoursPlayed =
        hoursRaw === "" ? null : Math.max(0, Number(hoursRaw));
      const note = document.getElementById("progress-note")?.value;
      progress.note = note && note.trim() ? note.trim() : null;
    } else {
      return null;
    }
    return progress;
  },
  schedule() {
    this.dirty = true;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => { void this.flush("Прогресс сохранён"); }, 500);
  },
  flush(message) {
    clearTimeout(this.timer);
    this.timer = null;
    if (!this.dirty) return this.pending;
    const item = state.selectedItem;
    const progress = this.collect();
    const dialog = modalRoot.firstElementChild;
    this.dirty = false;
    if (!item || !progress) return this.pending;
    this.pending = this.pending.then(async () => {
      const updated = await api.updateProgress(item.id, progress);
      if (applyItemUpdate(updated)) {
        patchProgressRows(updated);
      } else {
        await refresh();
      }
      if (dialog?.isConnected && state.selectedItem?.id === item.id) {
        state.selectedItem = getItem(item.id) || state.selectedItem;
      }
      if (message) notify(message);
    }).catch((error) => {
      if (dialog?.isConnected && state.selectedItem?.id === item.id) this.dirty = true;
      notify(errorMessage(error, "Не удалось сохранить прогресс"));
    });
    return this.pending;
  },
};
for (const eventType of ["input", "change"]) {
  modalRoot.addEventListener(eventType, (e) => {
    if (e.target.matches?.(progressAutoSave.inputIds)) {
      progressAutoSave.schedule();
    }
  });
}

function canRefetchCover(item) {
  // Перезапрос обложки возможен только с внешним ID провайдера
  // (добавлено из каталога): у ручных записей источника нет.
  return Boolean(item?.externalId && item?.externalProvider);
}
async function refetchCover(id) {
  const item = getItem(id);
  if (!item || state.refetchingCover) return;
  state.refetchingCover = true;
  openDetail(item); // кнопка уходит в «Обновляем…»
  try {
    const outcome = await api.refetchItemCover(id);
    await refresh();
    openDetail(getItem(id) || outcome?.item);
    if (outcome?.refreshed) {
      brokenCoverIds.delete(id);
      notify("Обложка обновлена");
    } else {
      notify("Обложку обновить не удалось — источник недоступен");
    }
  } catch (err) {
    notify(errorMessage(err, "Не удалось обновить обложку"));
  } finally {
    state.refetchingCover = false;
  }
}

// Подписка на потоковые события поиска каталога: результаты приходят
// по мере готовности источников (catalog:progress/catalog:done из Rust).
// Обработчики сами фильтруют чужие requestId, поэтому подписка глобальна.
api.listenCatalogEvents(handleCatalogProgress, handleCatalogDone);

async function init() {
  view.innerHTML = '<div class="loading" role="status">Открываем твою полку…</div>';
  try {
    await refresh();
    await render();
  } catch (err) {
    console.error(err);
    view.innerHTML = `<div class="empty-state"><strong>Не удалось загрузить KnigaY</strong><p>${esc(errorMessage(err, "Неизвестная ошибка"))}</p><button class="btn btn-primary" data-action="retry">Повторить</button></div>`;
  }
}
init();
