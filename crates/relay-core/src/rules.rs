use crate::error::{RelayError, Result};
use crate::models::{EmailRule, FolderRole, MessageDetail, RuleActions, RuleConditions, RuleMatchMode};

fn non_empty_opt(val: &Option<String>) -> Option<String> {
    val.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn validate_rule(
    name: &str,
    conditions: &RuleConditions,
    actions: &RuleActions,
) -> Result<()> {
    if name.trim().is_empty() {
        return Err(RelayError::InvalidInput(
            "Rule name cannot be empty.".to_string(),
        ));
    }

    let has_condition = non_empty_opt(&conditions.from_contains).is_some()
        || non_empty_opt(&conditions.to_contains).is_some()
        || non_empty_opt(&conditions.subject_contains).is_some()
        || non_empty_opt(&conditions.body_contains).is_some()
        || conditions.has_attachments.is_some();

    if !has_condition {
        return Err(RelayError::InvalidInput(
            "Rule must include at least one condition (from, to, subject, body, or has_attachments)."
                .to_string(),
        ));
    }

    let move_folder = non_empty_opt(&actions.move_to_folder);
    let has_action = move_folder.is_some()
        || actions.archive
        || actions.mark_read
        || actions.mark_starred
        || actions.move_to_trash;

    if !has_action {
        return Err(RelayError::InvalidInput(
            "Rule must include at least one action (move_to_folder, archive, mark_read, mark_starred, or move_to_trash)."
                .to_string(),
        ));
    }

    if actions.move_to_trash && (move_folder.is_some() || actions.archive) {
        return Err(RelayError::InvalidInput(
            "Conflicting rule actions: move_to_trash cannot be combined with move_to_folder or archive."
                .to_string(),
        ));
    }

    if actions.archive && move_folder.is_some() {
        return Err(RelayError::InvalidInput(
            "Conflicting rule actions: archive cannot be combined with move_to_folder."
                .to_string(),
        ));
    }

    Ok(())
}

pub fn rule_matches_message(rule: &EmailRule, msg: &MessageDetail) -> bool {
    if let Some(ref aid) = rule.account_id {
        if aid != &msg.summary.account_id {
            return false;
        }
    }

    let expected_role = rule
        .conditions
        .source_folder_role
        .unwrap_or(FolderRole::Inbox);
    if msg.summary.folder_role != expected_role {
        return false;
    }

    let mut checks: Vec<bool> = Vec::new();

    if let Some(needle) = non_empty_opt(&rule.conditions.from_contains) {
        let n = needle.to_ascii_lowercase();
        let hit = msg.summary.from_email.to_ascii_lowercase().contains(&n)
            || msg.summary.from_name.to_ascii_lowercase().contains(&n);
        checks.push(hit);
    }

    if let Some(needle) = non_empty_opt(&rule.conditions.to_contains) {
        let n = needle.to_ascii_lowercase();
        let hit = msg
            .summary
            .to_addrs
            .iter()
            .chain(msg.cc_addrs.iter())
            .any(|addr| addr.to_ascii_lowercase().contains(&n));
        checks.push(hit);
    }

    if let Some(needle) = non_empty_opt(&rule.conditions.subject_contains) {
        let n = needle.to_ascii_lowercase();
        checks.push(msg.summary.subject.to_ascii_lowercase().contains(&n));
    }

    if let Some(needle) = non_empty_opt(&rule.conditions.body_contains) {
        let n = needle.to_ascii_lowercase();
        checks.push(msg.body_text.to_ascii_lowercase().contains(&n));
    }

    if let Some(want_attach) = rule.conditions.has_attachments {
        checks.push(msg.summary.has_attachments == want_attach);
    }

    if checks.is_empty() {
        return false;
    }

    match rule.match_mode {
        RuleMatchMode::All => checks.into_iter().all(|c| c),
        RuleMatchMode::Any => checks.into_iter().any(|c| c),
    }
}

pub fn describe_actions(actions: &RuleActions) -> Vec<String> {
    let mut out = Vec::new();
    if actions.mark_read {
        out.push("mark_read".to_string());
    }
    if actions.mark_starred {
        out.push("mark_starred".to_string());
    }
    if let Some(folder) = non_empty_opt(&actions.move_to_folder) {
        out.push(format!("move_to_folder:{folder}"));
    } else if actions.archive {
        out.push("archive".to_string());
    } else if actions.move_to_trash {
        out.push("move_to_trash".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MessageSummary, ProviderKind};

    fn sample_message(folder_role: FolderRole, has_attachments: bool) -> MessageDetail {
        MessageDetail {
            summary: MessageSummary {
                id: "m-1".to_string(),
                account_id: "acc-1".to_string(),
                account_email: "me@gmail.com".to_string(),
                account_provider: ProviderKind::Gmail,
                folder_id: "f-1".to_string(),
                folder_name: "Inbox".to_string(),
                folder_role,
                uid: 10,
                message_id_header: None,
                thread_id: "t-1".to_string(),
                subject: "Monthly Receipt #123".to_string(),
                from_name: "Acme Billing".to_string(),
                from_email: "billing@acme.com".to_string(),
                to_addrs: vec!["me@gmail.com".to_string()],
                date_ts: 1_700_000_000,
                date_iso: "2023-11-14T22:13:20Z".to_string(),
                snippet: "Your receipt is attached.".to_string(),
                is_read: false,
                is_starred: false,
                is_answered: false,
                has_attachments,
                size_bytes: 512,
            },
            cc_addrs: vec!["finance@acme.com".to_string()],
            reply_to: None,
            in_reply_to: None,
            references_header: None,
            body_text: "Thank you for your payment of $49.".to_string(),
            body_html: None,
            attachments: vec![],
        }
    }

    fn base_rule(match_mode: RuleMatchMode) -> EmailRule {
        EmailRule {
            id: "r-1".to_string(),
            name: "Receipts".to_string(),
            account_id: Some("acc-1".to_string()),
            enabled: true,
            priority: 100,
            stop_processing: false,
            match_mode,
            conditions: RuleConditions {
                from_contains: Some("ACME".to_string()),
                subject_contains: Some("receipt".to_string()),
                ..Default::default()
            },
            actions: RuleActions {
                move_to_folder: Some("Receipts".to_string()),
                mark_read: true,
                ..Default::default()
            },
            created_at: "2026-12-19T00:00:00Z".to_string(),
            updated_at: "2026-12-19T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn validates_required_and_conflicting_fields() {
        assert!(validate_rule(
            "",
            &RuleConditions {
                from_contains: Some("a@b.com".to_string()),
                ..Default::default()
            },
            &RuleActions {
                mark_read: true,
                ..Default::default()
            }
        )
        .is_err());

        assert!(validate_rule("NoCond", &RuleConditions::default(), &RuleActions {
            archive: true,
            ..Default::default()
        })
        .is_err());

        assert!(validate_rule(
            "NoAct",
            &RuleConditions {
                subject_contains: Some("hi".to_string()),
                ..Default::default()
            },
            &RuleActions::default()
        )
        .is_err());

        assert!(validate_rule(
            "Conflict",
            &RuleConditions {
                subject_contains: Some("hi".to_string()),
                ..Default::default()
            },
            &RuleActions {
                move_to_trash: true,
                archive: true,
                ..Default::default()
            }
        )
        .is_err());

        assert!(validate_rule(
            "Valid",
            &RuleConditions {
                has_attachments: Some(true),
                ..Default::default()
            },
            &RuleActions {
                move_to_folder: Some("Invoices".to_string()),
                mark_starred: true,
                ..Default::default()
            }
        )
        .is_ok());
    }

    #[test]
    fn matches_all_any_folder_scope_and_attachments() {
        let msg = sample_message(FolderRole::Inbox, true);
        let mut rule = base_rule(RuleMatchMode::All);

        assert!(rule_matches_message(&rule, &msg));

        // Folder role defaults to Inbox; Sent should not match.
        let sent_msg = sample_message(FolderRole::Sent, true);
        assert!(!rule_matches_message(&rule, &sent_msg));

        // Account scope mismatch.
        rule.account_id = Some("acc-other".to_string());
        assert!(!rule_matches_message(&rule, &msg));
        rule.account_id = None;
        assert!(rule_matches_message(&rule, &msg));

        // ALL fails when one condition fails; ANY still matches.
        rule.conditions.body_contains = Some("nonexistent phrase".to_string());
        assert!(!rule_matches_message(&rule, &msg));
        rule.match_mode = RuleMatchMode::Any;
        assert!(rule_matches_message(&rule, &msg));

        // Attachment condition.
        rule.match_mode = RuleMatchMode::All;
        rule.conditions = RuleConditions {
            has_attachments: Some(false),
            ..Default::default()
        };
        assert!(!rule_matches_message(&rule, &msg));
        rule.conditions.has_attachments = Some(true);
        assert!(rule_matches_message(&rule, &msg));

        assert_eq!(
            describe_actions(&rule.actions),
            vec!["mark_read", "move_to_folder:Receipts"]
        );
    }
}
