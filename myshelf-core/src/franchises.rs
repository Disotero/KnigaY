//! Франшизы и связанные произведения (Этап E).
//!
//! Карточка франшизы объединяет части одной серии/вселенной: фильмы одной
//! серии, фильмы и сериалы одной вселенной, книги цикла, манга и её
//! адаптация, игра и связанные произведения. Связи создаются пользователем
//! вручную (никакой автосклейки по названиям) и могут быть исправлены в
//! любой момент: части добавляются и убираются, порядок просмотра
//! редактируется, официальный порядок хранится отдельно.

use crate::dto::{Franchise, FranchiseInput, FranchiseWithItems, MediaItem};
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use chrono::Utc;
use rusqlite::params;

const MAX_TITLE_LENGTH: usize = 120;

fn now() -> String {
    Utc::now().to_rfc3339()
}

impl Repository {
    /// Все франшизы, по пользовательскому порядку; part_count — число частей.
    pub fn list_franchises(&self) -> Result<Vec<Franchise>> {
        let mut stmt = self.conn().prepare(
            "SELECT f.id, f.title, f.description, f.cover, f.order_mode, f.position,
                    f.created_at, f.updated_at,
                    (SELECT COUNT(*) FROM franchise_items fi WHERE fi.franchise_id = f.id) AS part_count
             FROM franchises f ORDER BY f.position, f.title",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Franchise {
                    id: row.get("id")?,
                    title: row.get("title")?,
                    description: row.get("description")?,
                    cover: row.get("cover")?,
                    order_mode: row.get("order_mode")?,
                    position: row.get("position")?,
                    part_count: row.get("part_count")?,
                    created_at: row.get("created_at")?,
                    updated_at: row.get("updated_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Карточка франшизы со списком частей в выбранном порядке:
    /// `custom` — пользовательский порядок просмотра, `official` —
    /// официальный (известные позиции, затем неизвестные).
    pub fn get_franchise(&self, id: &str) -> Result<FranchiseWithItems> {
        let franchise = self.get_franchise_row(id)?;
        let mut stmt = self.conn().prepare(
            "SELECT m.id, m.title, m.original_title, m.item_type, m.year, m.description, m.cover,
                    m.genres, m.status, m.priority, m.rating, m.rating_note, m.runtime, m.pages,
                    m.total_chapters, m.total_episodes, m.seasons, m.progress, m.source,
                    m.external_provider, m.external_id, m.source_url, m.tags, m.added_at,
                    m.updated_at, m.completed_at, m.snoozed_until, m.last_interaction_at,
                    m.estimated_minutes,
                    fi.position, fi.official_position
             FROM media_items m
             JOIN franchise_items fi ON fi.item_id = m.id
             WHERE fi.franchise_id = ?1 AND m.deleted = 0",
        )?;
        let rows = stmt
            .query_map(params![id], |row| {
                let item = crate::repository::row_to_item_pub(row)?;
                Ok((
                    item,
                    row.get::<_, i64>("position")?,
                    row.get::<_, Option<i64>>("official_position")?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut parts: Vec<(MediaItem, i64, Option<i64>)> = rows;
        match franchise.order_mode.as_str() {
            "official" => parts.sort_by(|a, b| {
                // Известный официальный порядок первым, по возрастанию;
                // неизвестные — после, в пользовательском порядке.
                match (a.2, b.2) {
                    (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.1.cmp(&b.1)),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => a.1.cmp(&b.1),
                }
            }),
            _ => parts.sort_by_key(|a| a.1),
        }
        Ok(FranchiseWithItems {
            franchise,
            items: parts.into_iter().map(|(item, _, _)| item).collect(),
        })
    }

    fn get_franchise_row(&self, id: &str) -> Result<Franchise> {
        let mut stmt = self.conn().prepare(
            "SELECT f.id, f.title, f.description, f.cover, f.order_mode, f.position,
                    f.created_at, f.updated_at,
                    (SELECT COUNT(*) FROM franchise_items fi WHERE fi.franchise_id = f.id) AS part_count
             FROM franchises f WHERE f.id = ?1",
        )?;
        let franchise = stmt
            .query_row(params![id], |row| {
                Ok(Franchise {
                    id: row.get("id")?,
                    title: row.get("title")?,
                    description: row.get("description")?,
                    cover: row.get("cover")?,
                    order_mode: row.get("order_mode")?,
                    position: row.get("position")?,
                    part_count: row.get("part_count")?,
                    created_at: row.get("created_at")?,
                    updated_at: row.get("updated_at")?,
                })
            })
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => MyShelfError::NotFound,
                other => other.into(),
            })?;
        Ok(franchise)
    }

    /// Создание франшизы.
    pub fn create_franchise(&self, input: &FranchiseInput) -> Result<Franchise> {
        let title = input.title.trim();
        if title.is_empty() {
            return Err(MyShelfError::Validation(
                "Название франшизы обязательно".into(),
            ));
        }
        if title.chars().count() > MAX_TITLE_LENGTH {
            return Err(MyShelfError::Validation(format!(
                "Название франшизы длиннее {MAX_TITLE_LENGTH} символов"
            )));
        }
        let order_mode = match input.order_mode.as_deref() {
            None | Some("custom") => "custom",
            Some("official") => "official",
            Some(other) => {
                return Err(MyShelfError::Validation(format!(
                    "Неизвестный режим порядка: {other}"
                )));
            }
        };
        let now_ts = now();
        let id = crate::repository::new_id("fr");
        let position: i64 = self
            .conn()
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM franchises",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        self.conn().execute(
            "INSERT INTO franchises (id, title, description, cover, order_mode, position, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![id, title, input.description, input.cover, order_mode, position, now_ts],
        )?;
        self.get_franchise_row(&id)
    }

    /// Обновление карточки франшизы (название, описание, обложка, режим порядка).
    pub fn update_franchise(&self, id: &str, input: &FranchiseInput) -> Result<()> {
        let existing = self.get_franchise_row(id)?;
        let title = input.title.trim();
        if title.is_empty() {
            return Err(MyShelfError::Validation(
                "Название франшизы обязательно".into(),
            ));
        }
        let order_mode = match input.order_mode.as_deref() {
            None => existing.order_mode.as_str(),
            Some("custom") | Some("official") => input.order_mode.as_deref().unwrap(),
            Some(other) => {
                return Err(MyShelfError::Validation(format!(
                    "Неизвестный режим порядка: {other}"
                )));
            }
        };
        self.conn().execute(
            "UPDATE franchises SET title = ?2, description = ?3, cover = ?4,
                order_mode = ?5, updated_at = ?6 WHERE id = ?1",
            params![id, title, input.description, input.cover, order_mode, now()],
        )?;
        Ok(())
    }

    pub fn delete_franchise(&self, id: &str) -> Result<bool> {
        let changed = self
            .conn()
            .execute("DELETE FROM franchises WHERE id = ?1", params![id])?;
        // Связи удаляются каскадом; произведения библиотеки не затрагиваются.
        Ok(changed > 0)
    }

    /// Добавление произведения во франшизу (в конец пользовательского порядка).
    /// Запись может состоять в нескольких франшизах (например, «вселенная»
    /// и «конкретный цикл»).
    pub fn add_item_to_franchise(
        &self,
        franchise_id: &str,
        item_id: &str,
        official_position: Option<i64>,
    ) -> Result<()> {
        // Существование обеих сторон проверяем явно — ошибки понятнее FK.
        self.get_franchise_row(franchise_id)?;
        self.get_item(item_id)?;
        let position: i64 = self
            .conn()
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM franchise_items
                 WHERE franchise_id = ?1",
                params![franchise_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        self.conn().execute(
            "INSERT INTO franchise_items (franchise_id, item_id, position, official_position, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(franchise_id, item_id) DO UPDATE
             SET official_position = COALESCE(?4, official_position)",
            params![franchise_id, item_id, position, official_position, now()],
        )?;
        self.touch_franchise(franchise_id)
    }

    /// Удаление произведения из франшизы (запись библиотеки сохраняется).
    pub fn remove_item_from_franchise(&self, franchise_id: &str, item_id: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM franchise_items WHERE franchise_id = ?1 AND item_id = ?2",
            params![franchise_id, item_id],
        )?;
        self.touch_franchise(franchise_id)
    }

    /// Пользовательский порядок частей: список item_id в новом порядке.
    pub fn reorder_franchise(&self, franchise_id: &str, item_ids: &[String]) -> Result<()> {
        self.get_franchise_row(franchise_id)?;
        let tx = self.conn().unchecked_transaction()?;
        for (index, item_id) in item_ids.iter().enumerate() {
            tx.execute(
                "UPDATE franchise_items SET position = ?3
                 WHERE franchise_id = ?1 AND item_id = ?2",
                params![franchise_id, item_id, index as i64],
            )?;
        }
        tx.execute(
            "UPDATE franchises SET updated_at = ?2 WHERE id = ?1",
            params![franchise_id, now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Официальный порядок одной части (достоверные данные от пользователя).
    pub fn set_official_position(
        &self,
        franchise_id: &str,
        item_id: &str,
        position: Option<i64>,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE franchise_items SET official_position = ?3
             WHERE franchise_id = ?1 AND item_id = ?2",
            params![franchise_id, item_id, position],
        )?;
        self.touch_franchise(franchise_id)
    }

    /// Франшизы, в которых состоит произведение (для карточки произведения).
    pub fn franchises_of_item(&self, item_id: &str) -> Result<Vec<Franchise>> {
        let mut stmt = self.conn().prepare(
            "SELECT f.id, f.title, f.description, f.cover, f.order_mode, f.position,
                    f.created_at, f.updated_at,
                    (SELECT COUNT(*) FROM franchise_items fi2 WHERE fi2.franchise_id = f.id) AS part_count
             FROM franchises f
             JOIN franchise_items fi ON fi.franchise_id = f.id
             WHERE fi.item_id = ?1
             ORDER BY f.position, f.title",
        )?;
        let rows = stmt
            .query_map(params![item_id], |row| {
                Ok(Franchise {
                    id: row.get("id")?,
                    title: row.get("title")?,
                    description: row.get("description")?,
                    cover: row.get("cover")?,
                    order_mode: row.get("order_mode")?,
                    position: row.get("position")?,
                    part_count: row.get("part_count")?,
                    created_at: row.get("created_at")?,
                    updated_at: row.get("updated_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Франшизные сигналы для рекомендаций (Этап E): для каждой записи,
    /// состоящей во франшизе с начатой частью — бонус «продолжает начатую
    /// франшизу» (+12); иначе с высоко оценённой частью — «часть франшизы,
    /// которая тебе понравилась» (+8). Бонус получают только записи в статусе
    /// want/deferred — сами начатые части бонусом не поднимаются.
    pub fn franchise_signals(&self) -> Result<std::collections::HashMap<String, (f64, String)>> {
        let mut signals = std::collections::HashMap::new();
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let by_id: std::collections::HashMap<&str, &MediaItem> =
            items.iter().map(|i| (i.id.as_str(), i)).collect();
        let mut stmt = self
            .conn()
            .prepare("SELECT franchise_id, item_id FROM franchise_items")?;
        let mut links: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (franchise_id, item_id) in rows {
            links.entry(franchise_id).or_default().push(item_id);
        }
        for parts in links.values() {
            let mut has_in_progress = false;
            let mut has_liked = false;
            for part_id in parts {
                let Some(item) = by_id.get(part_id.as_str()) else {
                    continue;
                };
                if matches!(item.status.as_str(), "in_progress" | "paused") {
                    has_in_progress = true;
                }
                if item.status == "completed" && matches!(item.rating, Some(r) if r >= 8) {
                    has_liked = true;
                }
            }
            for part_id in parts {
                let Some(item) = by_id.get(part_id.as_str()) else {
                    continue;
                };
                if !matches!(item.status.as_str(), "want" | "deferred") {
                    continue; // бонус получают только будущие к просмотру
                }
                if has_in_progress {
                    signals.insert(
                        part_id.clone(),
                        (12.0, "Продолжает начатую франшизу".into()),
                    );
                } else if has_liked {
                    signals.insert(
                        part_id.clone(),
                        (8.0, "Часть франшизы, которая тебе понравилась".into()),
                    );
                }
            }
        }
        Ok(signals)
    }

    fn touch_franchise(&self, franchise_id: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE franchises SET updated_at = ?2 WHERE id = ?1",
            params![franchise_id, now()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use crate::dto::{FranchiseInput, ItemPayload};
    use crate::repository::tests::repo_with;

    fn item(title: &str, kind: &str) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some(kind.into()),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    /// Карточка франшизы: состав, пользовательский порядок, части отмечены.
    #[test]
    fn franchise_crud_and_ordering() {
        let repo = repo_with(|repo| {
            let dune1 = repo.create_item(&item("Дюна", "movie")).unwrap();
            let dune2 = repo
                .create_item(&item("Дюна: Часть вторая", "movie"))
                .unwrap();
            let book = repo.create_item(&item("Дюна (роман)", "book")).unwrap();

            let franchise = repo
                .create_franchise(&FranchiseInput {
                    title: "Дюна".into(),
                    description: Some("Вселенная Дюны".into()),
                    cover: None,
                    order_mode: Some("custom".into()),
                })
                .unwrap();
            repo.add_item_to_franchise(&franchise.id, &dune1.id, Some(2))
                .unwrap();
            repo.add_item_to_franchise(&franchise.id, &dune2.id, Some(3))
                .unwrap();
            repo.add_item_to_franchise(&franchise.id, &book.id, Some(1))
                .unwrap();

            // Пользовательский порядок: книга, первый фильм, второй фильм.
            let card = repo.get_franchise(&franchise.id).unwrap();
            let titles: Vec<&str> = card.items.iter().map(|i| i.title.as_str()).collect();
            assert_eq!(
                titles,
                vec!["Дюна", "Дюна: Часть вторая", "Дюна (роман)"],
                "пользовательский порядок добавления"
            );
            assert_eq!(card.franchise.part_count, 3);

            // Перепорядочивание пользователем (пока режим custom).
            repo.reorder_franchise(
                &franchise.id,
                &[dune2.id.clone(), dune1.id.clone(), book.id.clone()],
            )
            .unwrap();
            let card_reordered = repo.get_franchise(&franchise.id).unwrap();
            assert_eq!(card_reordered.items[0].title, "Дюна: Часть вторая");

            // Официальный режим: роман (1), Дюна (2), Часть вторая (3) —
            // официальный порядок вытесняет пользовательский.
            repo.update_franchise(
                &franchise.id,
                &FranchiseInput {
                    title: "Дюна".into(),
                    description: None,
                    cover: None,
                    order_mode: Some("official".into()),
                },
            )
            .unwrap();
            let card_official = repo.get_franchise(&franchise.id).unwrap();
            let official_titles: Vec<&str> = card_official
                .items
                .iter()
                .map(|i| i.title.as_str())
                .collect();
            assert_eq!(
                official_titles,
                vec!["Дюна (роман)", "Дюна", "Дюна: Часть вторая"],
                "официальный порядок по позициям"
            );

            // Возврат в пользовательский режим: сохранённый порядок частей.
            repo.update_franchise(
                &franchise.id,
                &FranchiseInput {
                    title: "Дюна".into(),
                    description: None,
                    cover: None,
                    order_mode: Some("custom".into()),
                },
            )
            .unwrap();
            let card_custom = repo.get_franchise(&franchise.id).unwrap();
            assert_eq!(card_custom.items[0].title, "Дюна: Часть вторая");

            // Удаление части из франшизы не удаляет произведение.
            repo.remove_item_from_franchise(&franchise.id, &book.id)
                .unwrap();
            let card_after = repo.get_franchise(&franchise.id).unwrap();
            assert_eq!(card_after.items.len(), 2);
            assert!(
                repo.get_item(&book.id).is_ok(),
                "произведение осталось в библиотеке"
            );

            assert!(repo.delete_franchise(&franchise.id).unwrap());
            assert!(repo.list_franchises().unwrap().is_empty());
            // Произведения живут своей жизнью после удаления франшизы.
            assert!(repo.get_item(&dune1.id).is_ok());
        });
    }

    /// Валидация: пустое название, неизвестный режим порядка, чужие ID.
    #[test]
    fn franchise_validation() {
        let repo = repo_with(|repo| {
            let m = repo.create_item(&item("Фильм", "movie")).unwrap();
            assert!(repo
                .create_franchise(&FranchiseInput {
                    title: "  ".into(),
                    description: None,
                    cover: None,
                    order_mode: None,
                })
                .is_err());
            assert!(repo
                .create_franchise(&FranchiseInput {
                    title: "Х".repeat(121).into(),
                    description: None,
                    cover: None,
                    order_mode: None,
                })
                .is_err());
            assert!(repo
                .create_franchise(&FranchiseInput {
                    title: "Норм".into(),
                    description: None,
                    cover: None,
                    order_mode: Some("random".into()),
                })
                .is_err());
            let fr = repo
                .create_franchise(&FranchiseInput {
                    title: "Норм".into(),
                    description: None,
                    cover: None,
                    order_mode: None,
                })
                .unwrap();
            assert!(repo
                .add_item_to_franchise(&fr.id, "несуществующий", None)
                .is_err());
            assert!(repo.add_item_to_franchise("нет", &m.id, None).is_err());
            // Повторное добавление не дублирует, обновляет официальную позицию.
            repo.add_item_to_franchise(&fr.id, &m.id, None).unwrap();
            repo.add_item_to_franchise(&fr.id, &m.id, Some(5)).unwrap();
            let card = repo.get_franchise(&fr.id).unwrap();
            assert_eq!(card.items.len(), 1);
            assert_eq!(card.franchise.part_count, 1);
            // Официальная позиция видна в официальном режиме.
            repo.update_franchise(
                &fr.id,
                &FranchiseInput {
                    title: "Норм".into(),
                    description: None,
                    cover: None,
                    order_mode: Some("official".into()),
                },
            )
            .unwrap();
            let official = repo.get_franchise(&fr.id).unwrap();
            assert_eq!(official.items.len(), 1);
        });
    }

    /// Связь произведения с франшизами для карточки произведения.
    #[test]
    fn franchises_of_item_lists_membership() {
        let repo = repo_with(|repo| {
            let m = repo.create_item(&item("Alien", "movie")).unwrap();
            let f1 = repo
                .create_franchise(&FranchiseInput {
                    title: "Чужой (серия)".into(),
                    description: None,
                    cover: None,
                    order_mode: None,
                })
                .unwrap();
            let f2 = repo
                .create_franchise(&FranchiseInput {
                    title: "Вселенная Alien".into(),
                    description: None,
                    cover: None,
                    order_mode: None,
                })
                .unwrap();
            repo.add_item_to_franchise(&f1.id, &m.id, None).unwrap();
            repo.add_item_to_franchise(&f2.id, &m.id, None).unwrap();
            let memberships = repo.franchises_of_item(&m.id).unwrap();
            assert_eq!(memberships.len(), 2);
            assert!(memberships.iter().any(|f| f.title == "Чужой (серия)"));
        });
    }
}
