# Relay

A fast, lightweight, AI-agent-friendly desktop email client for **Gmail** and **Yahoo Mail** built with **Rust + Tauri 2 + React**.

Relay ships with:
- A sleek 3-pane desktop GUI (`Relay`) using OS-native TLS (`native-tls`) and Windows Credential Manager (`keyring`).
- **Full-mailbox search**: instant results from downloaded mail, then matches from the Gmail and Yahoo servers (newest 100 per folder, 400 per account).
- A shared local SQLite database with **WAL mode** and **FTS5 full-text search** so the GUI, CLI, and MCP server stay fast and work side by side.
- A standalone CLI (`relay-cli`) with `--json` output and a built-in **MCP stdio server** (`relay-cli mcp`) designed to plug directly into **Antigravity CLI (`agy`)** so you can query your mail with your Gemini Ultra subscription.
- Automated **GitHub Actions** Windows `.exe` releases and **in-app updates** (checks on startup, every 30 minutes by default — configurable in Settings — plus a manual **Check for Update** button).

## Architecture

```
relay/
├── crates/
│   ├── relay-core/   # Shared IMAP, SMTP, MIME, SQLite+FTS5, keyring, OAuth2, agy helper
│   └── relay-cli/    # Standalone CLI (--json) + MCP JSON-RPC 2.0 stdio server
├── src-tauri/        # Tauri 2 desktop backend, background sync & updater
├── src/              # React 19 + TypeScript + Vite 6 lightweight UI
└── .github/workflows/
    ├── ci.yml        # Build, test, and clippy on windows-latest
    └── release.yml   # Build installable Windows .exe & publish GitHub Release
```

## Installation (Windows)

