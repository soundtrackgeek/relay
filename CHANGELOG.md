# Changelog

All notable changes to Relay will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.1] - 2027-01-02

### Fixed
- Searching specifically inside Gmail's All Mail no longer drops server matches that are already cached in Inbox or another folder; cross-folder deduplication now only applies to global searches.

## [0.2.0] - 2027-01-01

### Added
- **Search covers the whole mailbox**: after showing matches from downloaded mail, Relay also searches the Gmail and Yahoo servers and adds matches as they arrive, including old mail and folders that were never synced. Each search downloads at most the newest 100 matches per folder and 400 per account, and the app says when there were more or when a server search was incomplete.
- `relay-cli messages search --server` and a `server` option on the `search_messages` MCP tool.
- Search results show which folder each message is in.

### Changed
- Search results in the app are sorted newest first, up to 500.
- Gmail All Mail copies of mail cached in another folder are hidden from search results and threads.

### Fixed
- Searching inside a custom folder searched every custom folder in the account.
- The Starred view and Starred filter were ignored while searching.
- `relay-cli messages search --folder` and the MCP `folder` argument ignored custom folder names.
- Archiving a message that is only in Gmail's All Mail no longer asks for an Archive folder, since it is already archived.

## [0.1.9] - 2026-12-27

### Fixed
- **Compose no longer switches sender on its own**: if the selected From account disappears from Relay while you are writing, it stays selected and Save Draft and Send are blocked until you choose another sender.
- Changing From now counts as an unsaved change when closing the compose window.

### Added
- Frontend regression tests for the compose window (`npm test`), also run in CI.

## [0.1.8] - 2026-12-26

### Fixed
- **Compose no longer loses text**: background syncs reset the compose window to its starting content. It now resets only when a different message is opened, asks before discarding unsaved changes, and restores Bcc when reopening a draft.
- **Actions on just-moved mail can no longer hit a different email**: Relay guessed the server UID after a move. It now treats the UID as unknown, looks it up by `Message-ID` when needed, and refuses the action if there is no single match.
- **"Move to Trash" never deletes permanently**: it is refused when no Trash folder is known or the message is already in Trash. This also closes a way around `mcp_allow_delete=false` for MCP agents and rules.
- **Archiving without an Archive folder** now reports an error instead of removing the message from Relay while leaving it on the server.
- **Mail deleted or moved in another client** is now removed from Relay on every sync of that folder, not just the first one.

### Changed
- Deleting a message that is already in Trash asks for confirmation in the app, and needs `--permanent` in `relay-cli` or `permanent: true` over MCP.

### Added
- Regression tests for sync, moves, archive, and delete, including sync tests against an in-process fake IMAP server.

## [0.1.7] - 2026-12-19

### Fixed
- Fixed a stale `refreshMessages` closure during on-demand custom folder sync that caused emails in newly selected folders (such as `News & Entertainment` or `Gaming & Deals`) to vanish or be replaced by messages from a previously viewed folder a few seconds after clicking.
- Added a monotonic request sequence guard in `refreshMessages`, deduplicated concurrent custom-folder sync triggers, and fixed the startup/Tauri-event `useEffect` so it runs once on mount instead of re-subscribing on every folder click or search keystroke.
- Reconciled leftover synthetic local UIDs against the server's authoritative UID list on initial folder sync (`retain_folder_uids`) so moving emails into unsynced folders never leaves phantom or duplicate entries behind.

## [0.1.6] - 2026-12-19

### Fixed
- **Quoted `UID COPY` mailbox names**: Worked around an `imap 2.4.1` bug where `UID COPY` omitted quotes around destination mailbox names, fixing `[CLIENTBUG] UID COPY Additional arguments found after last expected argument` errors when moving emails into folders with spaces (such as `News & Entertainment` or `Tech & AI`).
- **RFC 3501 Modified UTF-7 folder encoding/decoding**: Properly encodes literal `&` as `&-` and non-ASCII characters (such as `ø`, `æ`, `å`) when creating, renaming, and targeting folders/labels, and decodes wire names for display so Yahoo Mail and Gmail no longer create garbled folders like `Tech &,,0-AI`.
- **Self-healing batched rule execution**: Auto-creates missing destination folders on IMAP `TRYCREATE` / not-found errors, aborts chunk retries cleanly on fatal TLS/socket drops instead of hammering a closed connection, and prunes empty unencoded ghost custom folder rows locally during rule creation and full syncs.

## [0.1.5] - 2026-12-19

### Added
- Multi-turn **Ask agy** chat drawer with persistent conversation context (`--conversation`), live streaming tool-call progress and elapsed timer (`--output-format stream-json`), streaming Markdown output, **Stop** button to cancel running `agy` calls, **New chat** reset, persistent history across drawer hide/reopen, and automatic mailbox/folder/rules refresh after mutating MCP actions.

### Changed
- **Batched IMAP rule execution**: `run_rules` and sync-time rules now reuse a single IMAP session per account, create missing folders once, batch `UID COPY` / `UID STORE` in chunks of 50 UIDs (with per-UID fallback on error), and issue a single `EXPUNGE` per source folder.

### Fixed
- Eliminated 3-minute `run_rules` timeouts caused by opening sequential per-message IMAP sessions without socket timeouts; added 20s TCP connect and 45s read/write I/O timeouts in `imap_client`.
- Made `relay-cli mcp` handle network/IMAP tool calls concurrently (using cancel-safe `lines()` streaming) so slow `run_rules`/`sync_mail` calls no longer block fast local queries like `list_accounts`, `list_rules`, or `dry_run` previews.

## [0.1.4] - 2026-12-19

