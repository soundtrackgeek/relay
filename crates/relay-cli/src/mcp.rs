use anyhow::Result;
use relay_core::{
    CreateRuleInput, FolderRole, MessageFilter, RelayEngine, RuleActions, RuleConditions,
    RuleMatchMode, SaveDraftInput, SearchRequest, SendEmailInput, UpdateRuleInput,
};
use serde_json::{json, Value};
use std::str::FromStr;
use std::sync::Arc;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";

pub async fn run_mcp_stdio(engine: Arc<RelayEngine>) -> Result<()> {
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    let stdout = tokio::io::stdout();
    run_mcp_server(engine, stdin, stdout).await
}

fn is_long_running_request(msg: &Value) -> bool {
    if msg.get("id").is_none() {
        return false;
    }
    if msg.get("method").and_then(|v| v.as_str()) != Some("tools/call") {
        return false;
    }
    let Some(params) = msg.get("params") else {
        return false;
    };
    let Some(tool_name) = params.get("name").and_then(|v| v.as_str()) else {
        return false;
    };
    match tool_name {
        "sync_mail" | "send_email" | "create_folder" | "rename_folder" | "delete_folder"
        | "move_message" | "archive_message" | "delete_message" | "mark_message" => true,
        "run_rules" => {
            let dry_run = params
                .get("arguments")
                .and_then(|a| a.get("dry_run"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            !dry_run
        }
        _ => false,
    }
}

pub async fn run_mcp_server<R, W>(
    engine: Arc<RelayEngine>,
    reader: R,
    mut writer: W,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = reader.lines();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Option<Value>>();
    let mut in_flight: usize = 0;

    loop {
        tokio::select! {
            maybe_resp = rx.recv(), if in_flight > 0 => {
                match maybe_resp {
                    Some(Some(resp)) => {
                        in_flight -= 1;
                        write_json_line(&mut writer, &resp).await?;
                    }
                    Some(None) => {
                        in_flight -= 1;
                    }
                    None => {
                        in_flight = 0;
                    }
                }
            }
            line_res = lines.next_line() => {
                let Some(line) = line_res? else {
                    break;
                };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }

                let msg: Value = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(e) => {
                        let err_resp = json!({
                            "jsonrpc": "2.0",
                            "id": Value::Null,
                            "error": {
                                "code": -32700,
                                "message": format!("Parse error: {e}")
                            }
                        });
                        write_json_line(&mut writer, &err_resp).await?;
                        continue;
                    }
                };

                if is_long_running_request(&msg) {
                    in_flight += 1;
                    let eng = engine.clone();
                    let tx_clone = tx.clone();
                    tokio::spawn(async move {
                        let resp = handle_jsonrpc_message(&eng, &msg).await;
                        let _ = tx_clone.send(resp);
                    });
                } else if let Some(response) = handle_jsonrpc_message(&engine, &msg).await {
                    write_json_line(&mut writer, &response).await?;
                }
            }
        }
    }

    while in_flight > 0 {
        match rx.recv().await {
            Some(Some(resp)) => {
                in_flight -= 1;
                write_json_line(&mut writer, &resp).await?;
            }
            Some(None) => {
                in_flight -= 1;
            }
            None => break,
        }
    }

    Ok(())
}

async fn write_json_line<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
    let mut encoded = serde_json::to_string(value)?;
    encoded.push('\n');
    writer.write_all(encoded.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

async fn handle_jsonrpc_message(engine: &Arc<RelayEngine>, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = match msg.get("method").and_then(|v| v.as_str()) {
        Some(m) => m,
        None => {
            return id.map(|req_id| {
                json_rpc_error(req_id, -32600, "Invalid Request: missing 'method'")
            });
        }
    };

    // Notifications have no `id` and MUST NOT produce a response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let req_id = id.unwrap();
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => Ok(handle_initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(handle_tools_list()),
        "tools/call" => handle_tools_call(engine, &params).await,
        "resources/list" => Ok(handle_resources_list()),
        "resources/templates/list" => Ok(handle_resource_templates_list()),
        "resources/read" => handle_resources_read(engine, &params),
        "prompts/list" => Ok(handle_prompts_list()),
        "prompts/get" => handle_prompts_get(engine, &params),
        other => return Some(json_rpc_error(req_id, -32601, &format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": res
        }),
        Err((code, message)) => json_rpc_error(req_id, code, &message),
    })
}

fn json_rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn handle_initialize(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
        requested
    } else {
        DEFAULT_PROTOCOL_VERSION
    };

    json!({
        "protocolVersion": negotiated,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false }
        },
        "serverInfo": {
            "name": "relay-mail",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "Relay provides fast local access to synced Gmail and Yahoo Mail accounts. Use `get_inbox_summary` for a quick overview, `search_messages` for full-text search, `read_message` or `read_thread` to inspect full content, and `create_draft` to prepare replies safely. You can create, rename, and delete custom folders/labels natively on Gmail and Yahoo Mail via `create_folder`, `rename_folder`, and `delete_folder` (folder deletion requires `mcp_allow_delete=true`). You can also manage automated email filter rules via `list_rules`, `create_rule`, `update_rule`, `delete_rule`, and `run_rules` (pass `dry_run: true` to preview matches safely); enabled rules run automatically on every sync. Sending emails (`send_email`) and permanent deletion (`delete_message` with `permanent: true`, or `delete_folder`) are disabled by default unless enabled in Relay Settings."
    })
}

