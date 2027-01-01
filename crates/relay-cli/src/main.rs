#![recursion_limit = "256"]

mod mcp;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use relay_core::{
    AuthMethod, CreateRuleInput, FolderRole, MessageFilter, NewAccountInput, ProviderKind,
    RelayEngine, RuleActions, RuleConditions, RuleMatchMode, SaveDraftInput, SearchRequest,
    SendEmailInput, UpdateRuleInput,
};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "relay-cli",
    version,
    about = "Relay — lightweight AI-agent-friendly email CLI and MCP server for Gmail and Yahoo Mail"
)]
struct Cli {
    /// Emit structured JSON output (ideal for AI agents and scripts)
    #[arg(long, global = true)]
    json: bool,

    /// Override Relay data directory (defaults to OS data dir / RELAY_DATA_DIR)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Manage connected email accounts
    Accounts {
        #[command(subcommand)]
        action: AccountsAction,
    },
    /// Sync accounts and folders over IMAP
    Sync {
        /// Account ID or email address (omits to sync all)
        #[arg(long)]
        account: Option<String>,
        /// Specific folder name or role to sync
        #[arg(long)]
        folder: Option<String>,
        /// Max messages to fetch during initial sync of a folder
        #[arg(long)]
        limit: Option<usize>,
    },
    /// List mailbox folders
    /// List, create, rename, or delete mailbox folders/labels
    Folders {
        #[command(subcommand)]
        action: FoldersAction,
    },
    /// Manage automated email filter rules (run on every sync)
    Rules {
        #[command(subcommand)]
        action: RulesAction,
    },
    /// List, read, search, and organize messages
    Messages {
        #[command(subcommand)]
        action: MessagesAction,
    },
    /// Manage local drafts
    Drafts {
        #[command(subcommand)]
        action: DraftsAction,
    },
    /// Send an email via SMTP
    Send {
        #[arg(long)]
        account: String,
        #[arg(long = "to", required = true)]
        to: Vec<String>,
        #[arg(long = "cc")]
        cc: Vec<String>,
        #[arg(long = "bcc")]
        bcc: Vec<String>,
        #[arg(long)]
        subject: String,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<PathBuf>,
        #[arg(long)]
        reply_to: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Print an inbox summary across all accounts
    Summary {
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// View or modify Relay configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Ask Antigravity CLI (`agy`) a question about your email (uses your Gemini Ultra subscription)
    Ask {
        prompt: String,
        #[arg(long)]
        model: Option<String>,
    },
    /// Register Relay as an MCP server in `agy` CLI
    SetupAgy {
        /// Only print the command and mcp_config.json snippet without executing
        #[arg(long)]
        print_only: bool,
    },
    /// Start the MCP stdio server (JSON-RPC 2.0 over stdin/stdout)
    Mcp,
}

#[derive(Subcommand)]
enum AccountsAction {
    List,
    Add {
        #[arg(long)]
        provider: String,
        #[arg(long)]
        email: String,
        #[arg(long)]
        password: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        imap_host: Option<String>,
        #[arg(long)]
        imap_port: Option<u16>,
        #[arg(long)]
        smtp_host: Option<String>,
        #[arg(long)]
        smtp_port: Option<u16>,
    },
    Remove {
        selector: String,
    },
    Test {
        selector: String,
    },
}

#[derive(Subcommand)]
enum FoldersAction {
    List {
        #[arg(long)]
        account: Option<String>,
    },
    Create {
        #[arg(long)]
        account: String,
        #[arg(long)]
        name: String,
    },
    Rename {
        #[arg(long)]
        account: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
    },
    Delete {
        #[arg(long)]
        account: String,
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
enum RulesAction {
    List {
        #[arg(long)]
        account: Option<String>,
    },
    #[allow(clippy::too_many_arguments)]
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "all")]
        match_mode: String,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        has_attachments: Option<bool>,
        #[arg(long)]
        source_folder: Option<String>,
        #[arg(long)]
        move_to: Option<String>,
        #[arg(long)]
        archive: bool,
        #[arg(long)]
        mark_read: bool,
        #[arg(long)]
        mark_starred: bool,
        #[arg(long)]
        trash: bool,
        #[arg(long, default_value_t = 100)]
        priority: i32,
        #[arg(long)]
        stop_processing: bool,
    },
    Toggle {
        id: String,
        #[arg(long)]
        enable: bool,
        #[arg(long)]
        disable: bool,
    },
    Delete {
        id: String,
    },
    Run {
        #[arg(long)]
        rule: Option<String>,
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum MessagesAction {
    List {
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        unread: bool,
        #[arg(long)]
        starred: bool,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    Read {
        id: String,
        #[arg(long)]
        html: bool,
    },
    Search {
        query: String,
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        unread: bool,
        /// Also search the mail server, including mail Relay has not downloaded
        #[arg(long)]
        server: bool,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    Thread {
        id: String,
    },
    Mark {
        id: String,
        #[arg(long)]
        read: bool,
        #[arg(long)]
        unread: bool,
        #[arg(long)]
        star: bool,
        #[arg(long)]
        unstar: bool,
    },
    Archive {
        id: String,
    },
    Move {
        id: String,
        #[arg(long)]
        to: String,
    },
    Delete {
        id: String,
        #[arg(long)]
        permanent: bool,
    },
}

#[derive(Subcommand)]
enum DraftsAction {
    List {
        #[arg(long)]
        account: Option<String>,
    },
    Create {
        #[arg(long)]
        account: String,
        #[arg(long = "to")]
        to: Vec<String>,
        #[arg(long = "cc")]
        cc: Vec<String>,
        #[arg(long)]
        subject: String,
        #[arg(long)]
        body: String,
    },
    Delete {
        id: String,
    },
    Send {
        id: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    Show,
    Set { key: String, value: String },
}

fn print_json<T: Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let engine = Arc::new(RelayEngine::open(cli.data_dir)?);

    match cli.command {
        Commands::Mcp => {
            mcp::run_mcp_stdio(engine).await?;
        }
        Commands::Accounts { action } => match action {
            AccountsAction::List => {
                let accounts = engine.list_accounts()?;
                if cli.json {
                    print_json(&accounts)?;
                } else if accounts.is_empty() {
                    println!("No accounts configured yet. Use `relay-cli accounts add` or the Relay desktop app.");
                } else {
                    for a in accounts {
                        println!(
                            "{}  {}  [{}]  unread={}  total={}  last_sync={}",
                            a.account.id,
                            a.account.email,
                            a.account.provider,
                            a.unread_count,
                            a.total_messages,
                            a.account.last_synced_at.as_deref().unwrap_or("never")
                        );
                    }
                }
            }
            AccountsAction::Add {
                provider,
                email,
                password,
                name,
                imap_host,
                imap_port,
                smtp_host,
                smtp_port,
            } => {
                let provider_kind =
                    ProviderKind::from_str(&provider).map_err(|e| anyhow!(e))?;
                let account = engine
                    .add_account(NewAccountInput {
                        email,
                        display_name: name,
                        provider: provider_kind,
                        auth_method: AuthMethod::AppPassword,
                        password: Some(password),
                        oauth_refresh_token: None,
                        oauth_client_id: None,
                        oauth_client_secret: None,
                        imap_host,
                        imap_port,
                        smtp_host,
                        smtp_port,
                        smtp_use_ssl: None,
                    })
                    .await?;
                if cli.json {
                    print_json(&account)?;
                } else {
                    println!(
                        "Added {} account {} ({})",
                        account.provider, account.email, account.id
                    );
                }
            }
            AccountsAction::Remove { selector } => {
                let removed = engine.remove_account(&selector)?;
                if cli.json {
                    print_json(&serde_json::json!({ "removed": removed, "selector": selector }))?;
                } else {
                    println!("Removed account '{selector}': {removed}");
                }
            }
            AccountsAction::Test { selector } => {
                let folder_count = engine.test_account_connection(&selector).await?;
                if cli.json {
                    print_json(
                        &serde_json::json!({ "ok": true, "selector": selector, "folders": folder_count }),
                    )?;
                } else {
                    println!("Connection OK for '{selector}' ({folder_count} folders discovered).");
                }
            }
        },
        Commands::Sync {
            account,
            folder,
            limit,
        } => {
            if let Some(sel) = account {
                let res = engine.sync_account(&sel, folder.as_deref(), limit).await;
                if cli.json {
                    print_json(&res)?;
                } else if let Some(err) = res.error {
                    eprintln!("Sync failed for {}: {}", res.email, err);
                    std::process::exit(1);
                } else {
                    println!(
                        "Synced {} ({} folders, {} new messages, {} flag updates)",
                        res.email, res.folders_synced, res.new_messages, res.flags_updated
                    );
                }
            } else {
                let report = engine.sync_all(limit).await?;
                if cli.json {
                    print_json(&report)?;
                } else {
                    for r in &report.accounts {
                        if let Some(ref err) = r.error {
                            println!("FAIL  {}  {}", r.email, err);
                        } else {
                            println!(
                                "OK    {}  folders={} new={} flags={}",
                                r.email, r.folders_synced, r.new_messages, r.flags_updated
                            );
                        }
                    }
                    println!("Total new messages: {}", report.total_new_messages);
                }
            }
        }
        Commands::Folders { action } => match action {
            FoldersAction::List { account } => {
                let folders = engine.list_folders(account.as_deref())?;
                if cli.json {
                    print_json(&folders)?;
                } else if folders.is_empty() {
                    println!("No folders cached. Run `relay-cli sync` first.");
                } else {
                    for f in folders {
                        println!(
                            "{}  [{}]  {}  (remote: {}, unread: {})",
                            f.id, f.role, f.display_name, f.remote_name, f.unread_count
                        );
                    }
                }
            }
            FoldersAction::Create { account, name } => {
                let folder = engine.create_folder(&account, &name).await?;
                if cli.json {
                    print_json(&folder)?;
                } else {
                    println!(
                        "Created folder/label '{}' (id: {}, remote: {})",
                        folder.display_name, folder.id, folder.remote_name
                    );
                }
            }
            FoldersAction::Rename { account, from, to } => {
                let folder = engine.rename_folder(&account, &from, &to).await?;
                if cli.json {
                    print_json(&folder)?;
                } else {
                    println!(
                        "Renamed folder '{}' to '{}' (remote: {})",
                        from, folder.display_name, folder.remote_name
                    );
                }
            }
            FoldersAction::Delete { account, name } => {
                let deleted = engine.delete_folder(&account, &name).await?;
                if cli.json {
                    print_json(&serde_json::json!({ "deleted": deleted, "name": name }))?;
                } else {
                    println!("Deleted folder '{name}': {deleted}");
                }
            }
        },
        Commands::Rules { action } => match action {
            RulesAction::List { account } => {
                let rules = engine.list_rules(account.as_deref())?;
                if cli.json {
                    print_json(&rules)?;
                } else if rules.is_empty() {
                    println!("No filter rules configured yet. Use `relay-cli rules create`.");
                } else {
                    for r in rules {
                        let status = if r.enabled { "ON " } else { "OFF" };
                        let scope = r.account_id.as_deref().unwrap_or("all accounts");
                        let acts = relay_core::rules::describe_actions(&r.actions).join(", ");
                        println!(
                            "[{status}] {}  p={}  {}  ({scope})  -> {acts}",
                            r.id, r.priority, r.name
                        );
                    }
                }
            }
            RulesAction::Create {
                name,
                account,
                match_mode,
                from,
                to,
                subject,
                body,
                has_attachments,
                source_folder,
                move_to,
                archive,
                mark_read,
                mark_starred,
                trash,
                priority,
                stop_processing,
            } => {
                let mode = RuleMatchMode::from_str(&match_mode).map_err(|e| anyhow!(e))?;
                let source_folder_role = source_folder
                    .as_deref()
                    .and_then(|s| FolderRole::from_str(s).ok());
                let rule = engine.create_rule(CreateRuleInput {
                    name,
                    account_id: account,
                    enabled: true,
                    priority,
                    stop_processing,
                    match_mode: mode,
                    conditions: RuleConditions {
                        from_contains: from,
                        to_contains: to,
                        subject_contains: subject,
                        body_contains: body,
                        has_attachments,
                        source_folder_role,
                    },
                    actions: RuleActions {
                        move_to_folder: move_to,
                        archive,
                        mark_read,
                        mark_starred,
                        move_to_trash: trash,
                    },
                })?;
                if cli.json {
                    print_json(&rule)?;
                } else {
                    println!("Created rule '{}' ({})", rule.name, rule.id);
                }
            }
            RulesAction::Toggle {
                id,
                enable,
                disable,
            } => {
                let enabled = if enable {
                    true
                } else if disable {
                    false
                } else {
                    return Err(anyhow!("Specify either --enable or --disable."));
                };
                let rule = engine.update_rule(
                    &id,
                    UpdateRuleInput {
                        enabled: Some(enabled),
                        ..Default::default()
                    },
                )?;
                if cli.json {
                    print_json(&rule)?;
                } else {
                    println!(
                        "Rule '{}' is now {}.",
                        rule.name,
                        if rule.enabled { "enabled" } else { "disabled" }
                    );
                }
            }
            RulesAction::Delete { id } => {
                let deleted = engine.delete_rule(&id)?;
                if cli.json {
                    print_json(&serde_json::json!({ "deleted": deleted, "id": id }))?;
                } else {
                    println!("Deleted rule '{id}': {deleted}");
                }
            }
            RulesAction::Run {
                rule,
                account,
                dry_run,
                limit,
            } => {
                let report = engine
                    .run_rules(rule.as_deref(), account.as_deref(), dry_run, Some(limit))
                    .await?;
                if cli.json {
                    print_json(&report)?;
                } else {
                    println!(
                        "{} rules={} scanned={} matched={} applied={} errors={}",
                        if report.dry_run { "DRY-RUN" } else { "RUN" },
                        report.rules_evaluated,
                        report.messages_scanned,
                        report.matches.len(),
                        report.applied_count,
                        report.error_count
                    );
                    for m in &report.matches {
                        println!(
                            "  • [{}] {} — {} ({})",
                            m.rule_name,
                            m.subject,
                            m.actions_planned.join(", "),
                            if m.applied {
                                "applied"
                            } else if m.error.is_some() {
                                "error"
                            } else {
                                "preview"
                            }
                        );
                    }
                }
            }
        },
        Commands::Messages { action } => match action {
            MessagesAction::List {
                account,
                folder,
                unread,
                starred,
                from,
                since,
                limit,
                offset,
            } => {
                let folder_role = folder
                    .as_deref()
                    .and_then(|f| FolderRole::from_str(f).ok())
                    .filter(|r| *r != FolderRole::Custom);
                let folder_name = if folder_role.is_some() {
                    None
                } else {
                    folder
                };
                let msgs = engine.list_messages(MessageFilter {
                    account_id: account,
                    folder_id: None,
                    folder_role,
                    folder_name,
                    unread_only: unread,
                    starred_only: starred,
                    from,
                    since,
                    limit: Some(limit),
                    offset: Some(offset),
                })?;
                if cli.json {
                    print_json(&msgs)?;
                } else if msgs.is_empty() {
                    println!("No messages found.");
                } else {
                    for m in msgs {
                        let mark = if m.is_read { " " } else { "*" };
                        let star = if m.is_starred { "★" } else { " " };
                        println!(
                            "{mark}{star} {}  [{}]  {}  {}  —  {}",
                            m.id, m.date_iso, m.from_email, m.subject, m.snippet
                        );
                    }
                }
            }
            MessagesAction::Read { id, html } => {
                let mut msg = engine.get_message(&id)?;
                if !html {
                    msg.body_html = None;
                }
                if cli.json {
                    print_json(&msg)?;
                } else {
                    println!("Subject: {}", msg.summary.subject);
                    println!("From:    {} <{}>", msg.summary.from_name, msg.summary.from_email);
                    println!("To:      {}", msg.summary.to_addrs.join(", "));
                    if !msg.cc_addrs.is_empty() {
                        println!("Cc:      {}", msg.cc_addrs.join(", "));
                    }
                    println!("Date:    {}", msg.summary.date_iso);
                    println!("Folder:  {} ({})", msg.summary.folder_name, msg.summary.account_email);
                    if !msg.attachments.is_empty() {
                        let names: Vec<String> = msg
                            .attachments
                            .iter()
                            .map(|a| format!("{} ({} bytes)", a.filename, a.size_bytes))
                            .collect();
                        println!("Attach:  {}", names.join(", "));
                    }
                    println!("\n{}", msg.body_text);
                }
            }
            MessagesAction::Search {
                query,
                account,
                folder,
                unread,
                server,
                limit,
            } => {
                let folder_role = folder
                    .as_deref()
                    .and_then(|f| FolderRole::from_str(f).ok())
                    .filter(|r| *r != FolderRole::Custom);
                let mut req = SearchRequest {
                    query,
                    account_id: account,
                    folder_role,
                    folder_name: folder,
                    unread_only: unread,
                    limit: Some(limit),
                    ..Default::default()
                };
                if server {
                    let results = engine
                        .search_server(req.clone(), Default::default(), |_| {})
                        .await?;
                    for res in results {
                        for err in &res.errors {
                            eprintln!("Server search, {}: {err}", res.account_email);
                        }
                        if res.truncated {
                            eprintln!(
                                "Server search, {}: too many matches, only the newest were downloaded.",
                                res.account_email
                            );
                        }
                        req.include_ids.extend(res.message_ids);
                    }
                }
                let msgs = engine.search_messages(req)?;
                if cli.json {
                    print_json(&msgs)?;
                } else if msgs.is_empty() {
                    println!("No matching messages.");
                } else {
                    for m in msgs {
                        println!(
                            "{}  [{}]  {}  {}",
                            m.id, m.date_iso, m.from_email, m.subject
                        );
                    }
                }
            }
            MessagesAction::Thread { id } => {
                let mut msgs = engine.get_thread(&id)?;
                for m in &mut msgs {
                    m.body_html = None;
                }
                if cli.json {
                    print_json(&msgs)?;
                } else {
                    for m in msgs {
                        println!(
                            "--- {} | {} <{}> ---\n{}\n",
                            m.summary.date_iso, m.summary.from_name, m.summary.from_email, m.body_text
                        );
                    }
                }
            }
            MessagesAction::Mark {
                id,
                read,
                unread,
                star,
                unstar,
            } => {
                let is_read = if read {
                    Some(true)
                } else if unread {
                    Some(false)
                } else {
                    None
                };
                let is_starred = if star {
                    Some(true)
                } else if unstar {
                    Some(false)
                } else {
                    None
                };
                engine.mark_message(&id, is_read, is_starred).await?;
                if cli.json {
                    print_json(&serde_json::json!({ "updated": true, "id": id }))?;
                } else {
                    println!("Updated flags for {id}.");
                }
            }
            MessagesAction::Archive { id } => {
                engine.archive_message(&id).await?;
                if cli.json {
                    print_json(&serde_json::json!({ "archived": true, "id": id }))?;
                } else {
                    println!("Archived {id}.");
                }
            }
            MessagesAction::Move { id, to } => {
                engine.move_message(&id, &to).await?;
                if cli.json {
                    print_json(&serde_json::json!({ "moved": true, "id": id, "to": to }))?;
                } else {
                    println!("Moved {id} to {to}.");
                }
            }
            MessagesAction::Delete { id, permanent } => {
                engine.delete_message(&id, permanent).await?;
                if cli.json {
                    print_json(
                        &serde_json::json!({ "deleted": true, "id": id, "permanent": permanent }),
                    )?;
                } else {
                    println!("Deleted {id} (permanent={permanent}).");
                }
            }
        },
        Commands::Drafts { action } => match action {
            DraftsAction::List { account } => {
                let drafts = engine.list_drafts(account.as_deref())?;
                if cli.json {
                    print_json(&drafts)?;
                } else if drafts.is_empty() {
                    println!("No saved drafts.");
                } else {
                    for d in drafts {
                        println!(
                            "{}  to={}  subject=\"{}\"  updated={}",
                            d.id,
                            d.to_addrs.join(","),
                            d.subject,
                            d.updated_at
                        );
                    }
                }
            }
            DraftsAction::Create {
                account,
                to,
                cc,
                subject,
                body,
            } => {
                let draft = engine.save_draft(SaveDraftInput {
                    id: None,
                    account_id: account,
                    to_addrs: split_addrs(to),
                    cc_addrs: split_addrs(cc),
                    bcc_addrs: vec![],
                    subject,
                    body_text: body,
                    in_reply_to: None,
                    references_header: None,
                })?;
                if cli.json {
                    print_json(&draft)?;
                } else {
                    println!("Saved draft {}", draft.id);
                }
            }
            DraftsAction::Delete { id } => {
                let deleted = engine.delete_draft(&id)?;
                if cli.json {
                    print_json(&serde_json::json!({ "deleted": deleted, "id": id }))?;
                } else {
                    println!("Deleted draft {id}: {deleted}");
                }
            }
            DraftsAction::Send { id, dry_run } => {
                let draft = engine
                    .db
                    .get_draft(&id)?
                    .ok_or_else(|| anyhow!("Draft '{id}' not found"))?;
                let res = engine
                    .send_email(SendEmailInput {
                        account_id: draft.account_id,
                        to_addrs: draft.to_addrs,
                        cc_addrs: draft.cc_addrs,
                        bcc_addrs: draft.bcc_addrs,
                        subject: draft.subject,
                        body_text: draft.body_text,
                        body_html: None,
                        in_reply_to: draft.in_reply_to,
                        references_header: draft.references_header,
                        dry_run,
                        draft_id: Some(draft.id),
                    })
                    .await?;
                if cli.json {
                    print_json(&res)?;
                } else {
                    println!("{}", res.message);
                }
            }
        },
        Commands::Send {
            account,
            to,
            cc,
            bcc,
            subject,
            body,
            body_file,
            reply_to,
            dry_run,
        } => {
            let body_text = if let Some(path) = body_file {
                fs::read_to_string(&path)
                    .with_context(|| format!("Failed to read body file {}", path.display()))?
            } else {
                body.ok_or_else(|| anyhow!("Provide either --body or --body-file"))?
            };

            let (in_reply_to, references_header) = if let Some(ref mid) = reply_to {
                let orig = engine.get_message(mid)?;
                let irt = orig.summary.message_id_header.clone();
                let refs = match (orig.references_header, orig.summary.message_id_header) {
                    (Some(r), Some(m)) => Some(format!("{r} {m}")),
                    (Some(r), None) => Some(r),
                    (None, Some(m)) => Some(m),
                    (None, None) => None,
                };
                (irt, refs)
            } else {
                (None, None)
            };

            let res = engine
                .send_email(SendEmailInput {
                    account_id: account,
                    to_addrs: split_addrs(to),
                    cc_addrs: split_addrs(cc),
                    bcc_addrs: split_addrs(bcc),
                    subject,
                    body_text,
                    body_html: None,
                    in_reply_to,
                    references_header,
                    dry_run,
                    draft_id: None,
                })
                .await?;
            if cli.json {
                print_json(&res)?;
            } else {
                println!("{}", res.message);
            }
        }
        Commands::Summary { limit } => {
            let summary = engine.get_inbox_summary(limit)?;
            if cli.json {
                print_json(&summary)?;
            } else {
                println!(
                    "Accounts: {}  Messages: {}  Unread Inbox: {}  Starred: {}  Drafts: {}",
                    summary.stats.total_accounts,
                    summary.stats.total_messages,
                    summary.stats.unread_inbox,
                    summary.stats.starred_messages,
                    summary.stats.total_drafts
                );
                for a in &summary.accounts {
                    println!("  - {} ({}) — {} unread", a.account.email, a.account.provider, a.unread_count);
                }
                if !summary.recent_unread.is_empty() {
                    println!("\nRecent Unread:");
                    for m in &summary.recent_unread {
                        println!("  • [{}] {} — {}", m.from_email, m.subject, m.snippet);
                    }
                }
            }
        }
        Commands::Config { action } => match action {
            ConfigAction::Show => {
                let settings = engine.get_settings()?;
                if cli.json {
                    print_json(&settings)?;
                } else {
                    println!("{}", serde_json::to_string_pretty(&settings)?);
                }
            }
            ConfigAction::Set { key, value } => {
                let mut settings = engine.get_settings()?;
                match key.as_str() {
                    "update_check_on_startup" => {
                        settings.update_check_on_startup = parse_bool(&value)?;
                    }
                    "update_check_interval_minutes" => {
                        settings.update_check_interval_minutes = value.parse()?;
                    }
                    "sync_interval_minutes" => {
                        settings.sync_interval_minutes = value.parse()?;
                    }
                    "initial_sync_limit" => {
                        settings.initial_sync_limit = value.parse()?;
                    }
                    "theme" => {
                        settings.theme = value.clone();
                    }
                    "mcp_allow_send" => {
                        settings.mcp_allow_send = parse_bool(&value)?;
                    }
                    "mcp_allow_delete" => {
                        settings.mcp_allow_delete = parse_bool(&value)?;
                    }
                    "agy_default_model" => {
                        settings.agy_default_model = if value.trim().is_empty() || value == "none" {
                            None
                        } else {
                            Some(value.clone())
                        };
                    }
                    "agy_path" => {
                        settings.agy_path = if value.trim().is_empty() || value == "none" {
                            None
                        } else {
                            Some(value.clone())
                        };
                    }
                    other => return Err(anyhow!("Unknown config key: '{other}'")),
                }
                let saved = engine.update_settings(&settings)?;
                if cli.json {
                    print_json(&saved)?;
                } else {
                    println!("Updated {key} = {value}");
                }
            }
        },
        Commands::Ask { prompt, model } => {
            let reply = engine.ask_agy(&prompt, model).await?;
            if cli.json {
                print_json(&serde_json::json!({ "prompt": prompt, "response": reply }))?;
            } else {
                println!("{reply}");
            }
        }
        Commands::SetupAgy { print_only } => {
            let current_exe = std::env::current_exe()?;
            let status = engine.get_agy_status()?;
            if print_only {
                let cmd = relay_core::agy::mcp_add_command(&current_exe);
                let snippet = relay_core::agy::mcp_config_snippet(&current_exe);
                if cli.json {
                    print_json(&serde_json::json!({
                        "agy_installed": status.installed,
                        "agy_version": status.agy_version,
                        "command": cmd,
                        "mcp_config_snippet": snippet
                    }))?;
                } else {
                    println!("Run this command to register Relay MCP in agy:\n  {cmd}\n");
                    println!("Or add this to ~/.gemini/config/mcp_config.json:\n{snippet}");
                }
            } else {
                let output = engine.register_agy_mcp(Some(current_exe))?;
                if cli.json {
                    print_json(&serde_json::json!({ "registered": true, "output": output }))?;
                } else {
                    println!("{output}");
                }
            }
        }
    }

    Ok(())
}

fn split_addrs(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .flat_map(|v| v.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_bool(value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(anyhow!("Invalid boolean '{other}'. Use true or false.")),
    }
}
