//! История рекомендаций: что советник предлагал, когда и по каким причинам,
//! и что пользователь выбрал, пропустил, начал или завершил.
//!
//! Источники — только реальные события `user_actions`; причины берутся из
//! записанного показа (`recommendation_shown` с деталями) и не выдумываются.
//! История локальна: наружу ничего не отправляется. Срок хранения настраивается
//! (`recommendationHistoryDays`, 0 — бессрочно), старые показы и обновления
//! убираются при старте; полную очистку пользователь запускает сам.

use crate::actions::action_type;
use crate::dto::RecommendationHistoryEntry;
use crate::error::Result;
use crate::repository::Repository;
use rusqlite::params;
use std::collections::HashMap;

impl Repository {
    /// История рекомендаций, новые записи сверху. Показ раскрывается в
    /// отдельные записи по произведениям; события без произведения
    /// (обновление подборки) остаются одной записью.
    pub fn recommendation_history(&self, limit: i64) -> Result<Vec<RecommendationHistoryEntry>> {
        let limit = limit.clamp(1, 2000) as usize;
        let actions = self.list_actions(5000)?;
        let titles = self.item_titles()?;
        let mut entries = Vec::new();
        for action in actions {
            match action.action_type.as_str() {
                action_type::RECOMMENDATION_SHOWN => {
                    let Some(value) = action.value.as_ref() else {
                        continue;
                    };
                    let ids = value
                        .get("itemIds")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>())
                        .unwrap_or_default();
                    // Причины/очки — из деталей показа; старые события их не
                    // содержат, и тогда причина остаётся неизвестной (None).
                    let details: HashMap<&str, (&str, Option<i64>)> = value
                        .get("items")
                        .and_then(|v| v.as_array())
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|d| {
                                    let id = d.get("id").and_then(|v| v.as_str())?;
                                    let reason =
                                        d.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                                    let score = d.get("score").and_then(|v| v.as_i64());
                                    Some((id, (reason, score)))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for id in ids {
                        let Some(title) = titles.get(id) else {
                            continue;
                        };
                        let (reason, score) = details.get(id).copied().unwrap_or(("", None));
                        entries.push(RecommendationHistoryEntry {
                            id: format!("{}:{}", action.id, id),
                            kind: "shown".into(),
                            at: action.created_at.clone(),
                            item_id: Some(id.to_string()),
                            item_title: Some(title.clone()),
                            reason: if reason.is_empty() {
                                None
                            } else {
                                Some(reason.to_string())
                            },
                            score,
                        });
                    }
                }
                action_type::RECOMMENDATIONS_REFRESHED => {
                    entries.push(RecommendationHistoryEntry {
                        id: action.id.clone(),
                        kind: "refreshed".into(),
                        at: action.created_at.clone(),
                        item_id: None,
                        item_title: None,
                        reason: None,
                        score: None,
                    });
                }
                action_type::CHOSEN
                | action_type::SKIPPED
                | action_type::STARTED
                | action_type::COMPLETED => {
                    let Some(item_id) = action.item_id.as_deref() else {
                        continue;
                    };
                    let Some(title) = titles.get(item_id) else {
                        continue;
                    };
                    let kind = match action.action_type.as_str() {
                        action_type::CHOSEN => "chosen",
                        action_type::SKIPPED => "skipped",
                        action_type::STARTED => "started",
                        _ => "completed",
                    };
                    entries.push(RecommendationHistoryEntry {
                        id: action.id.clone(),
                        kind: kind.into(),
                        at: action.created_at.clone(),
                        item_id: Some(item_id.to_string()),
                        item_title: Some(title.clone()),
                        reason: None,
                        score: None,
                    });
                }
                _ => {}
            }
            if entries.len() >= limit {
                break;
            }
        }
        entries.truncate(limit);
        Ok(entries)
    }

    /// Полная очистка истории рекомендаций (по явному действию пользователя):
    /// удаляются только показы и обновления подборки, остальные события
    /// (оценки, прогресс, статусы) не затрагиваются.
    pub fn clear_recommendation_history(&self) -> Result<i64> {
        let changed = self.conn().execute(
            "DELETE FROM user_actions WHERE action_type IN (?1, ?2)",
            params![
                action_type::RECOMMENDATION_SHOWN,
                action_type::RECOMMENDATIONS_REFRESHED
            ],
        )?;
        Ok(changed as i64)
    }

    /// Срок хранения: показы и обновления старше `days` дней удаляются.
    /// `days <= 0` — бессрочное хранение, ничего не удаляется.
    pub fn prune_recommendation_history(&self, days: i64) -> Result<i64> {
        if days <= 0 {
            return Ok(0);
        }
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        let changed = self.conn().execute(
            "DELETE FROM user_actions
             WHERE action_type IN (?1, ?2) AND created_at < ?3",
            params![
                action_type::RECOMMENDATION_SHOWN,
                action_type::RECOMMENDATIONS_REFRESHED,
                cutoff
            ],
        )?;
        Ok(changed as i64)
    }