fn handle_tools_list() -> Value {
    json!({
        "tools": [
            {
                "name": "list_accounts",
                "description": "List connected Gmail, Yahoo Mail, and custom IMAP accounts with unread counts and sync status.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_folders",
                "description": "List mailbox folders for all accounts or a specific account.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address (optional)." }
                    }
                }
            },
            {
                "name": "sync_mail",
                "description": "Trigger an IMAP sync to fetch new messages and refresh flags.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address (optional; omits syncs all accounts)." },
                        "folder": { "type": "string", "description": "Folder name or role (optional)." },
                        "limit": { "type": "integer", "description": "Max messages to fetch on initial folder sync." }
                    }
                }
            },
            {
                "name": "get_inbox_summary",
                "description": "Get an executive overview of mailbox stats, per-account unread counts, and recent unread inbox emails.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "description": "Number of recent unread emails to include (default 15)." }
                    }
                }
            },
            {
                "name": "list_messages",
                "description": "List messages with optional filters for account, folder, unread, starred, sender, or date.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email." },
                        "folder": { "type": "string", "description": "Folder role (inbox, sent, drafts, archive, spam, trash) or name." },
                        "unread_only": { "type": "boolean" },
                        "starred_only": { "type": "boolean" },
                        "from": { "type": "string", "description": "Substring match against sender email or name." },
                        "since": { "type": "string", "description": "ISO date (YYYY-MM-DD) or RFC3339 timestamp." },
                        "limit": { "type": "integer", "description": "Max results (default 25)." },
                        "offset": { "type": "integer", "description": "Pagination offset (default 0)." }
                    }
                }
            },
            {
                "name": "search_messages",
                "description": "Fast full-text SQLite FTS5 search across subject, sender, recipients, and body text. Covers only mail Relay has downloaded (recent mail); set server=true to search the full mailbox.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search query (supports keywords, email addresses, invoice numbers)." },
                        "account": { "type": "string" },
                        "folder": { "type": "string", "description": "Optional folder role (inbox, sent, archive, etc.) or folder name." },
                        "unread_only": { "type": "boolean" },
                        "server": { "type": "boolean", "description": "Also search the mail server for mail not downloaded yet. Slower (default false)." },
                        "limit": { "type": "integer", "description": "Max results (default 25)." },
                        "offset": { "type": "integer" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "read_message",
                "description": "Read full details of a single email including plain-text body, headers, and attachment metadata.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" },
                        "include_html": { "type": "boolean", "description": "Include raw HTML body if available (default false to save tokens)." }
                    },
                    "required": ["message_id"]
                }
            },
            {
                "name": "read_thread",
                "description": "Read all messages in the same conversation thread ordered chronologically.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" }
                    },
                    "required": ["message_id"]
                }
            },
            {
                "name": "mark_message",
                "description": "Update read/unread or starred/unstarred flags on a message locally and on IMAP.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" },
                        "is_read": { "type": "boolean" },
                        "is_starred": { "type": "boolean" }
                    },
                    "required": ["message_id"]
                }
            },
            {
                "name": "archive_message",
                "description": "Archive a message (removes from Gmail INBOX or moves to Archive folder on Yahoo/Custom).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" }
                    },
                    "required": ["message_id"]
                }
            },
            {
                "name": "move_message",
                "description": "Move a message to another folder by folder ID, name, or role.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" },
                        "folder": { "type": "string" }
                    },
                    "required": ["message_id", "folder"]
                }
            },
            {
                "name": "delete_message",
                "description": "Move a message to Trash, or permanently delete if permanent=true (permanent deletion requires mcp_allow_delete setting). Messages already in Trash are only removed with permanent=true.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "message_id": { "type": "string" },
                        "permanent": { "type": "boolean", "description": "Permanently delete instead of moving to Trash (default false)." }
                    },
                    "required": ["message_id"]
                }
            },
            {
                "name": "list_drafts",
                "description": "List saved local email drafts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string" }
                    }
                }
            },
            {
                "name": "create_draft",
                "description": "Create or update a local email draft safely without sending it.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Existing draft ID to update (optional)." },
                        "account": { "type": "string", "description": "Account ID or email address." },
                        "to": { "type": "array", "items": { "type": "string" } },
                        "cc": { "type": "array", "items": { "type": "string" } },
                        "bcc": { "type": "array", "items": { "type": "string" } },
                        "subject": { "type": "string" },
                        "body": { "type": "string" },
                        "in_reply_to": { "type": "string" },
                        "references": { "type": "string" }
                    },
                    "required": ["account", "subject", "body"]
                }
            },
            {
                "name": "send_email",
                "description": "Send an email via SMTP (or validate with dry_run=true). Sending requires mcp_allow_send=true in Relay Settings.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address." },
                        "to": { "type": "array", "items": { "type": "string" } },
                        "cc": { "type": "array", "items": { "type": "string" } },
                        "bcc": { "type": "array", "items": { "type": "string" } },
                        "subject": { "type": "string" },
                        "body": { "type": "string" },
                        "in_reply_to": { "type": "string" },
                        "references": { "type": "string" },
                        "dry_run": { "type": "boolean", "description": "Validate inputs without sending (default false)." },
                        "draft_id": { "type": "string" }
                    },
                    "required": ["account", "to", "subject", "body"]
                }
            },
            {
                "name": "create_folder",
                "description": "Create a new custom folder/label natively on Gmail (label, including nested like Finance/Receipts) or Yahoo Mail (folder) via IMAP.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address." },
                        "name": { "type": "string", "description": "Folder or label name to create." }
                    },
                    "required": ["account", "name"]
                }
            },
            {
                "name": "rename_folder",
                "description": "Rename an existing custom folder/label via IMAP (system folders like INBOX/Sent/Trash cannot be renamed).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address." },
                        "folder": { "type": "string", "description": "Existing folder ID, remote name, or display name." },
                        "new_name": { "type": "string", "description": "New folder/label name." }
                    },
                    "required": ["account", "folder", "new_name"]
                }
            },
            {
                "name": "delete_folder",
                "description": "Delete a custom folder/label via IMAP. Blocked on system folders and requires mcp_allow_delete=true in Relay Settings.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Account ID or email address." },
                        "folder": { "type": "string", "description": "Custom folder ID, remote name, or display name." }
                    },
                    "required": ["account", "folder"]
                }
            },
            {
                "name": "list_rules",
                "description": "List automated email filter rules stored in Relay.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "account": { "type": "string", "description": "Optional account ID or email (includes global rules)." }
                    }
                }
            },
            {
                "name": "create_rule",
                "description": "Create an automated email filter rule in Relay (runs automatically on every IMAP sync for Gmail and Yahoo Mail). Destination folders in move_to_folder are auto-created if missing.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Short descriptive rule name." },
                        "account": { "type": "string", "description": "Optional account ID or email (omit to apply to all accounts)." },
                        "match_mode": { "type": "string", "enum": ["all", "any"], "description": "Whether all or any conditions must match (default all)." },
                        "from_contains": { "type": "string" },
                        "to_contains": { "type": "string" },
                        "subject_contains": { "type": "string" },
                        "body_contains": { "type": "string" },
                        "has_attachments": { "type": "boolean" },
                        "source_folder_role": { "type": "string", "description": "Folder role to match (default inbox)." },
                        "move_to_folder": { "type": "string", "description": "Destination folder/label name (auto-created on IMAP if missing)." },
                        "archive": { "type": "boolean" },
                        "mark_read": { "type": "boolean" },
                        "mark_starred": { "type": "boolean" },
                        "move_to_trash": { "type": "boolean" },
                        "priority": { "type": "integer", "description": "Lower runs first (default 100)." },
                        "stop_processing": { "type": "boolean", "description": "Stop evaluating lower-priority rules when matched." },
                        "enabled": { "type": "boolean", "description": "Default true." }
                    },
                    "required": ["name"]
                }
            },
            {
                "name": "update_rule",
                "description": "Update an existing automated email filter rule (enable/disable, rename, change conditions or actions).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "rule_id": { "type": "string" },
                        "name": { "type": "string" },
                        "account": { "type": "string", "description": "Account ID/email, or empty string to make global." },
                        "enabled": { "type": "boolean" },
                        "priority": { "type": "integer" },
                        "stop_processing": { "type": "boolean" },
                        "match_mode": { "type": "string", "enum": ["all", "any"] },
                        "from_contains": { "type": "string" },
                        "to_contains": { "type": "string" },
                        "subject_contains": { "type": "string" },
                        "body_contains": { "type": "string" },
                        "has_attachments": { "type": "boolean" },
                        "source_folder_role": { "type": "string" },
                        "move_to_folder": { "type": "string" },
                        "archive": { "type": "boolean" },
                        "mark_read": { "type": "boolean" },
                        "mark_starred": { "type": "boolean" },
                        "move_to_trash": { "type": "boolean" }
                    },
                    "required": ["rule_id"]
                }
            },
            {
                "name": "delete_rule",
                "description": "Delete an automated email filter rule by ID.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "rule_id": { "type": "string" }
                    },
                    "required": ["rule_id"]
                }
            },
            {
                "name": "run_rules",
                "description": "Run enabled filter rules (or a specific rule_id) retroactively across cached messages. Use dry_run=true to preview matches safely before moving/modifying mail.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "rule_id": { "type": "string", "description": "Optional specific rule ID to run." },
                        "account": { "type": "string", "description": "Optional account ID or email." },
                        "dry_run": { "type": "boolean", "description": "Preview matching messages without making changes (default false)." },
                        "limit": { "type": "integer", "description": "Max cached messages to scan (default 200)." }
                    }
                }
            }
        ]
    })
}

