use crate::db::{Database, UpsertMessageInput};
use crate::error::{RelayError, Result};
use crate::mime::parse_raw_email;
use crate::models::{Account, AuthMethod, Folder, FolderRole, ProviderKind};
use crate::oauth::build_xoauth2_string;
use crate::providers::{classify_folder_role, clean_display_name};
use imap::types::{Flag, NameAttribute};
use imap::{Authenticator, Session};
use native_tls::{TlsConnector, TlsStream};
use std::net::TcpStream;

type ImapSession = Session<TlsStream<TcpStream>>;

struct XOAuth2Authenticator {
    payload: String,
}

impl Authenticator for XOAuth2Authenticator {
    type Response = String;

    fn process(&self, _challenge: &[u8]) -> Self::Response {
        self.payload.clone()
    }
}

#[derive(Debug, Clone)]
pub struct RemoteFolder {
    pub remote_name: String,
    pub display_name: String,
    pub role: FolderRole,
    pub delimiter: String,
}

#[derive(Debug, Clone, Default)]
pub struct FolderSyncDelta {
    pub new_messages: usize,
    pub flags_updated: usize,
    pub new_message_ids: Vec<String>,
}

fn connect_session(account: &Account, secret: &str) -> Result<ImapSession> {
    let tls = TlsConnector::builder().build()?;
    let domain = account.imap_host.as_str();
    let port = account.imap_port;

    let client = imap::connect((domain, port), domain, &tls)
        .map_err(|e| RelayError::Imap(format!("Failed to connect to {domain}:{port}: {e}")))?;

    let session = match account.auth_method {
        AuthMethod::AppPassword => client
            .login(&account.email, secret)
            .map_err(|(e, _)| RelayError::Auth(format!("IMAP login failed: {e}")))?,
        AuthMethod::OAuth2 => {
            let auth = XOAuth2Authenticator {
                payload: build_xoauth2_string(&account.email, secret),
            };
            client
                .authenticate("XOAUTH2", &auth)
                .map_err(|(e, _)| RelayError::Auth(format!("IMAP XOAUTH2 failed: {e}")))?
        }
    };
    Ok(session)
}

pub fn test_imap_connection(account: &Account, secret: &str) -> Result<usize> {
    let mut session = connect_session(account, secret)?;
    let list = session.list(Some(""), Some("*"))?;
    let count = list.iter().count();
    let _ = session.logout();
    Ok(count)
}

pub fn fetch_folders(account: &Account, secret: &str) -> Result<Vec<RemoteFolder>> {
    let mut session = connect_session(account, secret)?;
    let mailboxes = session.list(Some(""), Some("*"))?;
    let mut folders = Vec::new();

    for mb in mailboxes.iter() {
        let is_noselect = mb
            .attributes()
            .iter()
            .any(|attr| matches!(attr, NameAttribute::NoSelect));
        if is_noselect {
            continue;
        }
        let remote_name = mb.name().to_string();
        if remote_name.trim().is_empty() {
            continue;
        }
        let attrs: Vec<String> = mb
            .attributes()
            .iter()
            .map(|a| format_name_attr(a))
            .collect();
        let role = classify_folder_role(&remote_name, &attrs);
        let display_name = clean_display_name(&remote_name);
        let delimiter = mb.delimiter().unwrap_or("/").to_string();

        folders.push(RemoteFolder {
            remote_name,
            display_name,
            role,
            delimiter,
        });
    }

    let _ = session.logout();
    Ok(folders)
}

pub fn sync_folder_blocking(
    account: &Account,
    secret: &str,
    folder: &Folder,
    db: &Database,
    initial_limit: usize,
) -> Result<FolderSyncDelta> {
    let mut session = connect_session(account, secret)?;
    let delta = sync_folder_with_session(&mut session, account, folder, db, initial_limit)?;
    let _ = session.logout();
    Ok(delta)
}

pub fn sync_multiple_folders_blocking(
    account: &Account,
    secret: &str,
    folders: &[Folder],
    db: &Database,
    initial_limit: usize,
) -> Result<(usize, usize, usize, Vec<String>)> {
    let mut session = connect_session(account, secret)?;
    let mut synced_folders = 0usize;
    let mut total_new = 0usize;
    let mut total_flags = 0usize;
    let mut new_ids = Vec::new();

    for folder in folders {
        let delta = sync_folder_with_session(&mut session, account, folder, db, initial_limit)?;
        synced_folders += 1;
        total_new += delta.new_messages;
        total_flags += delta.flags_updated;
        new_ids.extend(delta.new_message_ids);
    }

    let _ = session.logout();
    Ok((synced_folders, total_new, total_flags, new_ids))
}