    /// Названия всех записей, включая мягко удалённые: история показывает
    /// то, что действительно предлагалось, даже если запись потом убрали.
    fn item_titles(&self) -> Result<HashMap<String, String>> {
        let mut stmt = self.conn().prepare("SELECT id, title FROM media_items")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ItemPayload;
    use crate::repository::tests::repo_with;

    fn payload(title: &str) -> ItemPayload {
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
    fn history_records_shown_with_real_reasons_and_user_decisions() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&payload("Первое")).unwrap();
            let b = repo.create_item(&payload("Второе")).unwrap();
            repo.recommendations(&Default::default(), 8).unwrap();
            repo.choose_item(&a.id, None).unwrap();
            repo.skip_item(&b.id).unwrap();
            repo.complete_item(&b.id).unwrap();
        });
        let history = repo.recommendation_history(200).unwrap();
        assert!(!history.is_empty());
        // Новые сверху: последние решения пользователя раньше показов.
        let kinds: Vec<&str> = history.iter().map(|e| e.kind.as_str()).collect();
        assert!(kinds.contains(&"chosen"));
        assert!(kinds.contains(&"skipped"));
        assert!(kinds.contains(&"completed"));
        assert!(kinds.contains(&"shown"));
        let shown: Vec<_> = history.iter().filter(|e| e.kind == "shown").collect();
        assert!(shown.iter().all(|e| e.item_title.is_some()));
        assert!(
            shown.iter().any(|e| e.reason.is_some()),
            "причины берутся из записанного показа"
        );
        assert!(
            shown.iter().all(|e| e.score.is_some()),
            "очки показа сохранены"
        );
        // Порядок: время не возрастает.
        for pair in history.windows(2) {
            assert!(pair[0].at >= pair[1].at);
        }
    }

    #[test]
    fn old_shown_events_without_reasons_stay_honest() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&payload("Старое")).unwrap();
            // Легаси-показ без деталей: только itemIds.
            repo.record_shown_items(&[a.id]).unwrap();
        });
        let history = repo.recommendation_history(200).unwrap();
        let shown: Vec<_> = history.iter().filter(|e| e.kind == "shown").collect();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].reason, None, "причина не выдумывается");
        assert_eq!(shown[0].item_title.as_deref(), Some("Старое"));
    }

    #[test]
    fn prune_respects_retention_and_zero_means_forever() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&payload("Запись")).unwrap();
            repo.record_shown_items(&[a.id]).unwrap();
        });
        // Состариваем показ на 100 дней.
        repo.conn()
            .execute(
                "UPDATE user_actions SET created_at = ?1 WHERE action_type = 'recommendation_shown'",
                params![(chrono::Utc::now() - chrono::Duration::days(100)).to_rfc3339()],
            )
            .unwrap();
        assert_eq!(repo.prune_recommendation_history(90).unwrap(), 1);
        assert!(repo.recommendation_history(200).unwrap().is_empty());

        let repo2 = repo_with(|repo| {
            let a = repo.create_item(&payload("Запись")).unwrap();
            repo.record_shown_items(&[a.id]).unwrap();
        });
        repo2
            .conn()
            .execute(
                "UPDATE user_actions SET created_at = ?1 WHERE action_type = 'recommendation_shown'",
                params![(chrono::Utc::now() - chrono::Duration::days(100)).to_rfc3339()],
            )
            .unwrap();
        assert_eq!(repo2.prune_recommendation_history(0).unwrap(), 0);
        assert_eq!(repo2.recommendation_history(200).unwrap().len(), 1);
    }

    #[test]
    fn clear_removes_only_recommendation_events() {
        let repo = repo_with(|repo| {
            let a = repo.create_item(&payload("Запись")).unwrap();
            repo.recommendations(&Default::default(), 8).unwrap();
            repo.rate_item(&a.id, 7, None).unwrap();
            repo.record_action(None, "recommendations_refreshed", None)
                .unwrap();
        });
        let removed = repo.clear_recommendation_history().unwrap();
        assert!(removed >= 2);
        let history = repo.recommendation_history(200).unwrap();
        assert!(history.is_empty());
        // Оценка не пострадала.
        let actions = repo.list_actions(100).unwrap();
        assert!(actions.iter().any(|a| a.action_type == "rated"));
    }

    #[test]
    fn retention_preference_defaults_and_patch() {
        let repo = Repository::open_in_memory().unwrap();
        assert_eq!(
            repo.get_preferences().unwrap().recommendation_history_days,
            90
        );
        let updated = repo
            .update_preferences(&serde_json::json!({"recommendationHistoryDays": 30}))
            .unwrap();
        assert_eq!(updated.recommendation_history_days, 30);
        let forever = repo
            .update_preferences(&serde_json::json!({"recommendationHistoryDays": 0}))
            .unwrap();
        assert_eq!(forever.recommendation_history_days, 0);
        assert!(repo
            .update_preferences(&serde_json::json!({"recommendationHistoryDays": -5}))
            .is_err());
    }
}