async fn handle_tools_call(
    engine: &Arc<RelayEngine>,
    params: &Value,
) -> std::result::Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| (-32602, "Missing tool 'name'".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    let exec_result: std::result::Result<Value, String> = match name {
        "list_accounts" => engine
            .list_accounts()
            .and_then(|v| serde_json::to_value(v).map_err(Into::into))
            .map_err(|e| e.to_string()),
        "list_folders" => {
            let acc = args.get("account").and_then(|v| v.as_str());
            engine
                .list_folders(acc)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "sync_mail" => {
            let acc = args.get("account").and_then(|v| v.as_str());
            let folder = args.get("folder").and_then(|v| v.as_str());
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            if let Some(a) = acc {
                let res = engine.sync_account(a, folder, limit).await;
                serde_json::to_value(res).map_err(|e| e.to_string())
            } else {
                engine
                    .sync_all(limit)
                    .await
                    .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                    .map_err(|e| e.to_string())
            }
        }
        "get_inbox_summary" => {
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(15) as usize;
            engine
                .get_inbox_summary(limit)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "list_messages" => {
            let folder_str = args.get("folder").and_then(|v| v.as_str());
            let folder_role = folder_str
                .and_then(|f| FolderRole::from_str(f).ok())
                .filter(|r| *r != FolderRole::Custom);
            let folder_name = if folder_role.is_some() {
                None
            } else {
                folder_str.map(String::from)
            };
            let filter = MessageFilter {
                account_id: args.get("account").and_then(|v| v.as_str()).map(String::from),
                folder_id: None,
                folder_role,
                folder_name,
                unread_only: args
                    .get("unread_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                starred_only: args
                    .get("starred_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                from: args.get("from").and_then(|v| v.as_str()).map(String::from),
                since: args.get("since").and_then(|v| v.as_str()).map(String::from),
                limit: args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize)
                    .or(Some(25)),
                offset: args
                    .get("offset")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize),
            };
            engine
                .list_messages(filter)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "search_messages" => {
            let query = match args.get("query").and_then(|v| v.as_str()) {
                Some(q) => q.to_string(),
                None => return Ok(tool_error("Missing required argument 'query'")),
            };
            let folder_role = args
                .get("folder")
                .and_then(|v| v.as_str())
                .and_then(|f| FolderRole::from_str(f).ok())
                .filter(|r| *r != FolderRole::Custom);
            let mut req = SearchRequest {
                query,
                account_id: args.get("account").and_then(|v| v.as_str()).map(String::from),
                folder_role,
                folder_name: args.get("folder").and_then(|v| v.as_str()).map(String::from),
                unread_only: args
                    .get("unread_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                limit: args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize)
                    .or(Some(25)),
                offset: args
                    .get("offset")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize),
                ..Default::default()
            };
            if args.get("server").and_then(|v| v.as_bool()).unwrap_or(false) {
                match engine
                    .search_server(req.clone(), Default::default(), |_| {})
                    .await
                {
                    Ok(results) => {
                        // Partial results would look complete, so a failure is reported as one.
                        let errors: Vec<String> = results
                            .iter()
                            .flat_map(|r| {
                                r.errors.iter().map(move |e| format!("{}: {e}", r.account_email))
                            })
                            .collect();
                        if !errors.is_empty() {
                            return Ok(tool_error(&format!(
                                "Server search incomplete ({}). Matches found so far are cached; retry without server=true to list them.",
                                errors.join("; ")
                            )));
                        }
                        req.include_ids = results.into_iter().flat_map(|r| r.message_ids).collect();
                    }
                    Err(e) => return Ok(tool_error(&e.to_string())),
                }
            }
            engine
                .search_messages(req)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "read_message" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            let include_html = args
                .get("include_html")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            engine
                .get_message(id)
                .and_then(|mut msg| {
                    if !include_html {
                        msg.body_html = None;
                    }
                    serde_json::to_value(msg).map_err(Into::into)
                })
                .map_err(|e| e.to_string())
        }
        "read_thread" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            engine
                .get_thread(id)
                .and_then(|mut msgs| {
                    for m in &mut msgs {
                        m.body_html = None;
                    }
                    serde_json::to_value(msgs).map_err(Into::into)
                })
                .map_err(|e| e.to_string())
        }
        "mark_message" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            let is_read = args.get("is_read").and_then(|v| v.as_bool());
            let is_starred = args.get("is_starred").and_then(|v| v.as_bool());
            engine
                .mark_message(id, is_read, is_starred)
                .await
                .map(|()| json!({ "updated": true, "message_id": id }))
                .map_err(|e| e.to_string())
        }
        "archive_message" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            engine
                .archive_message(id)
                .await
                .map(|()| json!({ "archived": true, "message_id": id }))
                .map_err(|e| e.to_string())
        }
        "move_message" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            let folder = match args.get("folder").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'folder'")),
            };
            engine
                .move_message(id, folder)
                .await
                .map(|()| json!({ "moved": true, "message_id": id, "folder": folder }))
                .map_err(|e| e.to_string())
        }
        "delete_message" => {
            let id = match args.get("message_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'message_id'")),
            };
            let permanent = args
                .get("permanent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if permanent {
                let settings = engine.get_settings().unwrap_or_default();
                if !settings.mcp_allow_delete {
                    return Ok(tool_error(
                        "Permanent deletion via MCP is disabled for safety. Enable 'Allow MCP agents to permanently delete emails' in Relay Settings (or run `relay-cli config set mcp_allow_delete true`), or omit `permanent` to move to Trash.",
                    ));
                }
            }
            engine
                .delete_message(id, permanent)
                .await
                .map(|()| json!({ "deleted": true, "permanent": permanent, "message_id": id }))
                .map_err(|e| e.to_string())
        }
        "list_drafts" => {
            let acc = args.get("account").and_then(|v| v.as_str());
            engine
                .list_drafts(acc)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "create_draft" => {
            let account = match args.get("account").and_then(|v| v.as_str()) {
                Some(v) => v.to_string(),
                None => return Ok(tool_error("Missing required argument 'account'")),
            };
            let subject = args
                .get("subject")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let body_text = args
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let input = SaveDraftInput {
                id: args.get("id").and_then(|v| v.as_str()).map(String::from),
                account_id: account,
                to_addrs: string_array_arg(&args, "to"),
                cc_addrs: string_array_arg(&args, "cc"),
                bcc_addrs: string_array_arg(&args, "bcc"),
                subject,
                body_text,
                in_reply_to: args
                    .get("in_reply_to")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                references_header: args
                    .get("references")
                    .and_then(|v| v.as_str())
                    .map(String::from),
            };
            engine
                .save_draft(input)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "send_email" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !dry_run {
                let settings = engine.get_settings().unwrap_or_default();
                if !settings.mcp_allow_send {
                    return Ok(tool_error(
                        "Sending email via MCP is disabled for safety. Use `create_draft` instead, or enable 'Allow MCP agents to send emails' in Relay Settings (`relay-cli config set mcp_allow_send true`). You can also call `send_email` with `dry_run: true` to validate.",
                    ));
                }
            }
            let account = match args.get("account").and_then(|v| v.as_str()) {
                Some(v) => v.to_string(),
                None => return Ok(tool_error("Missing required argument 'account'")),
            };
            let subject = args
                .get("subject")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let body_text = args
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let input = SendEmailInput {
                account_id: account,
                to_addrs: string_array_arg(&args, "to"),
                cc_addrs: string_array_arg(&args, "cc"),
                bcc_addrs: string_array_arg(&args, "bcc"),
                subject,
                body_text,
                body_html: None,
                in_reply_to: args
                    .get("in_reply_to")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                references_header: args
                    .get("references")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                dry_run,
                draft_id: args
                    .get("draft_id")
                    .and_then(|v| v.as_str())
                    .map(String::from),
            };
            engine
                .send_email(input)
                .await
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "create_folder" => {
            let account = match args.get("account").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'account'")),
            };
            let folder_name = match args.get("name").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'name'")),
            };
            engine
                .create_folder(account, folder_name)
                .await
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "rename_folder" => {
            let account = match args.get("account").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'account'")),
            };
            let folder = match args.get("folder").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'folder'")),
            };
            let new_name = match args.get("new_name").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'new_name'")),
            };
            engine
                .rename_folder(account, folder, new_name)
                .await
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "delete_folder" => {
            let settings = engine.get_settings().unwrap_or_default();
            if !settings.mcp_allow_delete {
                return Ok(tool_error(
                    "Deleting folders via MCP is disabled for safety. Enable 'Allow MCP agents to permanently delete emails' in Relay Settings (or run `relay-cli config set mcp_allow_delete true`).",
                ));
            }
            let account = match args.get("account").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'account'")),
            };
            let folder = match args.get("folder").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'folder'")),
            };
            engine
                .delete_folder(account, folder)
                .await
                .map(|deleted| json!({ "deleted": deleted, "folder": folder }))
                .map_err(|e| e.to_string())
        }
        "list_rules" => {
            let acc = args.get("account").and_then(|v| v.as_str());
            engine
                .list_rules(acc)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "create_rule" => {
            let rule_name = match args.get("name").and_then(|v| v.as_str()) {
                Some(v) => v.to_string(),
                None => return Ok(tool_error("Missing required argument 'name'")),
            };
            let match_mode = args
                .get("match_mode")
                .and_then(|v| v.as_str())
                .and_then(|s| RuleMatchMode::from_str(s).ok())
                .unwrap_or(RuleMatchMode::All);
            let source_folder_role = args
                .get("source_folder_role")
                .and_then(|v| v.as_str())
                .and_then(|s| FolderRole::from_str(s).ok());
            let input = CreateRuleInput {
                name: rule_name,
                account_id: args.get("account").and_then(|v| v.as_str()).map(String::from),
                enabled: args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
                priority: args
                    .get("priority")
                    .and_then(|v| v.as_i64())
                    .map(|p| p as i32)
                    .unwrap_or(100),
                stop_processing: args
                    .get("stop_processing")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                match_mode,
                conditions: RuleConditions {
                    from_contains: args
                        .get("from_contains")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    to_contains: args
                        .get("to_contains")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    subject_contains: args
                        .get("subject_contains")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    body_contains: args
                        .get("body_contains")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    has_attachments: args.get("has_attachments").and_then(|v| v.as_bool()),
                    source_folder_role,
                },
                actions: RuleActions {
                    move_to_folder: args
                        .get("move_to_folder")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    archive: args
                        .get("archive")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    mark_read: args
                        .get("mark_read")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    mark_starred: args
                        .get("mark_starred")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    move_to_trash: args
                        .get("move_to_trash")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                },
            };
            engine
                .create_rule(input)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "update_rule" => {
            let rule_id = match args.get("rule_id").and_then(|v| v.as_str()) {
                Some(v) => v.to_string(),
                None => return Ok(tool_error("Missing required argument 'rule_id'")),
            };
            let existing = match engine.db.get_rule(&rule_id) {
                Ok(Some(r)) => r,
                Ok(None) => return Ok(tool_error(&format!("Rule '{rule_id}' not found"))),
                Err(e) => return Ok(tool_error(&e.to_string())),
            };

            let mut conditions = existing.conditions.clone();
            if args.get("from_contains").is_some() {
                conditions.from_contains = args
                    .get("from_contains")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if args.get("to_contains").is_some() {
                conditions.to_contains = args
                    .get("to_contains")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if args.get("subject_contains").is_some() {
                conditions.subject_contains = args
                    .get("subject_contains")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if args.get("body_contains").is_some() {
                conditions.body_contains = args
                    .get("body_contains")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if args.get("has_attachments").is_some() {
                conditions.has_attachments = args.get("has_attachments").and_then(|v| v.as_bool());
            }
            if args.get("source_folder_role").is_some() {
                conditions.source_folder_role = args
                    .get("source_folder_role")
                    .and_then(|v| v.as_str())
                    .and_then(|s| FolderRole::from_str(s).ok());
            }

            let mut actions = existing.actions.clone();
            if args.get("move_to_folder").is_some() {
                actions.move_to_folder = args
                    .get("move_to_folder")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if let Some(v) = args.get("archive").and_then(|v| v.as_bool()) {
                actions.archive = v;
            }
            if let Some(v) = args.get("mark_read").and_then(|v| v.as_bool()) {
                actions.mark_read = v;
            }
            if let Some(v) = args.get("mark_starred").and_then(|v| v.as_bool()) {
                actions.mark_starred = v;
            }
            if let Some(v) = args.get("move_to_trash").and_then(|v| v.as_bool()) {
                actions.move_to_trash = v;
            }

            let account_id = args
                .get("account")
                .map(|v| v.as_str().map(String::from).filter(|s| !s.trim().is_empty()));
            let input = UpdateRuleInput {
                name: args.get("name").and_then(|v| v.as_str()).map(String::from),
                account_id,
                enabled: args.get("enabled").and_then(|v| v.as_bool()),
                priority: args
                    .get("priority")
                    .and_then(|v| v.as_i64())
                    .map(|p| p as i32),
                stop_processing: args.get("stop_processing").and_then(|v| v.as_bool()),
                match_mode: args
                    .get("match_mode")
                    .and_then(|v| v.as_str())
                    .and_then(|s| RuleMatchMode::from_str(s).ok()),
                conditions: Some(conditions),
                actions: Some(actions),
            };
            engine
                .update_rule(&rule_id, input)
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        "delete_rule" => {
            let rule_id = match args.get("rule_id").and_then(|v| v.as_str()) {
                Some(v) => v,
                None => return Ok(tool_error("Missing required argument 'rule_id'")),
            };
            engine
                .delete_rule(rule_id)
                .map(|deleted| json!({ "deleted": deleted, "rule_id": rule_id }))
                .map_err(|e| e.to_string())
        }
        "run_rules" => {
            let rule_id = args.get("rule_id").and_then(|v| v.as_str());
            let acc = args.get("account").and_then(|v| v.as_str());
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            engine
                .run_rules(rule_id, acc, dry_run, limit)
                .await
                .and_then(|v| serde_json::to_value(v).map_err(Into::into))
                .map_err(|e| e.to_string())
        }
        unknown => return Err((-32602, format!("Unknown tool: {unknown}"))),
    };

    Ok(match exec_result {
        Ok(data) => {
            let pretty = serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string());
            json!({
                "content": [{ "type": "text", "text": pretty }],
                "isError": false
            })
        }
        Err(msg) => tool_error(&msg),
    })
}

fn tool_error(msg: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true
    })
}

fn string_array_arg(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn handle_resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": "relay://accounts",
                "name": "Connected Accounts",
                "description": "All configured Gmail, Yahoo Mail, and custom IMAP accounts.",
                "mimeType": "application/json"
            },
            {
                "uri": "relay://inbox/unread",
                "name": "Unread Inbox Messages",
                "description": "Up to 50 most recent unread inbox emails across all accounts.",
                "mimeType": "application/json"
            },
            {
                "uri": "relay://stats",
                "name": "Mailbox Stats",
                "description": "Counts of accounts, folders, messages, unread items, starred items, and drafts.",
                "mimeType": "application/json"
            },
            {
                "uri": "relay://rules",
                "name": "Email Filter Rules",
                "description": "All configured automated email filter rules in Relay.",
                "mimeType": "application/json"
            }
        ]
    })
}