fn sync_folder_with_session(
    session: &mut ImapSession,
    account: &Account,
    folder: &Folder,
    db: &Database,
    initial_limit: usize,
) -> Result<FolderSyncDelta> {
    let mailbox = session.select(&folder.remote_name).map_err(|e| {
        RelayError::Imap(format!(
            "Failed to SELECT folder '{}': {e}",
            folder.remote_name
        ))
    })?;

    let remote_uid_validity = mailbox.uid_validity;
    let mut last_uid = folder.last_synced_uid;
    if let (Some(prev), Some(curr)) = (folder.uid_validity, remote_uid_validity) {
        if prev != curr {
            db.clear_folder_messages(&folder.id)?;
            last_uid = 0;
        }
    }

    let mut delta = FolderSyncDelta::default();
    let uids_to_fetch: Vec<u32> = if last_uid == 0 {
        let all = session.uid_search("ALL")?;
        let mut sorted: Vec<u32> = all.into_iter().collect();
        sorted.sort_unstable();
        if sorted.len() > initial_limit {
            sorted.split_off(sorted.len() - initial_limit)
        } else {
            sorted
        }
    } else {
        let search_query = format!("UID {}:*", last_uid.saturating_add(1));
        let found = session.uid_search(&search_query)?;
        let mut sorted: Vec<u32> = found.into_iter().filter(|&u| u > last_uid).collect();
        sorted.sort_unstable();
        sorted
    };

    let mut highest_uid = last_uid;
    for chunk in uids_to_fetch.chunks(25) {
        let seq = chunk
            .iter()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let fetches = session.uid_fetch(&seq, "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")?;

        for fetch in fetches.iter() {
            let Some(uid) = fetch.uid else {
                continue;
            };
            if uid > highest_uid {
                highest_uid = uid;
            }
            let Some(raw_body) = fetch.body() else {
                continue;
            };
            let parsed = parse_raw_email(raw_body);
            let (is_read, is_starred, is_answered) = parse_flags(fetch.flags());

            let (date_ts, date_iso) = if parsed.date_ts > 0 {
                (parsed.date_ts, parsed.date_iso)
            } else if let Some(internal) = fetch.internal_date() {
                (internal.timestamp(), internal.to_rfc3339())
            } else {
                (parsed.date_ts, parsed.date_iso)
            };

            let size_bytes = fetch.size.unwrap_or(raw_body.len() as u32) as u64;
            let msg_id = db.upsert_message_with_attachments(&UpsertMessageInput {
                account_id: account.id.clone(),
                folder_id: folder.id.clone(),
                uid,
                message_id_header: parsed.message_id_header,
                thread_id: parsed.thread_id,
                in_reply_to: parsed.in_reply_to,
                references_header: parsed.references_header,
                subject: parsed.subject,
                from_name: parsed.from_name,
                from_email: parsed.from_email,
                to_addrs: parsed.to_addrs,
                cc_addrs: parsed.cc_addrs,
                reply_to: parsed.reply_to,
                date_ts,
                date_iso,
                snippet: parsed.snippet,
                body_text: parsed.body_text,
                body_html: parsed.body_html,
                is_read,
                is_starred,
                is_answered,
                size_bytes,
                attachments: parsed.attachments,
            })?;
            delta.new_message_ids.push(msg_id);
            delta.new_messages += 1;
        }
    }

    // Reconcile flags for the 100 most recent local messages.
    let recent_uids = db.recent_uids_in_folder(&folder.id, 100)?;
    if !recent_uids.is_empty() {
        let seq = recent_uids
            .iter()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if let Ok(flag_fetches) = session.uid_fetch(&seq, "(UID FLAGS)") {
            for fetch in flag_fetches.iter() {
                if let Some(uid) = fetch.uid {
                    let (is_read, is_starred, is_answered) = parse_flags(fetch.flags());
                    if db.update_flags_by_uid(&folder.id, uid, is_read, is_starred, is_answered)? {
                        delta.flags_updated += 1;
                    }
                }
            }
        }
    }

    db.update_folder_sync_cursor(&folder.id, remote_uid_validity, highest_uid)?;
    db.recompute_folder_unread_count(&folder.id)?;
    Ok(delta)
}

pub fn set_message_flags_remote(
    account: &Account,
    secret: &str,
    remote_folder: &str,
    uid: u32,
    is_read: Option<bool>,
    is_starred: Option<bool>,
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.select(remote_folder)?;
    let uid_str = uid.to_string();
    if let Some(read) = is_read {
        let cmd = if read {
            "+FLAGS.SILENT (\\Seen)"
        } else {
            "-FLAGS.SILENT (\\Seen)"
        };
        session.uid_store(&uid_str, cmd)?;
    }
    if let Some(star) = is_starred {
        let cmd = if star {
            "+FLAGS.SILENT (\\Flagged)"
        } else {
            "-FLAGS.SILENT (\\Flagged)"
        };
        session.uid_store(&uid_str, cmd)?;
    }
    let _ = session.logout();
    Ok(())
}