Download the latest `Relay_*_x64-setup.exe` from [GitHub Releases](https://github.com/soundtrackgeek/relay/releases/latest) and run it (installs per-user with no admin rights required).

A standalone `relay-cli-windows-x64.exe` is also attached to every release for headless/agent usage.

## Connecting Accounts

### Gmail
1. Enable 2-Step Verification on your Google Account.
2. Create an App Password at [myaccount.google.com/apppasswords](https://myaccount.google.com/apppasswords).
3. In Relay, click **Add Gmail or Yahoo Account** → **Gmail**, enter your email and App Password, click **Test Connection**, and save.
   - Optional: switch to **OAuth2 (PKCE)** in the modal if you prefer using your own Google Desktop OAuth Client ID.

### Yahoo Mail
1. Open [Yahoo Account Security](https://login.yahoo.com/myaccount/security/app-password) and generate an App Password.
2. In Relay, choose **Yahoo Mail**, paste your App Password, test, and save.

All passwords and refresh tokens are stored in your OS keyring (Windows Credential Manager) — never in plaintext config files or SQLite.

## In-App Updates

Relay checks [GitHub Releases](https://github.com/soundtrackgeek/relay/releases/latest) for newer versions:
- **On startup** (configurable toggle, default `true`).
- **Every 30 minutes** (configurable in **Settings → Updates** with quick presets: `15m`, `30m`, `1h`, `3h`, `Off`).
- **Manually** at any time via the **Check for Update** button in the sidebar footer or **Settings → Updates**.

### Enabling One-Click Signed Auto-Updates

By default (before signing keys are configured), Relay checks the GitHub Releases API and shows a download link to the latest `.exe` installer. To enable silent cryptographic auto-install (`latest.json` + `.sig` via `tauri-plugin-updater`):

1. Generate a signing keypair:
   ```bash
   npx tauri signer generate -w ~/.tauri/relay.key
   ```
2. In your GitHub repository **Settings → Secrets and variables → Actions**:
   - Add **Secret** `TAURI_SIGNING_PRIVATE_KEY`: full contents of `~/.tauri/relay.key`.
   - Add **Secret** `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: password you set (if any).
   - Add **Variable** `TAURI_SIGNING_PUBLIC_KEY`: contents of `~/.tauri/relay.key.pub`.
3. Bump the version in `Cargo.toml`, `package.json`, and `src-tauri/tauri.conf.json`, then push to `master` — `.github/workflows/release.yml` automatically detects the unreleased version, adds `src-tauri/tauri.updater.conf.json`, signs the `.exe`, and publishes the GitHub Release with `latest.json` (manual `workflow_dispatch` is also supported).

## CLI Usage (`relay-cli`)

Add `--json` to any command for structured JSON output:

```bash
# Accounts
relay-cli accounts list
relay-cli accounts add --provider gmail --email you@gmail.com --password "xxxx xxxx xxxx xxxx"
relay-cli accounts test you@gmail.com

# Sync & browse
relay-cli sync
relay-cli summary --json
relay-cli messages list --folder inbox --unread --limit 10 --json
relay-cli messages search "invoice" --json
relay-cli messages search "invoice" --server         # Also search mail not downloaded yet
relay-cli messages read <message-id>
relay-cli messages thread <message-id>

# Organize, folders/labels, filter rules & draft
relay-cli folders create --account you@gmail.com --name "Finance/Receipts"
relay-cli folders rename --account you@gmail.com --from "Finance/Receipts" --to "Receipts"
relay-cli folders delete --account you@gmail.com --name "Receipts"
relay-cli rules create --name "Receipts" --from "billing@" --subject "receipt" --move-to "Receipts" --mark-read
relay-cli rules list --json
relay-cli rules run --dry-run
relay-cli messages mark <message-id> --read --star
relay-cli messages archive <message-id>
relay-cli messages delete <message-id>              # Move to Trash
relay-cli messages delete <message-id> --permanent  # Required for mail already in Trash
relay-cli drafts create --account you@gmail.com --to alice@example.com --subject "Hello" --body "Draft text"
relay-cli send --account you@gmail.com --to alice@example.com --subject "Hello" --body "Hi!" --dry-run

# Config
relay-cli config show
relay-cli config set update_check_interval_minutes 30
relay-cli config set mcp_allow_send false
```

## AI Agent Integration (`agy` CLI + MCP)

Relay exposes **23 MCP tools**, **4 resources + 2 URI templates**, and **3 prompts** over stdio (`relay-cli mcp`):

- **Tools**: `list_accounts`, `list_folders`, `create_folder`, `rename_folder`, `delete_folder`, `list_rules`, `create_rule`, `update_rule`, `delete_rule`, `run_rules`, `sync_mail`, `get_inbox_summary`, `list_messages`, `search_messages`, `read_message`, `read_thread`, `mark_message`, `archive_message`, `move_message`, `delete_message`, `list_drafts`, `create_draft`, `send_email`
- **Resources**: `relay://accounts`, `relay://inbox/unread`, `relay://stats`, `relay://rules`, `relay://message/{id}`, `relay://account/{id}/folders`
- **Prompts**: `daily_briefing`, `triage_inbox`, `draft_reply`

> **Safety defaults**: `mcp_allow_send` and `mcp_allow_delete` (permanent delete & `delete_folder`) are **off** by default. Agents can safely search, summarize, create folders/labels, manage/preview filter rules (auto-run on every sync), organize, move to Trash, and create drafts without sending emails unless you explicitly opt in via **Settings → AI & MCP** or `relay-cli config set mcp_allow_send true`.

> A delete without `permanent` only ever moves mail to Trash. If the message is already there, or the account has no known Trash folder, Relay refuses instead of deleting it permanently.

### Folders/Labels & Automated Rules
- **Folders / Labels**: Create real Gmail labels (including nested `Finance/Receipts`) and Yahoo Mail folders natively via IMAP using the `+` button next to an account in the sidebar, `relay-cli folders create`, or the `create_folder` MCP tool. Folder names containing spaces, `&`, or Unicode characters are automatically quoted and encoded via IMAP Modified UTF-7 (RFC 3501). System folders (`INBOX`, `Sent`, `Drafts`, `Trash`, `Spam`, etc.) cannot be renamed or deleted.
- **Filter Rules Engine**: Rules stored in SQLite run automatically on every IMAP sync for both Gmail and Yahoo Mail (reusing a single batched IMAP session per account to push moves, stars, reads, archives, and trash actions back, auto-creating missing destination folders). Manage and preview them in **Settings → Rules**, via `relay-cli rules`, or through MCP (`create_rule`, `list_rules`, `update_rule`, `delete_rule`, `run_rules` with `dry_run: true`).

### Register Relay in `agy` CLI

One command (or click **Register Relay MCP** in **Settings → AI & MCP**):

```bash
relay-cli setup-agy
```

Or register manually:

```bash
agy mcp add relay "C:\path\to\relay-cli.exe" mcp
```

Or add to `~/.gemini/config/mcp_config.json`:

```json
{
  "mcpServers": {
    "relay": {
      "command": "C:\\path\\to\\relay-cli.exe",
      "args": ["mcp"]
    }
  }
}
```

### Query Your Email with Gemini Ultra via `agy`

```bash
agy -p "Use Relay MCP to summarize my unread emails from today and list action items."
agy -p "Search my Relay inbox for recent invoices and summarize amounts and due dates."
relay-cli ask "Which unread emails need a reply?"
```

You can also open **Ask agy** for a multi-turn streaming chat drawer (persists conversation context across follow-ups, shows live tool-call activity and elapsed time, supports **Stop** cancellation and **New chat**, and refreshes your mailbox automatically after changes), or click **Summarize** / **Draft Reply** directly on any email (all AI output renders formatted GFM Markdown with clickable links opening in your browser).

> **Headless MCP permissions**: Relay's built-in **Ask agy** and `relay-cli ask` automatically pass a session-only `--settings` permission grant scoped strictly to `mcp(relay/*)` (keeping shell, file, and web tools restricted). If you run `agy -p` directly in a terminal, prefer `relay-cli ask` or add `"mcp(relay/*)"` under `permissions.allow` in `~/.gemini/antigravity-cli/settings.json`.

Relay's built-in **Ask agy**, **Summarize**, **Draft Reply**, and `relay-cli ask` default to **`gemini-helium`** (`--model gemini-helium`). You can switch Helium thinking levels (`gemini-helium-low`, `-medium`, `-high`, `-xhigh`), enter another model ID, or fall back to your `agy` CLI default in **Settings → AI & MCP** or via:

```bash
relay-cli config set agy_default_model gemini-helium
```

## Keyboard Shortcuts

- `/` — Focus search
- `j` / `k` — Next / previous message
- `c` — Compose new message
- `r` — Reply to selected message
- `e` — Archive selected message
- `s` — Toggle star

## Development

Prerequisites: Rust stable (MSVC toolchain on Windows), Node.js 22.22.2+, and WebView2 Runtime.

```bash
npm install
npm run build         # TypeScript check + Vite bundle
npm test              # Frontend tests (Vitest)
cargo test --workspace
cargo clippy --workspace --all-targets
npm run tauri:dev     # Run desktop app in dev mode
npm run tauri:build   # Prepare relay-cli sidecar + build Windows NSIS .exe
```

After pushing commits, run `cargo clean` to remove `target/` build artifacts (see [AGENTS.md](AGENTS.md)).

## License

MIT