fn handle_resource_templates_list() -> Value {
    json!({
        "resourceTemplates": [
            {
                "uriTemplate": "relay://message/{id}",
                "name": "Email Message",
                "description": "Full plain-text contents and metadata for a specific message ID.",
                "mimeType": "application/json"
            },
            {
                "uriTemplate": "relay://account/{id}/folders",
                "name": "Account Folders",
                "description": "List of IMAP folders for a given account ID or email address.",
                "mimeType": "application/json"
            }
        ]
    })
}

fn handle_resources_read(
    engine: &Arc<RelayEngine>,
    params: &Value,
) -> std::result::Result<Value, (i64, String)> {
    let uri = params
        .get("uri")
        .and_then(|v| v.as_str())
        .ok_or_else(|| (-32602, "Missing resource 'uri'".to_string()))?;

    let payload = if uri == "relay://accounts" {
        let data = engine.list_accounts().map_err(|e| (-32000, e.to_string()))?;
        serde_json::to_string_pretty(&data).map_err(|e| (-32000, e.to_string()))?
    } else if uri == "relay://inbox/unread" {
        let data = engine
            .list_messages(MessageFilter {
                folder_role: Some(FolderRole::Inbox),
                unread_only: true,
                limit: Some(50),
                ..Default::default()
            })
            .map_err(|e| (-32000, e.to_string()))?;
        serde_json::to_string_pretty(&data).map_err(|e| (-32000, e.to_string()))?
    } else if uri == "relay://stats" {
        let data = engine.get_stats().map_err(|e| (-32000, e.to_string()))?;
        serde_json::to_string_pretty(&data).map_err(|e| (-32000, e.to_string()))?
    } else if uri == "relay://rules" {
        let data = engine.list_rules(None).map_err(|e| (-32000, e.to_string()))?;
        serde_json::to_string_pretty(&data).map_err(|e| (-32000, e.to_string()))?
    } else if let Some(msg_id) = uri.strip_prefix("relay://message/") {
        let mut msg = engine
            .get_message(msg_id)
            .map_err(|e| (-32000, e.to_string()))?;
        msg.body_html = None;
        serde_json::to_string_pretty(&msg).map_err(|e| (-32000, e.to_string()))?
    } else if let Some(rest) = uri.strip_prefix("relay://account/") {
        if let Some(acc_id) = rest.strip_suffix("/folders") {
            let folders = engine
                .list_folders(Some(acc_id))
                .map_err(|e| (-32000, e.to_string()))?;
            serde_json::to_string_pretty(&folders).map_err(|e| (-32000, e.to_string()))?
        } else {
            return Err((-32602, format!("Unknown resource URI: {uri}")));
        }
    } else {
        return Err((-32602, format!("Unknown resource URI: {uri}")));
    };

    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": payload
        }]
    }))
}

