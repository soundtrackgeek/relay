use crate::db::{Database, UpsertMessageInput};
use crate::error::{RelayError, Result};
use crate::mime::parse_raw_email;
use crate::models::{
    Account, AuthMethod, Folder, FolderRole, ProviderKind, SearchRequest, ServerSearchResult,
};
use crate::oauth::build_xoauth2_string;
use crate::providers::{classify_folder_role, clean_display_name};
use imap::types::{Flag, NameAttribute};
use imap::{Authenticator, Session};
use native_tls::{TlsConnector, TlsStream};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

type ImapSession = Session<TlsStream<TcpStream>>;

const IMAP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IMAP_IO_TIMEOUT: Duration = Duration::from_secs(45);
const IMAP_BATCH_CHUNK_SIZE: usize = 50;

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

    let addrs: Vec<_> = (domain, port)
        .to_socket_addrs()
        .map_err(|e| RelayError::Imap(format!("Failed to resolve {domain}:{port}: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(RelayError::Imap(format!(
            "Failed to resolve {domain}:{port}: no addresses returned"
        )));
    }

    let mut last_err = None;
    let mut tcp_stream = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, IMAP_CONNECT_TIMEOUT) {
            Ok(s) => {
                tcp_stream = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let stream = tcp_stream.ok_or_else(|| {
        RelayError::Imap(format!(
            "Failed to connect to {domain}:{port}: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "connection failed".to_string())
        ))
    })?;

    let _ = stream.set_read_timeout(Some(IMAP_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IMAP_IO_TIMEOUT));

    let ssl_stream = tls
        .connect(domain, stream)
        .map_err(|e| RelayError::Imap(format!("TLS handshake failed for {domain}:{port}: {e}")))?;
    let mut client = imap::Client::new(ssl_stream);
    client
        .read_greeting()
        .map_err(|e| RelayError::Imap(format!("Failed to read IMAP greeting from {domain}:{port}: {e}")))?;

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
        let decoded_name = decode_mutf7(&remote_name);
        let role = classify_folder_role(&decoded_name, &attrs);
        let display_name = clean_display_name(&decoded_name);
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

fn sync_folder_with_session<T: Read + Write>(
    session: &mut Session<T>,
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
    // UIDs the server still has, covering at least every UID cached locally.
    let mut server_uids: Option<Vec<u32>> = None;
    let uids_to_fetch: Vec<u32> = if last_uid == 0 {
        let all = session.uid_search("ALL")?;
        let mut sorted: Vec<u32> = all.into_iter().collect();
        sorted.sort_unstable();
        server_uids = Some(sorted.clone());
        if sorted.len() > initial_limit {
            sorted.split_off(sorted.len() - initial_limit)
        } else {
            sorted
        }
    } else {
        // Search from the oldest cached UID so one query finds both new mail and mail that was
        // deleted or moved by another client.
        let next_uid = last_uid.saturating_add(1);
        let start = db
            .min_uid_in_folder(&folder.id)?
            .map_or(next_uid, |min| min.min(next_uid));
        let mut sorted: Vec<u32> = session
            .uid_search(format!("UID {start}:*"))?
            .into_iter()
            .collect();
        sorted.sort_unstable();
        // `n:*` always matches the last message of a non-empty mailbox, so an empty answer there is
        // bogus and must not wipe the local cache.
        if !sorted.is_empty() || mailbox.exists == 0 {
            server_uids = Some(sorted.clone());
        }
        sorted.retain(|&u| u > last_uid);
        sorted
    };

    let mut highest_uid = last_uid;
    for chunk in uids_to_fetch.chunks(25) {
        for (uid, stored) in fetch_and_store(session, account, folder, db, chunk)? {
            highest_uid = highest_uid.max(uid);
            if let Some(msg_id) = stored {
                delta.new_message_ids.push(msg_id);
                delta.new_messages += 1;
            }
        }
    }

    // Also drops moved-message placeholders that the fetch above did not match.
    if let Some(ref server_uids) = server_uids {
        db.retain_folder_uids(&folder.id, server_uids)?;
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

/// Download messages by UID into the cache. Returns each UID with its local id, or `None` if the
/// server sent no body for it.
fn fetch_and_store<T: Read + Write>(
    session: &mut Session<T>,
    account: &Account,
    folder: &Folder,
    db: &Database,
    uids: &[u32],
) -> Result<Vec<(u32, Option<String>)>> {
    let seq = uids
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let fetches = session.uid_fetch(&seq, "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")?;

    let mut stored = Vec::new();
    for fetch in fetches.iter() {
        let Some(uid) = fetch.uid else {
            continue;
        };
        let Some(raw_body) = fetch.body() else {
            stored.push((uid, None));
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

        if let Some(ref header) = parsed.message_id_header {
            db.adopt_pending_uid(&folder.id, header, uid)?;
        }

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
        stored.push((uid, Some(msg_id)));
    }
    Ok(stored)
}

/// Most messages one server search downloads per folder, and per account.
const SEARCH_FOLDER_LIMIT: usize = 100;
const SEARCH_ACCOUNT_LIMIT: usize = 400;

/// Build IMAP SEARCH criteria matching every word of `query` anywhere in a message.
/// Returns `None` if the query has no searchable words.
fn build_search_criteria(query: &str, unread_only: bool, starred_only: bool) -> Option<String> {
    let mut parts = Vec::new();
    for token in query.split_whitespace() {
        let word: String = token
            .chars()
            .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
            .collect();
        if word.is_empty() || matches!(word.to_ascii_uppercase().as_str(), "AND" | "OR" | "NOT") {
            continue;
        }
        if word.is_ascii() {
            parts.push(format!("TEXT \"{word}\""));
        } else {
            // Quoted strings are ASCII-only, so send a non-synchronizing literal (RFC 7888).
            parts.push(format!("TEXT {{{}+}}\r\n{word}", word.len()));
        }
    }
    if parts.is_empty() {
        return None;
    }
    if unread_only {
        parts.insert(0, "UNSEEN".to_string());
    }
    if starred_only {
        parts.insert(0, "FLAGGED".to_string());
    }
    let criteria = parts.join(" ");
    Some(if criteria.is_ascii() {
        criteria
    } else {
        format!("CHARSET UTF-8 {criteria}")
    })
}

/// Search `folders` on the mail server, downloading matches that are not cached yet.
/// `on_hits` receives local ids as they become available. Set `cancelled` to stop early.
pub fn search_folders_blocking(
    account: &Account,
    secret: &str,
    folders: &[Folder],
    db: &Database,
    req: &SearchRequest,
    cancelled: &AtomicBool,
    on_hits: &dyn Fn(&[String]),
) -> Result<ServerSearchResult> {
    let mut session = connect_session(account, secret)?;
    let result =
        search_folders_with_session(&mut session, account, folders, db, req, cancelled, on_hits)?;
    let _ = session.logout();
    Ok(result)
}

fn search_folders_with_session<T: Read + Write>(
    session: &mut Session<T>,
    account: &Account,
    folders: &[Folder],
    db: &Database,
    req: &SearchRequest,
    cancelled: &AtomicBool,
    on_hits: &dyn Fn(&[String]),
) -> Result<ServerSearchResult> {
    let mut result = ServerSearchResult {
        account_email: account.email.clone(),
        ..Default::default()
    };
    let Some(criteria) = build_search_criteria(&req.query, req.unread_only, req.starred_only)
    else {
        return Ok(result);
    };
    let dedupe_all_mail =
        req.folder_id.is_none() && req.folder_role.is_none() && req.folder_name.is_none();
    let mut budget = SEARCH_ACCOUNT_LIMIT;

    for folder in folders {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let mut hits = FolderHits::default();
        let outcome = search_folder(
            session,
            account,
            folder,
            db,
            &criteria,
            dedupe_all_mail,
            cancelled,
            &mut budget,
            &mut hits,
            on_hits,
        );
        result.message_ids.append(&mut hits.ids);
        result.truncated |= hits.truncated;
        db.recompute_folder_unread_count(&folder.id)?;
        match outcome {
            Ok(()) => result.folders_searched += 1,
            Err(e) => {
                result.errors.push(format!("{}: {e}", folder.display_name));
                // The connection is unusable after a transport failure; keep what was found.
                if e.is_fatal {
                    break;
                }
            }
        }
    }
    Ok(result)
}

#[derive(Default)]
struct FolderHits {
    ids: Vec<String>,
    truncated: bool,
}

struct SearchError {
    message: String,
    is_fatal: bool,
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<imap::error::Error> for SearchError {
    fn from(e: imap::error::Error) -> Self {
        Self {
            is_fatal: is_fatal_transport_error(&e),
            message: e.to_string(),
        }
    }
}

impl From<RelayError> for SearchError {
    fn from(e: RelayError) -> Self {
        Self {
            message: e.to_string(),
            is_fatal: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn search_folder<T: Read + Write>(
    session: &mut Session<T>,
    account: &Account,
    folder: &Folder,
    db: &Database,
    criteria: &str,
    dedupe_all_mail: bool,
    cancelled: &AtomicBool,
    budget: &mut usize,
    hits: &mut FolderHits,
    on_hits: &dyn Fn(&[String]),
) -> std::result::Result<(), SearchError> {
    let mailbox = session.examine(&folder.remote_name)?;
    if mailbox.exists == 0 {
        return Ok(());
    }
    if let Some(current) = mailbox.uid_validity {
        // Re-read: a sync may have updated the folder since the search started.
        let known = db.get_folder(&folder.id)?.and_then(|f| f.uid_validity);
        if known != Some(current) {
            if known.is_some() {
                db.clear_folder_messages(&folder.id)?;
            }
            db.set_folder_uid_validity(&folder.id, current)?;
        }
    }

    let mut uids: Vec<u32> = session.uid_search(criteria)?.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    if uids.len() > SEARCH_FOLDER_LIMIT {
        uids.truncate(SEARCH_FOLDER_LIMIT);
        hits.truncated = true;
    }

    for chunk in uids.chunks(25) {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for &uid in chunk {
            match db.find_message_by_uid(&folder.id, uid)? {
                Some(id) => found.push(id),
                None => missing.push(uid),
            }
        }
        if dedupe_all_mail && folder.role == FolderRole::AllMail && !missing.is_empty() {
            // In global searches, most of All Mail is also in another folder; reuse those copies
            // instead of downloading them again. Folder-scoped All Mail searches keep their own
            // copies so the local folder filter does not drop hits cached in Inbox.
            for (uid, header) in fetch_message_id_headers(session, &missing)? {
                if let Some(id) = db.find_message_outside_all_mail(&account.id, &header)? {
                    found.push(id);
                    missing.retain(|&u| u != uid);
                }
            }
        }
        if missing.len() > *budget {
            missing.truncate(*budget);
            hits.truncated = true;
        }
        *budget -= missing.len();
        if !missing.is_empty() {
            let stored = fetch_and_store(session, account, folder, db, &missing)?;
            found.extend(stored.into_iter().filter_map(|(_, id)| id));
        }
        if !found.is_empty() {
            on_hits(&found);
            hits.ids.append(&mut found);
        }
    }
    Ok(())
}

/// Message-IDs for the given UIDs. UIDs whose envelope can't be read are left out.
fn fetch_message_id_headers<T: Read + Write>(
    session: &mut Session<T>,
    uids: &[u32],
) -> std::result::Result<Vec<(u32, String)>, SearchError> {
    let fetches = match session.uid_fetch(format_uid_sequence(uids), "(UID ENVELOPE)") {
        Ok(f) => f,
        Err(e) if is_fatal_transport_error(&e) => return Err(e.into()),
        Err(_) => return Ok(Vec::new()),
    };
    Ok(fetches
        .iter()
        .filter_map(|f| {
            let header = f.envelope()?.message_id?;
            Some((f.uid?, String::from_utf8_lossy(header).trim().to_string()))
        })
        .collect())
}

/// Look up a message's UID by its Message-ID header. Returns `None` unless exactly one message matches.
pub fn find_uid_by_message_id_remote(
    account: &Account,
    secret: &str,
    remote_folder: &str,
    message_id_header: &str,
) -> Result<Option<u32>> {
    let mut session = connect_session(account, secret)?;
    session.select(remote_folder)?;
    let uid = find_uid_by_message_id(&mut session, message_id_header)?;
    let _ = session.logout();
    Ok(uid)
}

fn find_uid_by_message_id<T: Read + Write>(
    session: &mut Session<T>,
    message_id_header: &str,
) -> Result<Option<u32>> {
    // The value goes into a quoted IMAP string; refuse anything that would need escaping.
    let is_safe = !message_id_header.is_empty()
        && message_id_header
            .chars()
            .all(|c| c.is_ascii_graphic() && c != '"' && c != '\\');
    if !is_safe {
        return Ok(None);
    }
    let found = session.uid_search(format!("HEADER Message-ID \"{message_id_header}\""))?;
    if found.len() != 1 {
        return Ok(None);
    }
    Ok(found.into_iter().next())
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

/// Removing a message from INBOX in Gmail IMAP archives it (Gmail keeps it in All Mail).
pub fn archives_by_leaving_inbox(account: &Account, source_remote_folder: &str) -> bool {
    account.provider == ProviderKind::Gmail && source_remote_folder.eq_ignore_ascii_case("INBOX")
}

pub fn no_archive_folder_error() -> RelayError {
    RelayError::InvalidInput(
        "This account has no Archive folder, so the message was left where it is. Create a folder named 'Archive' and try again."
            .to_string(),
    )
}

pub fn no_trash_folder_error() -> RelayError {
    RelayError::InvalidInput(
        "No Trash folder is known for this account, so the message was not deleted. Sync the account and try again, or delete it permanently."
            .to_string(),
    )
}

pub fn already_in_trash_error() -> RelayError {
    RelayError::InvalidInput(
        "This message is already in Trash. Removing it requires a permanent delete.".to_string(),
    )
}

pub fn archive_message_remote(
    account: &Account,
    secret: &str,
    source_remote_folder: &str,
    archive_remote_folder: Option<&str>,
    uid: u32,
) -> Result<()> {
    let gmail_inbox = archives_by_leaving_inbox(account, source_remote_folder);
    if !gmail_inbox && archive_remote_folder.is_none() {
        return Err(no_archive_folder_error());
    }

    let mut session = connect_session(account, secret)?;
    session.select(source_remote_folder)?;
    let uid_str = uid.to_string();

    if !gmail_inbox {
        if let Some(dest) = archive_remote_folder {
            uid_copy_quoted(&mut session, &uid_str, dest)?;
        }
    }
    session.uid_store(&uid_str, "+FLAGS.SILENT (\\Deleted)")?;
    session.expunge()?;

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
    uid_copy_quoted(&mut session, &uid_str, dest_remote_folder)?;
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
    // Never let a "move to Trash" turn into a permanent delete.
    let copy_to = if permanent {
        None
    } else {
        let trash = trash_remote_folder.ok_or_else(no_trash_folder_error)?;
        if trash.eq_ignore_ascii_case(source_remote_folder) {
            return Err(already_in_trash_error());
        }
        Some(trash)
    };

    let mut session = connect_session(account, secret)?;
    session.select(source_remote_folder)?;
    let uid_str = uid.to_string();

    if let Some(trash) = copy_to {
        uid_copy_quoted(&mut session, &uid_str, trash)?;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchDisposition {
    None,
    MoveToFolder { dest_remote: String },
    Archive { archive_remote: Option<String> },
    MoveToTrash { trash_remote: Option<String> },
}

#[derive(Debug, Clone)]
pub struct BatchRuleItem {
    pub item_index: usize,
    pub source_remote_folder: String,
    pub uid: u32,
    pub mark_read: bool,
    pub mark_starred: bool,
    pub disposition: BatchDisposition,
}

#[derive(Debug, Clone, Default)]
pub struct BatchRuleResult {
    pub created_folders: Vec<String>,
    pub item_errors: HashMap<usize, String>,
}

const MUTF7_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

pub fn quote_imap_mailbox(mailbox: &str) -> String {
    let mut out = String::with_capacity(mailbox.len() + 2);
    out.push('"');
    for ch in mailbox.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn uid_copy_quoted(
    session: &mut ImapSession,
    uid_seq: &str,
    dest_remote_folder: &str,
) -> imap::error::Result<()> {
    let quoted = quote_imap_mailbox(dest_remote_folder);
    session.uid_copy(uid_seq, &quoted)
}

fn mutf7_encode_base64(bytes: &[u8], out: &mut String) {
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let b1 = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
        let b2 = if i + 2 < bytes.len() { bytes[i + 2] } else { 0 };

        out.push(MUTF7_ALPHABET[(b0 >> 2) as usize] as char);
        out.push(MUTF7_ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < bytes.len() {
            out.push(MUTF7_ALPHABET[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < bytes.len() {
            out.push(MUTF7_ALPHABET[(b2 & 0x3F) as usize] as char);
        }
        i += 3;
    }
}

fn mutf7_b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b',' => Some(63),
        _ => None,
    }
}

fn mutf7_decode_base64(segment: &str) -> Option<Vec<u8>> {
    let raw = segment.as_bytes();
    if raw.is_empty() || raw.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((raw.len() * 3) / 4);
    let mut i = 0;
    while i < raw.len() {
        let c0 = mutf7_b64_val(raw[i])?;
        let c1 = mutf7_b64_val(raw[i + 1])?;
        out.push((c0 << 2) | (c1 >> 4));
        if i + 2 < raw.len() {
            let c2 = mutf7_b64_val(raw[i + 2])?;
            out.push(((c1 & 0x0F) << 4) | (c2 >> 2));
            if i + 3 < raw.len() {
                let c3 = mutf7_b64_val(raw[i + 3])?;
                out.push(((c2 & 0x03) << 6) | c3);
            }
        }
        i += 4;
    }
    if out.len() % 2 != 0 {
        return None;
    }
    Some(out)
}

pub fn encode_mutf7(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pending_utf16be: Vec<u8> = Vec::new();
    let mut buf = [0u16; 2];

    for ch in input.chars() {
        if (' '..='~').contains(&ch) {
            if !pending_utf16be.is_empty() {
                out.push('&');
                mutf7_encode_base64(&pending_utf16be, &mut out);
                out.push('-');
                pending_utf16be.clear();
            }
            if ch == '&' {
                out.push_str("&-");
            } else {
                out.push(ch);
            }
        } else {
            for unit in ch.encode_utf16(&mut buf) {
                pending_utf16be.extend_from_slice(&unit.to_be_bytes());
            }
        }
    }

    if !pending_utf16be.is_empty() {
        out.push('&');
        mutf7_encode_base64(&pending_utf16be, &mut out);
        out.push('-');
    }

    out
}

pub fn decode_mutf7(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(tail) = after_amp.strip_prefix('-') {
            out.push('&');
            rest = tail;
            continue;
        }
        if let Some(dash_idx) = after_amp.find('-') {
            let segment = &after_amp[..dash_idx];
            if let Some(bytes) = mutf7_decode_base64(segment) {
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
                for decoded in char::decode_utf16(units) {
                    out.push(decoded.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                rest = &after_amp[dash_idx + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }

    out.push_str(rest);
    out
}

pub fn is_valid_mutf7(input: &str) -> bool {
    if !input.chars().all(|ch| (' '..='~').contains(&ch)) {
        return false;
    }
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        let after_amp = &rest[amp_idx + 1..];
        if let Some(tail) = after_amp.strip_prefix('-') {
            rest = tail;
            continue;
        }
        let Some(dash_idx) = after_amp.find('-') else {
            return false;
        };
        let segment = &after_amp[..dash_idx];
        if mutf7_decode_base64(segment).is_none() {
            return false;
        }
        rest = &after_amp[dash_idx + 1..];
    }
    true
}

fn is_missing_mailbox_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("trycreate")
        || lower.contains("does not exist")
        || lower.contains("doesn't exist")
        || lower.contains("no such mailbox")
        || lower.contains("mailbox not found")
}

fn is_fatal_transport_error(err: &imap::error::Error) -> bool {
    if matches!(
        err,
        imap::error::Error::Io(_) | imap::error::Error::ConnectionLost
    ) {
        return true;
    }
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("could not be decrypted")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("timed out")
        || lower.contains("unexpected eof")
}

fn format_uid_sequence(uids: &[u32]) -> String {
    uids.iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn apply_uid_store_chunked(
    session: &mut ImapSession,
    targets: &[(usize, u32)],
    flags_cmd: &str,
    item_errors: &mut HashMap<usize, String>,
) -> Vec<(usize, u32)> {
    let mut succeeded = Vec::new();
    for chunk in targets.chunks(IMAP_BATCH_CHUNK_SIZE) {
        let uids: Vec<u32> = chunk.iter().map(|(_, uid)| *uid).collect();
        let seq = format_uid_sequence(&uids);
        if session.uid_store(&seq, flags_cmd).is_ok() {
            succeeded.extend_from_slice(chunk);
        } else {
            for &(item_index, uid) in chunk {
                if let Err(e) = session.uid_store(uid.to_string(), flags_cmd) {
                    item_errors
                        .entry(item_index)
                        .or_insert_with(|| format!("IMAP UID STORE failed: {e}"));
                } else {
                    succeeded.push((item_index, uid));
                }
            }
        }
    }
    succeeded
}

pub fn apply_rule_batch_remote(
    account: &Account,
    secret: &str,
    folders_to_create: &[String],
    items: &[BatchRuleItem],
) -> Result<BatchRuleResult> {
    let mut result = BatchRuleResult::default();
    if folders_to_create.is_empty() && items.is_empty() {
        return Ok(result);
    }

    let mut session = connect_session(account, secret)?;

    let mut failed_folders: HashMap<String, String> = HashMap::new();
    for folder_name in folders_to_create {
        match session.create(folder_name) {
            Ok(()) => {
                let _ = session.subscribe(folder_name);
                result.created_folders.push(folder_name.clone());
            }
            Err(e) => {
                let msg = e.to_string();
                let lower = msg.to_ascii_lowercase();
                if lower.contains("already exists") || lower.contains("exists") {
                    let _ = session.subscribe(folder_name);
                    result.created_folders.push(folder_name.clone());
                } else {
                    failed_folders.insert(
                        folder_name.to_ascii_lowercase(),
                        format!("Failed to create folder '{folder_name}': {msg}"),
                    );
                }
            }
        }
    }

    let mut by_source: BTreeMap<String, Vec<&BatchRuleItem>> = BTreeMap::new();
    for item in items {
        by_source
            .entry(item.source_remote_folder.clone())
            .or_default()
            .push(item);
    }

    for (src_folder, group_items) in by_source {
        if let Err(e) = session.select(&src_folder) {
            let err_msg = format!("Failed to select folder '{src_folder}': {e}");
            for item in group_items {
                result.item_errors.insert(item.item_index, err_msg.clone());
            }
            continue;
        }

        let mark_read_targets: Vec<(usize, u32)> = group_items
            .iter()
            .filter(|i| i.mark_read)
            .map(|i| (i.item_index, i.uid))
            .collect();
        if !mark_read_targets.is_empty() {
            apply_uid_store_chunked(
                &mut session,
                &mark_read_targets,
                "+FLAGS.SILENT (\\Seen)",
                &mut result.item_errors,
            );
        }

        let mark_starred_targets: Vec<(usize, u32)> = group_items
            .iter()
            .filter(|i| i.mark_starred)
            .map(|i| (i.item_index, i.uid))
            .collect();
        if !mark_starred_targets.is_empty() {
            apply_uid_store_chunked(
                &mut session,
                &mark_starred_targets,
                "+FLAGS.SILENT (\\Flagged)",
                &mut result.item_errors,
            );
        }

        let mut copy_groups: BTreeMap<String, Vec<(usize, u32)>> = BTreeMap::new();
        let mut delete_targets: Vec<(usize, u32)> = Vec::new();

        for item in &group_items {
            if result.item_errors.contains_key(&item.item_index) {
                continue;
            }
            match &item.disposition {
                BatchDisposition::None => {}
                BatchDisposition::MoveToFolder { dest_remote } => {
                    if dest_remote.eq_ignore_ascii_case(&src_folder) {
                        continue;
                    }
                    if let Some(err) = failed_folders.get(&dest_remote.to_ascii_lowercase()) {
                        result.item_errors.insert(item.item_index, err.clone());
                        continue;
                    }
                    copy_groups
                        .entry(dest_remote.clone())
                        .or_default()
                        .push((item.item_index, item.uid));
                }
                BatchDisposition::MoveToTrash { trash_remote } => {
                    if let Some(ref trash) = trash_remote {
                        if trash.eq_ignore_ascii_case(&src_folder) {
                            continue;
                        }
                        copy_groups
                            .entry(trash.clone())
                            .or_default()
                            .push((item.item_index, item.uid));
                    } else {
                        result
                            .item_errors
                            .insert(item.item_index, no_trash_folder_error().to_string());
                    }
                }
                BatchDisposition::Archive { archive_remote } => {
                    if archives_by_leaving_inbox(account, &src_folder) {
                        delete_targets.push((item.item_index, item.uid));
                    } else if let Some(ref dest) = archive_remote {
                        if !dest.eq_ignore_ascii_case(&src_folder) {
                            copy_groups
                                .entry(dest.clone())
                                .or_default()
                                .push((item.item_index, item.uid));
                        }
                    } else {
                        result
                            .item_errors
                            .insert(item.item_index, no_archive_folder_error().to_string());
                    }
                }
            }
        }

        for (dest_remote, targets) in copy_groups {
            for chunk in targets.chunks(IMAP_BATCH_CHUNK_SIZE) {
                let uids: Vec<u32> = chunk.iter().map(|(_, uid)| *uid).collect();
                let seq = format_uid_sequence(&uids);
                let mut copy_res = uid_copy_quoted(&mut session, &seq, &dest_remote);

                if let Err(ref e) = copy_res {
                    if is_missing_mailbox_error(&e.to_string())
                        && session.create(&dest_remote).is_ok()
                    {
                        let _ = session.subscribe(&dest_remote);
                        if !result.created_folders.iter().any(|f| f == &dest_remote) {
                            result.created_folders.push(dest_remote.clone());
                        }
                        copy_res = uid_copy_quoted(&mut session, &seq, &dest_remote);
                    }
                }

                match copy_res {
                    Ok(()) => delete_targets.extend_from_slice(chunk),
                    Err(e) if is_fatal_transport_error(&e) => {
                        let msg = format!("Failed to copy to '{dest_remote}': {e}");
                        for &(item_index, _) in chunk {
                            result
                                .item_errors
                                .entry(item_index)
                                .or_insert_with(|| msg.clone());
                        }
                    }
                    Err(_) => {
                        let mut fatal_msg: Option<String> = None;
                        for &(item_index, uid) in chunk {
                            if let Some(ref msg) = fatal_msg {
                                result
                                    .item_errors
                                    .entry(item_index)
                                    .or_insert_with(|| msg.clone());
                                continue;
                            }
                            match uid_copy_quoted(&mut session, &uid.to_string(), &dest_remote) {
                                Ok(()) => delete_targets.push((item_index, uid)),
                                Err(e) => {
                                    let msg =
                                        format!("Failed to copy UID {uid} to '{dest_remote}': {e}");
                                    if is_fatal_transport_error(&e) {
                                        fatal_msg = Some(msg.clone());
                                    }
                                    result.item_errors.insert(item_index, msg);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut seen_uids = HashSet::new();
        let deduped_delete: Vec<(usize, u32)> = delete_targets
            .into_iter()
            .filter(|(_, uid)| seen_uids.insert(*uid))
            .collect();

        if !deduped_delete.is_empty() {
            let deleted_ok = apply_uid_store_chunked(
                &mut session,
                &deduped_delete,
                "+FLAGS.SILENT (\\Deleted)",
                &mut result.item_errors,
            );
            if !deleted_ok.is_empty() {
                if let Err(e) = session.expunge() {
                    let msg = format!("IMAP EXPUNGE failed in '{src_folder}': {e}");
                    for (item_index, _) in deleted_ok {
                        result.item_errors.entry(item_index).or_insert_with(|| msg.clone());
                    }
                }
            }
        }
    }

    let _ = session.logout();
    Ok(result)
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

#[cfg(test)]
mod tests {
    use super::{
        decode_mutf7, encode_mutf7, format_uid_sequence, is_valid_mutf7, quote_imap_mailbox,
        IMAP_BATCH_CHUNK_SIZE,
    };

    #[test]
    fn formats_uid_sequence_comma_separated() {
        assert_eq!(format_uid_sequence(&[]), "");
        assert_eq!(format_uid_sequence(&[42]), "42");
        assert_eq!(format_uid_sequence(&[10, 25, 99]), "10,25,99");
    }

    #[test]
    fn chunks_large_uid_batches() {
        let items: Vec<u32> = (1..=106).collect();
        let chunks: Vec<&[u32]> = items.chunks(IMAP_BATCH_CHUNK_SIZE).collect();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 50);
        assert_eq!(chunks[1].len(), 50);
        assert_eq!(chunks[2].len(), 6);
        assert_eq!(chunks[2][0], 101);
        assert_eq!(chunks[2][5], 106);
    }

    #[test]
    fn quotes_imap_mailbox_names() {
        assert_eq!(quote_imap_mailbox("INBOX"), "\"INBOX\"");
        assert_eq!(
            quote_imap_mailbox("News &- Entertainment"),
            "\"News &- Entertainment\""
        );
        assert_eq!(
            quote_imap_mailbox("[Gmail]/All Mail"),
            "\"[Gmail]/All Mail\""
        );
        assert_eq!(
            quote_imap_mailbox("Foo \"Bar\" \\Baz"),
            "\"Foo \\\"Bar\\\" \\\\Baz\""
        );
    }

    #[test]
    fn encodes_and_decodes_mutf7_roundtrip() {
        let cases = [
            ("INBOX", "INBOX"),
            ("News & Entertainment", "News &- Entertainment"),
            ("Tech & AI", "Tech &- AI"),
            ("&", "&-"),
            ("Spar Kjøp", "Spar Kj&APg-p"),
            ("Økonomi", "&ANg-konomi"),
            ("Games 🎮", "Games &2Dzfrg-"),
        ];
        for (plain, expected_wire) in cases {
            let wire = encode_mutf7(plain);
            assert_eq!(wire, expected_wire, "encode failed for {plain}");
            assert_eq!(decode_mutf7(&wire), plain, "decode failed for {wire}");
        }
        // Yahoo's previously corrupted mUTF-7 folder decodes to replacement char.
        assert_eq!(decode_mutf7("Tech &,,0-AI"), "Tech \u{FFFD}AI");
    }

    #[test]
    fn validates_mutf7_strings() {
        assert!(is_valid_mutf7("INBOX"));
        assert!(is_valid_mutf7("Tech &- AI"));
        assert!(is_valid_mutf7("Tech &,,0-AI"));
        assert!(is_valid_mutf7("&ANg-konomi"));
        assert!(!is_valid_mutf7("Tech & AI"));
        assert!(!is_valid_mutf7("News & Entertainment"));
        assert!(!is_valid_mutf7("Økonomi"));
    }

    use super::{
        build_search_criteria, find_uid_by_message_id, search_folders_with_session,
        sync_folder_with_session, SEARCH_FOLDER_LIMIT,
    };
    use crate::models::{SearchRequest, ServerSearchResult};
    use std::sync::atomic::AtomicBool;
    use crate::db::{Database, UpsertMessageInput};
    use crate::models::{Account, AuthMethod, Folder, FolderRole, ProviderKind};
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    /// Minimal plaintext IMAP server holding one mailbox of UID -> Message-ID.
    fn fake_session(
        mailbox: &[(u32, &str)],
        search_returns_nothing: bool,
    ) -> imap::Session<TcpStream> {
        let mailbox: BTreeMap<u32, String> =
            mailbox.iter().map(|(u, m)| (*u, m.to_string())).collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut out, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(out.try_clone().unwrap()).lines();
            while let Some(Ok(line)) = lines.next() {
                let (tag, cmd) = line.split_once(' ').unwrap();
                let mut reply = String::new();
                if cmd.starts_with("SELECT") || cmd.starts_with("EXAMINE") {
                    reply = format!("* {} EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n", mailbox.len());
                } else if let Some(query) = cmd.strip_prefix("UID SEARCH ") {
                    let hits: Vec<String> = mailbox
                        .iter()
                        .filter(|(uid, mid)| {
                            if let Some(range) = query.strip_prefix("UID ") {
                                let start: u32 = range.trim_end_matches(":*").parse().unwrap();
                                **uid >= start || Some(*uid) == mailbox.keys().last()
                            } else if let Some(h) = query.strip_prefix("HEADER Message-ID ") {
                                mid.contains(h.trim_matches('"'))
                            } else {
                                true
                            }
                        })
                        .filter(|_| !search_returns_nothing)
                        .map(|(uid, _)| format!(" {uid}"))
                        .collect();
                    reply = format!("* SEARCH{}\r\n", hits.concat());
                } else if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
                    let (seq, items) = rest.split_once(' ').unwrap();
                    for uid in seq.split(',').map(|u| u.parse::<u32>().unwrap()) {
                        let Some(mid) = mailbox.get(&uid) else {
                            continue;
                        };
                        if items.contains("ENVELOPE") {
                            reply += &format!(
                                "* 1 FETCH (UID {uid} ENVELOPE (NIL NIL NIL NIL NIL NIL NIL NIL NIL \"{mid}\"))\r\n"
                            );
                        } else if items.contains("BODY.PEEK[]") {
                            let raw = format!("Message-ID: {mid}\r\nSubject: s{uid}\r\n\r\nhi\r\n");
                            reply += &format!(
                                "* 1 FETCH (UID {uid} FLAGS () BODY[] {{{}}}\r\n{raw})\r\n",
                                raw.len()
                            );
                        } else {
                            reply += &format!("* 1 FETCH (UID {uid} FLAGS ())\r\n");
                        }
                    }
                }
                write!(out, "{reply}{tag} OK done\r\n").unwrap();
            }
        });
        let client = imap::Client::new(TcpStream::connect(addr).unwrap());
        client.login("u", "p").map_err(|(e, _)| e).unwrap()
    }

    fn setup(cursor: u32) -> (Database, Account, Folder, Folder) {
        let db = Database::open_in_memory().unwrap();
        let acc = Account {
            id: "acc-1".to_string(),
            email: "me@example.com".to_string(),
            display_name: "Me".to_string(),
            provider: ProviderKind::Custom,
            auth_method: AuthMethod::AppPassword,
            imap_host: "localhost".to_string(),
            imap_port: 993,
            smtp_host: "localhost".to_string(),
            smtp_port: 465,
            smtp_use_ssl: true,
            auto_saves_sent: true,
            oauth_client_id: None,
            last_synced_at: None,
            last_sync_error: None,
            created_at: "2026-12-26T00:00:00Z".to_string(),
        };
        db.insert_account(&acc).unwrap();
        let inbox = db
            .upsert_folder(&acc.id, "INBOX", "Inbox", FolderRole::Inbox, "/")
            .unwrap();
        let trash = db
            .upsert_folder(&acc.id, "Trash", "Trash", FolderRole::Trash, "/")
            .unwrap();
        for f in [&inbox, &trash] {
            db.update_folder_sync_cursor(&f.id, Some(1), cursor).unwrap();
        }
        let inbox = db.get_folder(&inbox.id).unwrap().unwrap();
        let trash = db.get_folder(&trash.id).unwrap().unwrap();
        (db, acc, inbox, trash)
    }

    fn add_message(db: &Database, folder: &Folder, uid: u32, message_id: &str) -> String {
        db.upsert_message_with_attachments(&UpsertMessageInput {
            account_id: folder.account_id.clone(),
            folder_id: folder.id.clone(),
            uid,
            message_id_header: Some(message_id.to_string()),
            thread_id: message_id.to_string(),
            subject: String::new(),
            from_name: String::new(),
            from_email: String::new(),
            to_addrs: vec![],
            cc_addrs: vec![],
            reply_to: None,
            in_reply_to: None,
            references_header: None,
            date_ts: uid as i64,
            date_iso: String::new(),
            snippet: String::new(),
            body_text: String::new(),
            body_html: None,
            is_read: false,
            is_starred: false,
            is_answered: false,
            size_bytes: 0,
            attachments: vec![],
        })
        .unwrap()
    }

    fn uid_of(db: &Database, id: &str) -> Option<u32> {
        db.get_message_detail(id).unwrap().map(|m| m.summary.uid)
    }

    #[test]
    fn incremental_sync_removes_mail_deleted_elsewhere() {
        let (db, acc, inbox, _) = setup(3);
        let kept = add_message(&db, &inbox, 2, "<b@x>");
        let gone = add_message(&db, &inbox, 3, "<c@x>");

        let mut session = fake_session(&[(1, "<a@x>"), (2, "<b@x>"), (4, "<d@x>")], false);
        let delta = sync_folder_with_session(&mut session, &acc, &inbox, &db, 100).unwrap();

        assert_eq!(delta.new_messages, 1);
        assert_eq!(uid_of(&db, &kept), Some(2));
        assert_eq!(uid_of(&db, &gone), None);
        assert_eq!(db.recent_uids_in_folder(&inbox.id, 10).unwrap().len(), 2);
    }

    #[test]
    fn sync_clears_cache_only_when_server_mailbox_is_really_empty() {
        let (db, acc, inbox, _) = setup(3);
        let id = add_message(&db, &inbox, 3, "<c@x>");

        let mut session = fake_session(&[(3, "<c@x>")], true);
        sync_folder_with_session(&mut session, &acc, &inbox, &db, 100).unwrap();
        assert_eq!(uid_of(&db, &id), Some(3));

        let mut session = fake_session(&[], false);
        sync_folder_with_session(&mut session, &acc, &inbox, &db, 100).unwrap();
        assert_eq!(uid_of(&db, &id), None);
    }

    #[test]
    fn moved_message_has_unknown_uid_until_sync_supplies_it() {
        let (db, acc, inbox, trash) = setup(5);
        let other = add_message(&db, &trash, 5, "<other@x>");
        let moved = add_message(&db, &inbox, 1, "<moved@x>");
        let moved_too = add_message(&db, &inbox, 2, "<moved2@x>");
        db.move_message_local(&moved, &trash.id).unwrap();
        db.move_message_local(&moved_too, &trash.id).unwrap();
        assert_eq!(uid_of(&db, &moved), Some(0));
        assert_eq!(uid_of(&db, &moved_too), Some(0));

        // UID 6 is a stranger: the UID the old MAX(uid)+1 guess would have picked.
        let mailbox = [(5, "<other@x>"), (6, "<new@x>"), (7, "<moved@x>"), (8, "<moved2@x>")];
        let mut session = fake_session(&mailbox, false);
        sync_folder_with_session(&mut session, &acc, &trash, &db, 100).unwrap();

        assert_eq!(uid_of(&db, &other), Some(5));
        assert_eq!(uid_of(&db, &moved), Some(7));
        assert_eq!(uid_of(&db, &moved_too), Some(8));
        assert_eq!(db.recent_uids_in_folder(&trash.id, 10).unwrap().len(), 4);
    }

    #[test]
    fn message_id_lookup_requires_a_single_safe_match() {
        let mut s = fake_session(&[(1, "<a@x>"), (2, "<dup@x>"), (3, "<dup@x>")], false);
        s.select("INBOX").unwrap();
        assert_eq!(find_uid_by_message_id(&mut s, "<a@x>").unwrap(), Some(1));
        assert_eq!(find_uid_by_message_id(&mut s, "<dup@x>").unwrap(), None);
        assert_eq!(find_uid_by_message_id(&mut s, "<none@x>").unwrap(), None);
        assert_eq!(find_uid_by_message_id(&mut s, "<a\"\r\n@x>").unwrap(), None);
    }

    fn search_with_request(
        db: &Database,
        acc: &Account,
        folder: &Folder,
        mailbox: &[(u32, &str)],
        req: &SearchRequest,
        cancelled: bool,
    ) -> ServerSearchResult {
        let seen = std::cell::RefCell::new(Vec::new());
        let result = search_folders_with_session(
            &mut fake_session(mailbox, false),
            acc,
            std::slice::from_ref(folder),
            db,
            req,
            &AtomicBool::new(cancelled),
            &|ids| seen.borrow_mut().extend_from_slice(ids),
        )
        .unwrap();
        assert_eq!(seen.into_inner(), result.message_ids);
        result
    }

    fn search(
        db: &Database,
        acc: &Account,
        folder: &Folder,
        mailbox: &[(u32, &str)],
        cancelled: bool,
    ) -> ServerSearchResult {
        let req = SearchRequest {
            query: "word".to_string(),
            ..Default::default()
        };
        search_with_request(db, acc, folder, mailbox, &req, cancelled)
    }

    #[test]
    fn server_search_caches_old_mail_without_moving_the_sync_cursor() {
        let (db, acc, inbox, _) = setup(3);
        let cached = add_message(&db, &inbox, 3, "<c@x>");
        let mailbox = [(1, "<a@x>"), (2, "<b@x>"), (3, "<c@x>")];

        let result = search(&db, &acc, &inbox, &mailbox, false);
        assert_eq!(result.message_ids.len(), 3);
        assert!(result.message_ids.contains(&cached));
        assert!(!result.truncated && result.errors.is_empty());
        assert_eq!(db.get_folder(&inbox.id).unwrap().unwrap().last_synced_uid, 3);

        // The next sync keeps what the search downloaded, and searching again adds nothing.
        let mut session = fake_session(&mailbox, false);
        sync_folder_with_session(&mut session, &acc, &inbox, &db, 100).unwrap();
        search(&db, &acc, &inbox, &mailbox, false);
        assert_eq!(db.recent_uids_in_folder(&inbox.id, 10).unwrap().len(), 3);

        assert!(search(&db, &acc, &inbox, &mailbox, true).message_ids.is_empty());
    }

    #[test]
    fn server_search_drops_cached_mail_from_an_old_uid_numbering() {
        let (db, acc, inbox, _) = setup(3);
        let stale = add_message(&db, &inbox, 1, "<stale@x>");
        db.set_folder_uid_validity(&inbox.id, 99).unwrap();
        let result = search(&db, &acc, &inbox, &[(1, "<a@x>")], false);
        assert_eq!(uid_of(&db, &stale), None);
        assert_eq!(result.message_ids.len(), 1);
        let folder = db.get_folder(&inbox.id).unwrap().unwrap();
        assert_eq!((folder.uid_validity, folder.last_synced_uid), (Some(1), 0));
    }

    #[test]
    fn server_search_reports_when_it_stops_at_the_limit() {
        let (db, acc, inbox, _) = setup(0);
        let mailbox: Vec<(u32, &str)> = (1..=130).map(|u| (u, "<m@x>")).collect();
        let result = search(&db, &acc, &inbox, &mailbox, false);
        assert_eq!(result.message_ids.len(), SEARCH_FOLDER_LIMIT);
        assert!(result.truncated);
        // The newest matches win.
        assert_eq!(db.min_uid_in_folder(&inbox.id).unwrap(), Some(31));
    }

    #[test]
    fn all_mail_search_reuses_copies_cached_in_other_folders() {
        let (db, acc, inbox, _) = setup(3);
        let all_mail = db
            .upsert_folder(&acc.id, "All", "All Mail", FolderRole::AllMail, "/")
            .unwrap();
        let in_inbox = add_message(&db, &inbox, 3, "<c@x>");
        let result = search(&db, &acc, &all_mail, &[(8, "<c@x>"), (9, "<old@x>")], false);
        assert_eq!(result.message_ids.len(), 2);
        assert!(result.message_ids.contains(&in_inbox));
        assert_eq!(db.recent_uids_in_folder(&all_mail.id, 10).unwrap(), vec![9]);

        // A copy that slips in anyway is hidden unless All Mail itself is searched.
        let copy = add_message(&db, &all_mail, 8, "<c@x>");
        let mut req = SearchRequest {
            query: "zzz".to_string(),
            include_ids: vec![copy, in_inbox.clone()],
            ..Default::default()
        };
        let found = db.search_messages(&req).unwrap();
        assert_eq!(found.iter().map(|m| &m.id).collect::<Vec<_>>(), [&in_inbox]);
        req.folder_id = Some(all_mail.id);
        assert_eq!(db.search_messages(&req).unwrap().len(), 1);
    }

    #[test]
    fn all_mail_scoped_search_caches_uncached_copy_even_when_in_inbox() {
        let (db, acc, inbox, _) = setup(3);
        let all_mail = db
            .upsert_folder(&acc.id, "All", "All Mail", FolderRole::AllMail, "/")
            .unwrap();
        let in_inbox = add_message(&db, &inbox, 3, "<c@x>");
        let in_inbox_role = add_message(&db, &inbox, 4, "<d@x>");
        let in_inbox_name = add_message(&db, &inbox, 5, "<e@x>");

        // Searching specifically inside All Mail by folder_id must not reuse the Inbox id;
        // otherwise the local All Mail filter drops the hit when merging include_ids.
        let mut req = SearchRequest {
            query: "zzz".to_string(),
            folder_id: Some(all_mail.id.clone()),
            ..Default::default()
        };
        let result = search_with_request(
            &db,
            &acc,
            &all_mail,
            &[(8, "<c@x>"), (9, "<old@x>")],
            &req,
            false,
        );
        assert_eq!(result.message_ids.len(), 2);
        assert!(!result.message_ids.contains(&in_inbox));
        let mut cached_uids = db.recent_uids_in_folder(&all_mail.id, 10).unwrap();
        cached_uids.sort_unstable();
        assert_eq!(cached_uids, vec![8, 9]);

        req.include_ids = result.message_ids.clone();
        let found = db.search_messages(&req).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|m| m.folder_id == all_mail.id));

        // Global search still hides the All Mail copy when Inbox has the same Message-ID.
        let global = db
            .search_messages(&SearchRequest {
                query: "zzz".to_string(),
                include_ids: [vec![in_inbox.clone()], result.message_ids].concat(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(global.len(), 2);
        assert!(global.iter().any(|m| m.id == in_inbox));
        assert!(global
            .iter()
            .any(|m| m.folder_id == all_mail.id && m.uid == 9));

        // Scoping by folder_role or folder_name behaves the same way.
        let mut by_role = SearchRequest {
            query: "zzz".to_string(),
            folder_role: Some(FolderRole::AllMail),
            ..Default::default()
        };
        let role_res = search_with_request(&db, &acc, &all_mail, &[(10, "<d@x>")], &by_role, false);
        assert_eq!(role_res.message_ids.len(), 1);
        assert!(!role_res.message_ids.contains(&in_inbox_role));
        by_role.include_ids = role_res.message_ids;
        assert_eq!(db.search_messages(&by_role).unwrap().len(), 1);

        let mut by_name = SearchRequest {
            query: "zzz".to_string(),
            folder_name: Some("All Mail".to_string()),
            ..Default::default()
        };
        let name_res = search_with_request(&db, &acc, &all_mail, &[(11, "<e@x>")], &by_name, false);
        assert_eq!(name_res.message_ids.len(), 1);
        assert!(!name_res.message_ids.contains(&in_inbox_name));
        by_name.include_ids = name_res.message_ids;
        assert_eq!(db.search_messages(&by_name).unwrap().len(), 1);
    }

    #[test]
    fn builds_safe_search_criteria() {
        let build = |q| build_search_criteria(q, false, false);
        assert_eq!(build("retromags").unwrap(), "TEXT \"retromags\"");
        assert_eq!(build("a\" or b\\").unwrap(), "TEXT \"a\" TEXT \"b\"");
        assert_eq!(build("kjøp").unwrap(), "CHARSET UTF-8 TEXT {5+}\r\nkjøp");
        assert_eq!(build(" \" "), None);
        assert_eq!(
            build_search_criteria("x", true, true).unwrap(),
            "FLAGGED UNSEEN TEXT \"x\""
        );
    }

    #[test]
    fn soft_delete_and_archive_refuse_without_a_destination() {
        // These must fail before connecting; nothing listens on this account's host.
        let (db, acc, _, _) = setup(1);
        drop(db);
        for trash in [None, Some("INBOX")] {
            let err = super::delete_message_remote(&acc, "pw", "INBOX", trash, 1, false);
            assert!(err.unwrap_err().to_string().contains("Trash"));
        }
        let err = super::archive_message_remote(&acc, "pw", "INBOX", None, 1);
        assert!(err.unwrap_err().to_string().contains("no Archive folder"));
    }
}
