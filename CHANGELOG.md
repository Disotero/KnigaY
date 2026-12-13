# Changelog

## v1.1.2 — 2026-12-13

- Replaced star/sparkle glyphs with a consistent restrained SVG icon set.
- Standardized typography on the Windows system UI font stack and improved small-text readability.
- Renamed the visible application and installer product to KnigaY; preserved the existing data directory identifier.
- Automatic catalog lookup starts while typing; the result action is simply “Добавить”.
- Missing or unavailable artwork now shows a clear “Нет обложки” placeholder instead of a broken-image icon.
- Added CI checks for application branding, forbidden legacy labels, icon glyphs and installer filenames.

# История изменений

## [1.1.0] — 2026-12-13

### Добавлено

- **Коллекции** — пользовательские подборки («Зимний марафон», «Ретро»): создание, переименование, удаление, добавление произведений из страницы деталей, полоса коллекций на полке и отдельный экран просмотра. Удаление коллекции не трогает сами произведения.
- **Undo удаления** — удаление произведения теперь мягкое: тост с кнопкой «Вернуть» восстанавливает запись на полку (время удаления хранится в БД, миграция v4).
- **Свои диалоги вместо системных** — confirm/prompt для удаления, переименования тегов и коллекций выполнены в стиле приложения (тёмные модалки), вместо чужеродных окон браузера/WebView.
- **Живой интерфейс** — плавное появление страниц, каскад карточек (stagger 24 мс), `prefers-reduced-motion` уважается.
- **Профиль** — средняя оценка по библиотеке, число оценённых, топ-3 типов, список коллекций.

### Бэкенд

- Миграция v4: таблицы `collections` и `collection_items`, колонка `media_items.deleted_at`.
- 9 новых Tauri-команд (коллекции + `restore_item`), 8 новых юнит-тестов + контрактный тест — всего 124.