fn handle_prompts_list() -> Value {
    json!({
        "prompts": [
            {
                "name": "daily_briefing",
                "description": "Summarize unread emails across Gmail and Yahoo Mail into priorities and action items.",
                "arguments": []
            },
            {
                "name": "triage_inbox",
                "description": "Categorize recent unread emails (Urgent, Action Needed, FYI, Newsletter) and suggest next steps.",
                "arguments": []
            },
            {
                "name": "draft_reply",
                "description": "Read a message thread and prepare a concise, polite reply draft saved in Relay.",
                "arguments": [
                    { "name": "message_id", "description": "ID of the message to reply to.", "required": true },
                    { "name": "instructions", "description": "Tone or key points to include.", "required": false }
                ]
            }
        ]
    })
}

fn handle_prompts_get(
    engine: &Arc<RelayEngine>,
    params: &Value,
) -> std::result::Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| (-32602, "Missing prompt 'name'".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    match name {
        "daily_briefing" => {
            let summary = engine
                .get_inbox_summary(20)
                .map_err(|e| (-32000, e.to_string()))?;
            let summary_json =
                serde_json::to_string_pretty(&summary).unwrap_or_else(|_| "{}".to_string());
            Ok(json!({
                "description": "Daily email briefing",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Give me a concise daily briefing based on my Relay inbox summary. Group by Urgent, Needs Reply, Bills/Receipts, and FYI/Newsletters. Use `read_message` if you need full details on any item.\n\n{summary_json}")
                    }
                }]
            }))
        }
        "triage_inbox" => Ok(json!({
            "description": "Triage unread inbox messages",
            "messages": [{
                "role": "user",
                "content": {
                    "type": "text",
                    "text": "Call `list_messages` with `folder: \"inbox\"` and `unread_only: true`, then categorize each email into Urgent, Action Needed, Waiting/FYI, or Low Priority/Archive candidates. Do not delete or send anything without asking me first."
                }
            }]
        })),
        "draft_reply" => {
            let message_id = args
                .get("message_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| (-32602, "Missing prompt argument 'message_id'".to_string()))?;
            let instructions = args
                .get("instructions")
                .and_then(|v| v.as_str())
                .unwrap_or("Keep it clear, polite, and concise.");
            Ok(json!({
                "description": "Draft a reply to a message",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Read thread for message `{message_id}` using `read_thread`, then save a draft reply using `create_draft` (do NOT send it). Guidance: {instructions}")
                    }
                }]
            }))
        }
        other => Err((-32602, format!("Unknown prompt: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::{
        db::{AttachmentMetaInput, UpsertMessageInput},
        Account, AuthMethod, ProviderKind,
    };

    async fn send_lines(engine: Arc<RelayEngine>, requests: &[Value]) -> Vec<Value> {
        let mut input = String::new();
        for r in requests {
            input.push_str(&serde_json::to_string(r).unwrap());
            input.push('\n');
        }
        let cursor = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        run_mcp_server(engine, tokio::io::BufReader::new(cursor), &mut output)
            .await
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn mcp_roundtrip_tools_resources_prompts_and_safety_guards() {
        let temp_dir = std::env::temp_dir().join(format!("relay-mcp-{}", uuid::Uuid::new_v4()));
        let engine = Arc::new(RelayEngine::open_in_memory(temp_dir.clone()).unwrap());

        engine
            .db
            .insert_account(&Account {
                id: "acc-1".to_string(),
                email: "user@gmail.com".to_string(),
                display_name: "Test User".to_string(),
                provider: ProviderKind::Gmail,
                auth_method: AuthMethod::AppPassword,
                imap_host: "imap.gmail.com".to_string(),
                imap_port: 993,
                smtp_host: "smtp.gmail.com".to_string(),
                smtp_port: 465,
                smtp_use_ssl: true,
                auto_saves_sent: true,
                oauth_client_id: None,
                last_synced_at: None,
                last_sync_error: None,
                created_at: "2026-12-19T00:00:00Z".to_string(),
            })
            .unwrap();
        let inbox = engine
            .db
            .upsert_folder("acc-1", "INBOX", "Inbox", FolderRole::Inbox, "/")
            .unwrap();
        let msg_id = engine
            .db
            .upsert_message_with_attachments(&UpsertMessageInput {
                account_id: "acc-1".to_string(),
                folder_id: inbox.id,
                uid: 42,
                message_id_header: Some("<hello@example.com>".to_string()),
                thread_id: "t-1".to_string(),
                in_reply_to: None,
                references_header: None,
                subject: "Welcome to Relay".to_string(),
                from_name: "Team".to_string(),
                from_email: "team@example.com".to_string(),
                to_addrs: vec!["user@gmail.com".to_string()],
                cc_addrs: vec![],
                reply_to: None,
                date_ts: 1_700_000_000,
                date_iso: "2023-11-14T22:13:20Z".to_string(),
                snippet: "Your inbox is ready".to_string(),
                body_text: "Your lightweight inbox is ready!".to_string(),
                body_html: Some("<p>Your lightweight inbox is ready!</p>".to_string()),
                is_read: false,
                is_starred: false,
                is_answered: false,
                size_bytes: 200,
                attachments: vec![AttachmentMetaInput {
                    part_index: 0,
                    filename: "guide.txt".to_string(),
                    content_type: "text/plain".to_string(),
                    size_bytes: 12,
                    content_id: None,
                    is_inline: false,
                }],
            })
            .unwrap();

        let reqs = vec![
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_accounts","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_messages","arguments":{"query":"lightweight"}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"read_message","arguments":{"message_id":msg_id}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"create_draft","arguments":{"account":"user@gmail.com","to":["team@example.com"],"subject":"Re: Welcome","body":"Thanks!"}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"send_email","arguments":{"account":"user@gmail.com","to":["team@example.com"],"subject":"Blocked","body":"Should fail"}}}),
            json!({"jsonrpc":"2.0","id":8,"method":"resources/read","params":{"uri":"relay://stats"}}),
            json!({"jsonrpc":"2.0","id":9,"method":"prompts/get","params":{"name":"daily_briefing"}}),
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"delete_folder","arguments":{"account":"user@gmail.com","folder":"Custom"}}}),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"create_rule","arguments":{"name":"Welcome Rule","from_contains":"team@example.com","subject_contains":"Welcome","move_to_folder":"Onboarding","mark_read":true}}}),
            json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"run_rules","arguments":{"dry_run":true}}}),
            json!({"jsonrpc":"2.0","id":13,"method":"resources/read","params":{"uri":"relay://rules"}}),
            json!({"jsonrpc":"2.0","id":14,"method":"unknown/method"}),
            // This account has no Trash folder: a soft delete must not become a permanent one.
            json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"delete_message","arguments":{"message_id":msg_id}}}),
        ];

        let responses = send_lines(engine.clone(), &reqs).await;
        // notifications/initialized must NOT emit a response
        assert_eq!(responses.len(), 15);
        let by_id = |id: i64| -> &Value {
            responses
                .iter()
                .find(|r| r["id"].as_i64() == Some(id))
                .unwrap_or_else(|| panic!("missing response for id {id}"))
        };

        assert_eq!(by_id(1)["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(by_id(2)["result"]["tools"].as_array().unwrap().len(), 23);
        assert_eq!(by_id(3)["result"]["isError"], false);
        assert!(by_id(3)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("user@gmail.com"));
        assert!(by_id(4)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Welcome to Relay"));
        // read_message strips html by default
        assert!(by_id(5)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"body_html\": null"));
        // create_draft succeeds
        assert_eq!(by_id(6)["result"]["isError"], false);
        // send_email is blocked by default safety guard
        assert_eq!(by_id(7)["result"]["isError"], true);
        assert!(by_id(7)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled for safety"));
        // resources/read returns stats
        assert!(by_id(8)["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"total_messages\": 1"));
        // prompts/get returns briefing messages
        assert_eq!(by_id(9)["result"]["messages"].as_array().unwrap().len(), 1);
        // delete_folder is blocked by default safety guard
        assert_eq!(by_id(10)["result"]["isError"], true);
        assert!(by_id(10)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled for safety"));
        // delete_message without permanent refuses when it cannot move to Trash
        assert_eq!(by_id(15)["result"]["isError"], true);
        assert!(by_id(15)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("No Trash folder"));
        // create_rule succeeds and dry_run run_rules matches the seeded Welcome email
        assert_eq!(by_id(11)["result"]["isError"], false);
        let created_rule: Value =
            serde_json::from_str(by_id(11)["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let rule_id = created_rule["id"].as_str().unwrap().to_string();
        assert_eq!(by_id(12)["result"]["isError"], false);
        assert!(by_id(12)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("move_to_folder:Onboarding"));
        // resources/read relay://rules includes the created rule
        assert!(by_id(13)["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Welcome Rule"));
        // unknown method returns -32601
        assert_eq!(by_id(14)["error"]["code"], -32601);

        // Also test update_rule & delete_rule round-trip
        let follow_up = vec![
            json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"update_rule","arguments":{"rule_id":rule_id,"enabled":false}}}),
            json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"delete_rule","arguments":{"rule_id":rule_id}}}),
        ];
        let fu_res = send_lines(engine, &follow_up).await;
        assert_eq!(fu_res[0]["result"]["isError"], false);
        assert!(fu_res[0]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"enabled\": false"));
        assert_eq!(fu_res[1]["result"]["isError"], false);
        assert!(fu_res[1]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"deleted\": true"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn classifies_long_running_mcp_requests() {
        use super::is_long_running_request;

        assert!(is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "run_rules", "arguments": { "dry_run": false } }
        })));
        assert!(is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "run_rules", "arguments": {} }
        })));
        assert!(!is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "run_rules", "arguments": { "dry_run": true } }
        })));
        assert!(!is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "list_accounts", "arguments": {} }
        })));
        assert!(is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "sync_mail", "arguments": {} }
        })));
        assert!(!is_long_running_request(&json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": { "name": "sync_mail", "arguments": {} }
        })));
    }
}
