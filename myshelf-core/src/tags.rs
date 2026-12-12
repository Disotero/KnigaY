//! Пользовательские теги произведений.
//!
//! Теги хранятся в `media_items.tags` (JSON-массив) и не ограничены
//! предустановленным списком: пользователь создаёт любой тег в форме
//! произведения, переименовывает и удаляет его глобально. Это же поле
//! используется событийными календарями как точный тематический сигнал.

use crate::dto::TagInfo;
use crate::error::{MyShelfError, Result};
use crate::repository::Repository;
use std::collections::BTreeMap;

pub const MAX_TAG_LENGTH: usize = 40;
pub const MAX_TAGS_PER_ITEM: usize = 30;

/// Нормализует теги: обрезает пробелы, убирает пустые, ограничивает длину,
/// приводит к уникальности без учёта регистра (первое написание сохраняется).
pub fn normalize_tags(tags: &[String]) -> Result<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for raw in tags {
        let tag = raw.trim();
        if tag.is_empty() {
            continue;
        }
        if tag.chars().count() > MAX_TAG_LENGTH {
            return Err(MyShelfError::Validation(format!(
                "Тег длиннее {MAX_TAG_LENGTH} символов"
            )));
        }
        let key = tag.to_lowercase();
        if seen.insert(key) {
            result.push(tag.to_string());
        }
    }
    if result.len() > MAX_TAGS_PER_ITEM {
        return Err(MyShelfError::Validation(format!(
            "Не больше {MAX_TAGS_PER_ITEM} тегов на произведение"
        )));
    }
    Ok(result)
}

impl Repository {
    /// Все теги библиотеки с количеством произведений, отсортированные по имени.
    pub fn list_tags(&self) -> Result<Vec<TagInfo>> {
        let items = self.list_items(&crate::dto::ItemFilters::default())?;
        let mut counts: BTreeMap<String, (String, i64)> = BTreeMap::new();
        for item in items {
            let mut seen = std::collections::HashSet::new();
            for tag in item.tags {
                let trimmed = tag.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let key = trimmed.to_lowercase();
                if !seen.insert(key.clone()) {
                    continue;
                }
                counts
                    .entry(key)
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert_with(|| (trimmed.to_string(), 1));
            }
        }
        Ok(counts
            .into_values()
            .map(|(name, count)| TagInfo { name, count })
            .collect())
    }

    /// Глобальное переименование тега во всех произведениях.
    /// Возвращает число изменённых записей.
    pub fn rename_tag(&self, old: &str, new: &str) -> Result<i64> {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() {
            return Err(MyShelfError::Validation("Старый тег не указан".into()));
        }
        if new.is_empty() {
            return Err(MyShelfError::Validation(
                "Новый тег не может быть пустым".into(),
            ));
        }
        if new.chars().count() > MAX_TAG_LENGTH {
            return Err(MyShelfError::Validation(format!(
                "Тег длиннее {MAX_TAG_LENGTH} символов"
            )));
        }
        if old.eq_ignore_ascii_case(new) {
            return Ok(0);
        }
        self.mutate_tags(|tags| {
            let mut changed = false;
            for tag in tags.iter_mut() {
                if tag.eq_ignore_ascii_case(old) {
                    *tag = new.to_string();
                    changed = true;
                }
            }
            changed
        })
    }

    /// Глобальное удаление тега из всех произведений.
    /// Возвращает число изменённых записей.
    pub fn delete_tag(&self, tag: &str) -> Result<i64> {
        let tag = tag.trim();
        if tag.is_empty() {
            return Err(MyShelfError::Validation("Тег не указан".into()));
        }
        self.mutate_tags(|tags| {
            let before = tags.len();
            tags.retain(|value| !value.eq_ignore_ascii_case(tag));
            before != tags.len()
        })
    }

    fn mutate_tags(&self, mutator: impl Fn(&mut Vec<String>) -> bool) -> Result<i64> {
        let rows: Vec<(String, String)> = {
            let mut stmt = self
                .conn()
                .prepare("SELECT id, tags FROM media_items WHERE deleted = 0")?;
            let rows = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        };
        let tx = self.conn().unchecked_transaction()?;
        let mut changed = 0i64;
        for (id, raw) in rows {
            let mut tags: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
            if !mutator(&mut tags) {
                continue;
            }
            let normalized = normalize_tags(&tags)?;
            tx.execute(
                "UPDATE media_items SET tags = ?2, updated_at = ?3 WHERE id = ?1",
                rusqlite::params![id, serde_json::to_string(&normalized)?, now_rfc3339()],
            )?;
            changed += 1;
        }
        tx.commit()?;
        Ok(changed)
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;

    fn item(title: &str, tags: &[&str]) -> ItemPayload {
        ItemPayload {
            title: Some(title.into()),
            item_type: Some("movie".into()),
            tags: Some(tags.iter().map(|t| t.to_string()).collect()),
            status: Some("want".into()),
            priority: Some(2),
            ..Default::default()
        }
    }

    #[test]
    fn normalize_trims_dedups_and_validates() {
        let tags = normalize_tags(&[
            " Christmas ".into(),
            "christmas".into(),
            "".into(),
            "new-year".into(),
        ])
        .unwrap();
        assert_eq!(tags, vec!["Christmas", "new-year"]);
        assert!(normalize_tags(&["x".repeat(41)]).is_err());
        let too_many: Vec<String> = (0..31).map(|i| format!("tag-{i}")).collect();
        assert!(normalize_tags(&too_many).is_err());
    }

    #[test]
    fn tags_saved_on_create_and_update() {
        let repo = repo_with(|repo| {
            let created = repo.create_item(&item("A", &["cozy", "winter"])).unwrap();
            assert_eq!(created.tags, vec!["cozy", "winter"]);
            let updated = repo
                .update_item(
                    &created.id,
                    &ItemPayload {
                        tags: Some(vec!["cozy".into(), "christmas".into()]),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(updated.tags, vec!["cozy", "christmas"]);
        });
        let _ = repo;
    }

    #[test]
    fn list_rename_delete_tags() {
        let repo = repo_with(|repo| {
            repo.create_item(&item("A", &["cozy", "winter"])).unwrap();
            repo.create_item(&item("B", &["Cozy", "marathon"])).unwrap();
        });
        let tags = repo.list_tags().unwrap();
        assert_eq!(
            tags,
            vec![
                TagInfo {
                    name: "Cozy".into(),
                    count: 2
                },
                TagInfo {
                    name: "marathon".into(),
                    count: 1
                },
                TagInfo {
                    name: "winter".into(),
                    count: 1
                }
            ]
        );

        assert_eq!(repo.rename_tag("cozy", "уют").unwrap(), 2);
        let renamed = repo.list_tags().unwrap();
        assert!(renamed.iter().any(|t| t.name == "уют" && t.count == 2));

        assert_eq!(repo.delete_tag("уют").unwrap(), 2);
        let after = repo.list_tags().unwrap();
        assert!(after.iter().all(|t| t.name != "уют"));
        let items = repo.list_items(&Default::default()).unwrap();
        assert!(
            items
                .iter()
                .all(|i| !i.tags.iter().any(|tag| tag.eq_ignore_ascii_case("уют"))),
            "удалённый тег исчезает из всех произведений"
        );
    }

    #[test]
    fn invalid_tag_operations_rejected() {
        let repo = repo_with(|_| {});
        assert!(repo.rename_tag("", "x").is_err());
        assert!(repo.rename_tag("x", "").is_err());
        assert!(repo.delete_tag(" ").is_err());
    }
}
