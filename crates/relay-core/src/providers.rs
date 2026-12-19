use crate::models::{FolderRole, ProviderKind};

#[derive(Debug, Clone)]
pub struct ProviderPreset {
    pub kind: ProviderKind,
    pub label: &'static str,
    pub imap_host: &'static str,
    pub imap_port: u16,
    pub smtp_host: &'static str,
    pub smtp_port: u16,
    pub smtp_use_ssl: bool,
    pub auto_saves_sent: bool,
    pub app_password_help_url: &'static str,
}

pub fn preset_for(kind: ProviderKind) -> ProviderPreset {
    match kind {
        ProviderKind::Gmail => ProviderPreset {
            kind,
            label: "Gmail",
            imap_host: "imap.gmail.com",
            imap_port: 993,
            smtp_host: "smtp.gmail.com",
            smtp_port: 465,
            smtp_use_ssl: true,
            auto_saves_sent: true,
            app_password_help_url: "https://myaccount.google.com/apppasswords",
        },
        ProviderKind::Yahoo => ProviderPreset {
            kind,
            label: "Yahoo Mail",
            imap_host: "imap.mail.yahoo.com",
            imap_port: 993,
            smtp_host: "smtp.mail.yahoo.com",
            smtp_port: 465,
            smtp_use_ssl: true,
            auto_saves_sent: true,
            app_password_help_url: "https://login.yahoo.com/myaccount/security/app-password",
        },
        ProviderKind::Custom => ProviderPreset {
            kind,
            label: "Custom IMAP/SMTP",
            imap_host: "",
            imap_port: 993,
            smtp_host: "",
            smtp_port: 465,
            smtp_use_ssl: true,
            auto_saves_sent: false,
            app_password_help_url: "",
        },
    }
}

pub fn classify_folder_role(remote_name: &str, attrs: &[String]) -> FolderRole {
    // 1. Prefer RFC 6154 / IMAP special-use attributes.
    for attr in attrs {
        match attr.trim().to_ascii_lowercase().as_str() {
            "\\sent" => return FolderRole::Sent,
            "\\drafts" => return FolderRole::Drafts,
            "\\trash" => return FolderRole::Trash,
            "\\junk" | "\\spam" => return FolderRole::Spam,
            "\\archive" => return FolderRole::Archive,
            "\\flagged" => return FolderRole::Starred,
            "\\all" => return FolderRole::AllMail,
            "\\inbox" => return FolderRole::Inbox,
            _ => {}
        }
    }

    // 2. Fallback to well-known Gmail / Yahoo / standard names.
    let lower = remote_name.trim().to_ascii_lowercase();
    let base = lower
        .strip_prefix("[gmail]/")
        .or_else(|| lower.strip_prefix("[google mail]/"))
        .unwrap_or(&lower);

    match base {
        "inbox" => FolderRole::Inbox,
        "sent" | "sent mail" | "sent messages" | "sent items" => FolderRole::Sent,
        "draft" | "drafts" => FolderRole::Drafts,
        "trash" | "deleted" | "deleted items" | "deleted messages" | "bin" => FolderRole::Trash,
        "spam" | "junk" | "bulk" | "bulk mail" => FolderRole::Spam,
        "archive" | "archived" => FolderRole::Archive,
        "starred" | "flagged" => FolderRole::Starred,
        "all mail" | "all" => FolderRole::AllMail,
        _ => FolderRole::Custom,
    }
}

pub fn clean_display_name(remote_name: &str) -> String {
    let trimmed = remote_name.trim();
    if trimmed.eq_ignore_ascii_case("INBOX") {
        return "Inbox".to_string();
    }
    if let Some(rest) = trimmed
        .strip_prefix("[Gmail]/")
        .or_else(|| trimmed.strip_prefix("[Google Mail]/"))
    {
        return rest.to_string();
    }
    if trimmed.eq_ignore_ascii_case("Bulk") || trimmed.eq_ignore_ascii_case("Bulk Mail") {
        return "Spam".to_string();
    }
    trimmed.to_string()
}

pub fn folder_sort_rank(role: FolderRole) -> u8 {
    match role {
        FolderRole::Inbox => 0,
        FolderRole::Starred => 1,
        FolderRole::Sent => 2,
        FolderRole::Drafts => 3,
        FolderRole::Archive => 4,
        FolderRole::AllMail => 5,
        FolderRole::Spam => 6,
        FolderRole::Trash => 7,
        FolderRole::Custom => 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_gmail_and_yahoo_folders() {
        assert_eq!(classify_folder_role("INBOX", &[]), FolderRole::Inbox);
        assert_eq!(
            classify_folder_role("[Gmail]/Sent Mail", &[]),
            FolderRole::Sent
        );
        assert_eq!(
            classify_folder_role("[Gmail]/All Mail", &["\\All".to_string()]),
            FolderRole::AllMail
        );
        assert_eq!(
            classify_folder_role("[Gmail]/Spam", &["\\Junk".to_string()]),
            FolderRole::Spam
        );
        assert_eq!(classify_folder_role("Bulk", &[]), FolderRole::Spam);
        assert_eq!(classify_folder_role("Trash", &[]), FolderRole::Trash);
        assert_eq!(classify_folder_role("Work", &[]), FolderRole::Custom);
    }

    #[test]
    fn cleans_display_names() {
        assert_eq!(clean_display_name("INBOX"), "Inbox");
        assert_eq!(clean_display_name("[Gmail]/Sent Mail"), "Sent Mail");
        assert_eq!(clean_display_name("[Gmail]/Trash"), "Trash");
        assert_eq!(clean_display_name("Bulk"), "Spam");
        assert_eq!(clean_display_name("Receipts"), "Receipts");
    }
}