pub fn archive_message_remote(
    account: &Account,
    secret: &str,
    source_remote_folder: &str,
    archive_remote_folder: Option<&str>,
    uid: u32,
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.select(source_remote_folder)?;
    let uid_str = uid.to_string();

    if account.provider == ProviderKind::Gmail {
        // Removing from INBOX in Gmail IMAP archives it (keeps it in All Mail).
        if source_remote_folder.eq_ignore_ascii_case("INBOX") {
            session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
            session.expunge()?;
        } else if let Some(dest) = archive_remote_folder {
            session.uid_copy(&uid_str, dest)?;
            session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
            session.expunge()?;
        }
    } else if let Some(dest) = archive_remote_folder {
        session.uid_copy(&uid_str, dest)?;
        session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
        session.expunge()?;
    }

    let _ = session.logout();
    Ok(())
}

pub fn move_message_remote(
    account: &Account,
    secret: &str,
    source_remote_folder: &str,
    dest_remote_folder: &str,
    uid: u32,
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.select(source_remote_folder)?;
    let uid_str = uid.to_string();
    session.uid_copy(&uid_str, dest_remote_folder)?;
    session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
    session.expunge()?;
    let _ = session.logout();
    Ok(())
}

pub fn delete_message_remote(
    account: &Account,
    secret: &str,
    source_remote_folder: &str,
    trash_remote_folder: Option<&str>,
    uid: u32,
    permanent: bool,
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.select(source_remote_folder)?;
    let uid_str = uid.to_string();

    let already_in_trash = trash_remote_folder
        .map(|t| t.eq_ignore_ascii_case(source_remote_folder))
        .unwrap_or(false);

    if !permanent && !already_in_trash {
        if let Some(trash) = trash_remote_folder {
            session.uid_copy(&uid_str, trash)?;
        }
    }
    session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
    session.expunge()?;
    let _ = session.logout();
    Ok(())
}

pub fn fetch_raw_message_remote(
    account: &Account,
    secret: &str,
    remote_folder: &str,
    uid: u32,
) -> Result<Vec<u8>> {
    let mut session = connect_session(account, secret)?;
    session.select(remote_folder)?;
    let fetches = session.uid_fetch(uid.to_string(), "BODY.PEEK[]")?;
    let raw = fetches
        .iter()
        .find_map(|f| f.body().map(|b| b.to_vec()))
        .ok_or_else(|| RelayError::NotFound(format!("Message UID {uid} not found on server")))?;
    let _ = session.logout();
    Ok(raw)
}

pub fn append_to_sent_remote(
    account: &Account,
    secret: &str,
    sent_remote_folder: &str,
    raw_rfc822: &[u8],
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.append(sent_remote_folder, raw_rfc822)?;
    let _ = session.logout();
    Ok(())
}

pub fn create_folder_remote(account: &Account, secret: &str, folder_name: &str) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.create(folder_name).map_err(|e| {
        RelayError::Imap(format!("Failed to create folder '{folder_name}': {e}"))
    })?;
    let _ = session.subscribe(folder_name);
    let _ = session.logout();
    Ok(())
}

pub fn rename_folder_remote(
    account: &Account,
    secret: &str,
    old_name: &str,
    new_name: &str,
) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.rename(old_name, new_name).map_err(|e| {
        RelayError::Imap(format!(
            "Failed to rename folder '{old_name}' to '{new_name}': {e}"
        ))
    })?;
    let _ = session.subscribe(new_name);
    let _ = session.logout();
    Ok(())
}

pub fn delete_folder_remote(account: &Account, secret: &str, folder_name: &str) -> Result<()> {
    let mut session = connect_session(account, secret)?;
    session.delete(folder_name).map_err(|e| {
        RelayError::Imap(format!("Failed to delete folder '{folder_name}': {e}"))
    })?;
    let _ = session.logout();
    Ok(())
}

fn parse_flags(flags: &[Flag<'_>]) -> (bool, bool, bool) {
    let mut is_read = false;
    let mut is_starred = false;
    let mut is_answered = false;
    for flag in flags {
        match flag {
            Flag::Seen => is_read = true,
            Flag::Flagged => is_starred = true,
            Flag::Answered => is_answered = true,
            _ => {}
        }
    }
    (is_read, is_starred, is_answered)
}

fn format_name_attr(attr: &NameAttribute<'_>) -> String {
    match attr {
        NameAttribute::NoInferiors => "\\Noinferiors".to_string(),
        NameAttribute::NoSelect => "\\Noselect".to_string(),
        NameAttribute::Marked => "\\Marked".to_string(),
        NameAttribute::Unmarked => "\\Unmarked".to_string(),
        NameAttribute::Custom(s) => s.to_string(),
    }
}