### Added
- Lightweight GFM Markdown viewer (`marked` + `DOMPurify`) with external browser link handling for **Summary (via agy)** and the **Ask agy** drawer.

### Changed
- Made AI summary cards scrollable (`max-height: 38vh`) and increased `summarize_message_with_agy` input cap from 6,000 to 24,000 characters so long newsletters summarize cleanly without mid-sentence truncation.

### Fixed
- Fixed **Ask agy** returning `(No response returned by agy)` when calling Relay MCP tools in headless mode: Relay now passes a session-scoped `--settings` permission allowlist for `mcp(relay/*)` (keeping shell, file, and web tools restricted), uses `--output-format json` with `--disable-slash-commands`, and surfaces `agy` status/error and `stderr` diagnostics instead of silent empty output.

## [0.1.3] - 2026-12-19

### Added
- **Native IMAP folder/label management**: `create_folder`, `rename_folder`, and `delete_folder` across `relay-core`, `relay-cli folders`, MCP tools (`delete_folder` guarded by `mcp_allow_delete`, system folders protected), Tauri commands, and inline `+` folder creation in the sidebar (auto-syncs newly selected custom folders).
- **Relay Rules Engine (automated email filters)**: SQLite-backed rules matching `from`, `to`, `subject`, `body`, `has_attachments`, and folder role (`all`/`any` match mode) with actions `move_to_folder` (auto-creating missing folders/labels on IMAP), `archive`, `mark_read`, `mark_starred`, and `move_to_trash`. Enabled rules run automatically on every sync for both Gmail and Yahoo Mail, plus retroactive preview/execution (`dry_run: true`).
- **Rules CLI, MCP & UI**: Added `relay-cli rules list|create|toggle|delete|run`, 8 new MCP tools (23 total) + `relay://rules` resource, and a new **Settings → Rules** tab with dry-run previews and one-click execution.

## [0.1.2] - 2026-12-19

### Changed
- Defaulted Relay's `agy` CLI integration (`Ask agy`, `Summarize`, `Draft Reply`, and `relay-cli ask`) to **Gemini Helium** (`--model gemini-helium`).
- Added Gemini Helium thinking-level quick-pick chips (`gemini-helium`, `-low`, `-medium`, `-high`, `-xhigh`, or `agy CLI default`) in **Settings → AI & MCP** and displayed the active model in the **Ask agy** drawer.

## [0.1.1] - 2026-12-19

### Changed
- Deduplicated workspace Rust dependencies (`reqwest 0.13`, `dirs 7`, `base64 0.23`, `sha2 0.11`) and trimmed `tokio` features to reduce compile time and binary size.
- Shared release Rust build cache on `master` (`shared-key: "relay-release"`) so releases inherit a warm cache instead of cold-recompiling every time, plus cached Tauri Windows NSIS tools and upgraded GitHub Actions to Node 24+ versions (`checkout@v7`, `setup-node@v7`, `cache@v6`).
- `release.yml` now auto-releases on pushes to `master` whenever the version in `package.json` has not yet been published (via a fast `check-version` job).

## [0.1.0] - 2026-12-19

### Added
- **Cargo workspace** with `relay-core`, `relay-cli`, and `src-tauri` (`relay`) sharing one storage, sync, IMAP/SMTP, and OS keyring layer using Windows-friendly `native-tls`.
- **Gmail & Yahoo Mail support** (plus custom IMAP/SMTP): preconfigured hosts/ports, App Password onboarding with direct links, optional Gmail OAuth2 (PKCE loopback flow), and secure storage in Windows Credential Manager (`keyring`).
- **Fast local SQLite cache** with WAL mode (`busy_timeout = 5000`), `FTS5` full-text search (with punctuation-safe query quoting and `LIKE` fallback), thread grouping, HTML-to-plain-text extraction, attachments metadata & on-demand download, and local drafts.
- **Tauri 2 + React 19 desktop app**: 3-pane UI with light/dark/system themes, unified inbox + per-account folders, instant debounced FTS5 search, sandboxed DOMPurify HTML viewer, compose/reply/forward modal, keyboard shortcuts (`j`/`k`, `/`, `c`, `r`, `e`, `s`), and background IMAP sync scheduler.
- **Standalone CLI (`relay-cli`)** with `--json` output covering accounts, sync, folders, messages, search, threads, drafts, send (`--dry-run`), summary, config, `ask`, `setup-agy`, and `mcp`.
- **Built-in MCP stdio server (`relay-cli mcp`)** implementing JSON-RPC 2.0 (`2024-11-05` & `2025-03-26`) with 15 tools, 3 resources + 2 URI templates, and 3 prompts, with safety guards (`mcp_allow_send` and `mcp_allow_delete` disabled by default).
- **Antigravity (`agy`) integration**: automatic `agy` detection, one-click MCP registration, copyable CLI/JSON snippets, in-app **Ask agy** drawer, message summarization, and AI reply drafting.
- **In-app updater**: checks GitHub Releases on startup (default `true`), every 30 minutes (configurable in **Settings → Updates**), and via manual **Check for Update** button; supports signed Tauri auto-install (`latest.json` + `.sig`) with clean GitHub Releases API fallback for unsigned dev builds.
- **GitHub Actions workflows**: `.github/workflows/ci.yml` (frontend build, `cargo test`, `clippy`) and `.github/workflows/release.yml` (tag/manual Windows NSIS `.exe` installer + standalone `relay-cli-windows-x64.exe` release publishing with `includeUpdaterJson: true` for signed `latest.json` updates).
- **Updater signing configuration**: embedded minisign public key in `src-tauri/tauri.conf.json` for verified in-app auto-updates.
- **Project workflow rule** in `AGENTS.md` requiring `cargo clean` after each `git push` to reclaim disk space.
