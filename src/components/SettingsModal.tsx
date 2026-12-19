import { useEffect, useState } from "react";
import {
  CheckCircle2,
  Copy,
  Download,
  ExternalLink,
  RefreshCw,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../api/tauri";
import type {
  AccountWithStats,
  AgyStatus,
  AppInfo,
  AppSettings,
  EmailRule,
  Folder,
  RuleMatchMode,
  RunRulesReport,
  UpdateStatus,
} from "../types/relay";
import { formatFullDate, providerColor } from "../utils/format";

export type SettingsTab = "accounts" | "general" | "rules" | "updates" | "ai";

interface SettingsModalProps {
  initialTab: SettingsTab;
  settings: AppSettings;
  accounts: AccountWithStats[];
  folders: Folder[];
  updateStatus: UpdateStatus;
  appInfo: AppInfo | null;
  onClose: () => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onAddAccount: () => void;
  onAccountsChanged: () => void;
  onCheckUpdate: () => void;
  onInstallUpdate: () => void;
  onToast: (msg: string) => void;
}

const INTERVAL_PRESETS = [
  { label: "15m", value: 15 },
  { label: "30m", value: 30 },
  { label: "1h", value: 60 },
  { label: "3h", value: 180 },
  { label: "Off", value: 0 },
];

const AGY_MODEL_PRESETS: { label: string; value: string | null }[] = [
  { label: "Helium (default)", value: "gemini-helium" },
  { label: "Helium Low", value: "gemini-helium-low" },
  { label: "Helium Medium", value: "gemini-helium-medium" },
  { label: "Helium High", value: "gemini-helium-high" },
  { label: "Helium Extra", value: "gemini-helium-xhigh" },
  { label: "agy CLI default", value: null },
];

export function SettingsModal({
  initialTab,
  settings,
  accounts,
  folders,
  updateStatus,
  appInfo,
  onClose,
  onSaveSettings,
  onAddAccount,
  onAccountsChanged,
  onCheckUpdate,
  onInstallUpdate,
  onToast,
}: SettingsModalProps) {
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [agyStatus, setAgyStatus] = useState<AgyStatus | null>(null);
  const [agyBusy, setAgyBusy] = useState(false);
  const [testingId, setTestingId] = useState<string | null>(null);

  const [rules, setRules] = useState<EmailRule[]>([]);
  const [ruleBusy, setRuleBusy] = useState(false);
  const [ruleReport, setRuleReport] = useState<RunRulesReport | null>(null);
  const [ruleName, setRuleName] = useState("");
  const [ruleAccount, setRuleAccount] = useState("");
  const [ruleMatchMode, setRuleMatchMode] = useState<RuleMatchMode>("all");
  const [ruleFrom, setRuleFrom] = useState("");
  const [ruleSubject, setRuleSubject] = useState("");
  const [ruleBody, setRuleBody] = useState("");
  const [ruleHasAttach, setRuleHasAttach] = useState(false);
  const [ruleMoveTo, setRuleMoveTo] = useState("");
  const [ruleMarkRead, setRuleMarkRead] = useState(false);
  const [ruleMarkStar, setRuleMarkStar] = useState(false);
  const [ruleArchive, setRuleArchive] = useState(false);
  const [ruleTrash, setRuleTrash] = useState(false);

  const loadRules = () => {
    api
      .listRules()
      .then(setRules)
      .catch(() => setRules([]));
  };

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  useEffect(() => {
    if (tab === "ai") {
      api
        .getAgyStatus()
        .then(setAgyStatus)
        .catch(() => setAgyStatus(null));
    } else if (tab === "rules") {
      loadRules();
    }
  }, [tab]);

  const handleCreateRule = async () => {
    setRuleBusy(true);
    setRuleReport(null);
    try {
      await api.createRule({
        name: ruleName.trim(),
        account_id: ruleAccount || null,
        match_mode: ruleMatchMode,
        conditions: {
          from_contains: ruleFrom.trim() || null,
          subject_contains: ruleSubject.trim() || null,
          body_contains: ruleBody.trim() || null,
          has_attachments: ruleHasAttach ? true : null,
        },
        actions: {
          move_to_folder: !ruleArchive && !ruleTrash ? ruleMoveTo.trim() || null : null,
          archive: ruleArchive && !ruleTrash,
          mark_read: ruleMarkRead,
          mark_starred: ruleMarkStar,
          move_to_trash: ruleTrash,
        },
      });
      setRuleName("");
      setRuleFrom("");
      setRuleSubject("");
      setRuleBody("");
      setRuleHasAttach(false);
      setRuleMoveTo("");
      setRuleMarkRead(false);
      setRuleMarkStar(false);
      setRuleArchive(false);
      setRuleTrash(false);
      loadRules();
      onToast("Filter rule created");
    } catch (e) {
      onToast(String(e));
    } finally {
      setRuleBusy(false);
    }
  };

  const handleToggleRule = async (rule: EmailRule) => {
    try {
      await api.updateRule(rule.id, { enabled: !rule.enabled });
      loadRules();
    } catch (e) {
      onToast(String(e));
    }
  };

  const handleDeleteRule = async (ruleId: string) => {
    try {
      await api.deleteRule(ruleId);
      loadRules();
      onToast("Rule deleted");
    } catch (e) {
      onToast(String(e));
    }
  };

  const handleRunRules = async (dryRun: boolean, ruleId?: string) => {
    setRuleBusy(true);
    try {
      const report = await api.runRules({ ruleId, dryRun, limit: 200 });
      setRuleReport(report);
      if (!dryRun && report.applied_count > 0) {
        onAccountsChanged();
      }
      onToast(
        dryRun
          ? `Preview: ${report.matches.length} match(es) across ${report.messages_scanned} emails`
          : `Applied ${report.applied_count} rule action(s)`,
      );
    } catch (e) {
      onToast(String(e));
    } finally {
      setRuleBusy(false);
    }
  };

  const uniqueFolderNames = Array.from(
    new Set(folders.map((f) => f.display_name).filter(Boolean)),
  );

  const handlePersist = async (next: AppSettings) => {
    setDraft(next);
    setSaving(true);
    try {
      await onSaveSettings(next);
    } finally {
      setSaving(false);
    }
  };

  const handleTestAccount = async (id: string) => {
    setTestingId(id);
    try {
      const count = await api.testAccountConnection(id);
      onToast(`Connection OK (${count} folders)`);
    } catch (e) {
      onToast(`Connection failed: ${e}`);
    } finally {
      setTestingId(null);
    }
  };

  const handleRemoveAccount = async (id: string, email: string) => {
    try {
      await api.removeAccount(id);
      onAccountsChanged();
      onToast(`Removed ${email}`);
    } catch (e) {
      onToast(`Failed to remove account: ${e}`);
    }
  };

  const handleRegisterAgy = async () => {
    setAgyBusy(true);
    try {
      const out = await api.registerAgyMcp();
      onToast(out || "Registered Relay MCP in agy");
      const refreshed = await api.getAgyStatus();
      setAgyStatus(refreshed);
    } catch (e) {
      onToast(String(e));
    } finally {
      setAgyBusy(false);
    }
  };

  const copyText = (text: string, label: string) => {
    navigator.clipboard
      .writeText(text)
      .then(() => onToast(`Copied ${label}`))
      .catch(() => onToast("Copy failed"));
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal modal-wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2 className="modal-title">Settings</h2>
          <button className="icon-btn" onClick={onClose} aria-label="Close">
            <X size={16} />
          </button>
        </div>

        <div className="tabs">
          {(
            [
              ["accounts", "Accounts"],
              ["general", "General & Sync"],
              ["rules", "Rules"],
              ["updates", "Updates"],
              ["ai", "AI & MCP (agy)"],
            ] as [SettingsTab, string][]
          ).map(([id, label]) => (
            <button
              key={id}
              className={`tab ${tab === id ? "active" : ""}`}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="modal-body">
          {tab === "accounts" && (
            <>
              {accounts.length === 0 ? (
                <div className="callout">No accounts connected yet.</div>
              ) : (
                accounts.map((acc) => (
                  <div key={acc.id} className="setting-row">
                    <div style={{ minWidth: 0 }}>
                      <div
                        className="setting-label"
                        style={{ display: "flex", alignItems: "center", gap: 7 }}
                      >
                        <span
                          className="provider-dot"
                          style={{ background: providerColor(acc.provider) }}
                        />
                        {acc.display_name} ({acc.email})
                      </div>
                      <div className="setting-desc">
                        {acc.provider} · {acc.total_messages} messages ·{" "}
                        {acc.last_synced_at
                          ? `Last sync ${formatFullDate(acc.last_synced_at)}`
                          : "Never synced"}
                      </div>
                      {acc.last_sync_error && (
                        <div
                          className="setting-desc"
                          style={{ color: "var(--danger)" }}
                        >
                          Error: {acc.last_sync_error}
                        </div>
                      )}
                    </div>
                    <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                      <button
                        className="btn btn-sm"
                        disabled={testingId === acc.id}
                        onClick={() => handleTestAccount(acc.id)}
                      >
                        {testingId === acc.id ? "Testing…" : "Test"}
                      </button>
                      <button
                        className="btn btn-sm btn-danger"
                        onClick={() => handleRemoveAccount(acc.id, acc.email)}
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>
                ))
              )}
              <div>
                <button className="btn btn-primary" onClick={onAddAccount}>
                  + Add Account
                </button>
              </div>
            </>
          )}

          {tab === "general" && (
            <>
              <div className="setting-row">
                <div>
                  <div className="setting-label">Theme</div>
                  <div className="setting-desc">
                    Choose Light, Dark, or follow your OS theme.
                  </div>
                </div>
                <select
                  className="select"
                  style={{ width: 140 }}
                  value={draft.theme}
                  onChange={(e) =>
                    handlePersist({
                      ...draft,
                      theme: e.target.value as AppSettings["theme"],
                    })
                  }
                >
                  <option value="system">System</option>
                  <option value="light">Light</option>
                  <option value="dark">Dark</option>
                </select>
              </div>

              <div className="setting-row">
                <div>
                  <div className="setting-label">Background Sync Interval (minutes)</div>
                  <div className="setting-desc">
                    Automatically poll Gmail &amp; Yahoo IMAP. Set 0 to disable.
                  </div>
                </div>
                <input
                  className="input"
                  type="number"
                  min={0}
                  max={1440}
                  style={{ width: 100 }}
                  value={draft.sync_interval_minutes}
                  onChange={(e) =>
                    handlePersist({
                      ...draft,
                      sync_interval_minutes: Math.max(0, Number(e.target.value) || 0),
                    })
                  }
                />
              </div>

              <div className="setting-row">
                <div>
                  <div className="setting-label">Initial Sync Limit (per folder)</div>
                  <div className="setting-desc">
                    Maximum messages downloaded on first sync of each folder to keep Relay lightweight.
                  </div>
                </div>
                <input
                  className="input"
                  type="number"
                  min={10}
                  max={5000}
                  style={{ width: 100 }}
                  value={draft.initial_sync_limit}
                  onChange={(e) =>
                    handlePersist({
                      ...draft,
                      initial_sync_limit: Math.max(10, Number(e.target.value) || 100),
                    })
                  }
                />
              </div>

              {appInfo && (
                <div className="callout">
                  <strong>Local data directory:</strong> {appInfo.data_dir}
                </div>
              )}
            </>
          )}

          {tab === "rules" && (
            <>
              <div className="callout callout-info" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
                <div>
                  <strong>Automated Email Filters</strong>
                  <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 2 }}>
                    Rules run automatically on every sync for Gmail &amp; Yahoo Mail and push moves, stars, reads, and archives back via IMAP. Destination folders are auto-created if missing.
                  </div>
                </div>
                <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                  <button
                    className="btn btn-sm"
                    disabled={ruleBusy || rules.length === 0}
                    onClick={() => handleRunRules(true)}
                  >
                    Preview All
                  </button>
                  <button
                    className="btn btn-primary btn-sm"
                    disabled={ruleBusy || rules.length === 0}
                    onClick={() => handleRunRules(false)}
                  >
                    Run All Now
                  </button>
                </div>
              </div>

              {ruleReport && (
                <div className="callout">
                  <strong>
                    {ruleReport.dry_run ? "Dry-Run Preview:" : "Execution Report:"}
                  </strong>{" "}
                  Scanned {ruleReport.messages_scanned} messages across{" "}
                  {ruleReport.rules_evaluated} rule(s) — {ruleReport.matches.length} match(es)
                  {!ruleReport.dry_run && `, ${ruleReport.applied_count} applied`}
                  {ruleReport.error_count > 0 && `, ${ruleReport.error_count} error(s)`}.
                  {ruleReport.matches.length > 0 && (
                    <ul style={{ margin: "6px 0 0", paddingLeft: 18 }}>
                      {ruleReport.matches.slice(0, 6).map((m, idx) => (
                        <li key={`${m.rule_id}-${m.message_id}-${idx}`}>
                          <strong>[{m.rule_name}]</strong> {m.subject || "(No subject)"} —{" "}
                          {m.actions_planned.join(", ")}
                          {m.error && (
                            <span style={{ color: "var(--danger)" }}> ({m.error})</span>
                          )}
                        </li>
                      ))}
                      {ruleReport.matches.length > 6 && (
                        <li>…and {ruleReport.matches.length - 6} more</li>
                      )}
                    </ul>
                  )}
                </div>
              )}

              {rules.length === 0 ? (
                <div className="callout">No filter rules yet. Create one below or ask <code>agy</code> to set one up!</div>
              ) : (
                rules.map((r) => {
                  const conds: string[] = [];
                  if (r.conditions.from_contains) conds.push(`from:${r.conditions.from_contains}`);
                  if (r.conditions.to_contains) conds.push(`to:${r.conditions.to_contains}`);
                  if (r.conditions.subject_contains) conds.push(`subject:${r.conditions.subject_contains}`);
                  if (r.conditions.body_contains) conds.push(`body:${r.conditions.body_contains}`);
                  if (r.conditions.has_attachments != null) conds.push(`attachments:${r.conditions.has_attachments}`);
                  const acts: string[] = [];
                  if (r.actions.mark_read) acts.push("mark read");
                  if (r.actions.mark_starred) acts.push("star");
                  if (r.actions.move_to_folder) acts.push(`move → ${r.actions.move_to_folder}`);
                  else if (r.actions.archive) acts.push("archive");
                  else if (r.actions.move_to_trash) acts.push("trash");

                  return (
                    <div key={r.id} className="setting-row">
                      <div style={{ display: "flex", alignItems: "flex-start", gap: 10, minWidth: 0 }}>
                        <input
                          type="checkbox"
                          checked={r.enabled}
                          onChange={() => handleToggleRule(r)}
                          style={{ marginTop: 3 }}
                        />
                        <div style={{ minWidth: 0 }}>
                          <div className="setting-label">
                            {r.name}{" "}
                            <span style={{ fontWeight: 400, fontSize: 11.5, color: "var(--text-subtle)" }}>
                              ({r.match_mode.toUpperCase()})
                            </span>
                          </div>
                          <div className="setting-desc">
                            If {conds.join(r.match_mode === "all" ? " AND " : " OR ")} → {acts.join(", ")}
                          </div>
                        </div>
                      </div>
                      <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                        <button
                          className="btn btn-sm"
                          disabled={ruleBusy}
                          onClick={() => handleRunRules(true, r.id)}
                        >
                          Preview
                        </button>
                        <button
                          className="btn btn-sm"
                          disabled={ruleBusy}
                          onClick={() => handleRunRules(false, r.id)}
                        >
                          Run
                        </button>
                        <button
                          className="btn btn-sm btn-danger"
                          onClick={() => handleDeleteRule(r.id)}
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    </div>
                  );
                })
              )}

              <div className="callout" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ fontWeight: 650 }}>New Filter Rule</div>
                <div className="grid-2">
                  <div className="field">
                    <label>Rule Name</label>
                    <input
                      className="input"
                      placeholder="e.g. Move Receipts"
                      value={ruleName}
                      onChange={(e) => setRuleName(e.target.value)}
                    />
                  </div>
                  <div className="field">
                    <label>Account Scope</label>
                    <select
                      className="select"
                      value={ruleAccount}
                      onChange={(e) => setRuleAccount(e.target.value)}
                    >
                      <option value="">All accounts</option>
                      {accounts.map((a) => (
                        <option key={a.id} value={a.id}>
                          {a.display_name} ({a.email})
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="grid-2">
                  <div className="field">
                    <label>From contains</label>
                    <input
                      className="input"
                      placeholder="e.g. billing@"
                      value={ruleFrom}
                      onChange={(e) => setRuleFrom(e.target.value)}
                    />
                  </div>
                  <div className="field">
                    <label>Subject contains</label>
                    <input
                      className="input"
                      placeholder="e.g. receipt"
                      value={ruleSubject}
                      onChange={(e) => setRuleSubject(e.target.value)}
                    />
                  </div>
                </div>

                <div className="grid-2">
                  <div className="field">
                    <label>Body contains</label>
                    <input
                      className="input"
                      placeholder="optional keyword"
                      value={ruleBody}
                      onChange={(e) => setRuleBody(e.target.value)}
                    />
                  </div>
                  <div className="field">
                    <label>Match Mode</label>
                    <div className="filter-chips" style={{ marginTop: 4 }}>
                      <button
                        className={`chip ${ruleMatchMode === "all" ? "active" : ""}`}
                        onClick={() => setRuleMatchMode("all")}
                      >
                        Match ALL
                      </button>
                      <button
                        className={`chip ${ruleMatchMode === "any" ? "active" : ""}`}
                        onClick={() => setRuleMatchMode("any")}
                      >
                        Match ANY
                      </button>
                      <label style={{ display: "inline-flex", alignItems: "center", gap: 4, fontSize: 12, marginLeft: 8 }}>
                        <input
                          type="checkbox"
                          checked={ruleHasAttach}
                          onChange={(e) => setRuleHasAttach(e.target.checked)}
                        />
                        Has attachment
                      </label>
                    </div>
                  </div>
                </div>

                <div className="field">
                  <label>Move to folder / label (auto-creates if new)</label>
                  <input
                    className="input"
                    list="relay-folder-list"
                    placeholder="e.g. Receipts or Finance/Invoices"
                    value={ruleMoveTo}
                    disabled={ruleArchive || ruleTrash}
                    onChange={(e) => setRuleMoveTo(e.target.value)}
                  />
                  <datalist id="relay-folder-list">
                    {uniqueFolderNames.map((n) => (
                      <option key={n} value={n} />
                    ))}
                  </datalist>
                </div>

                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
                  <div style={{ display: "flex", gap: 12, fontSize: 12, flexWrap: "wrap" }}>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                      <input type="checkbox" checked={ruleMarkRead} onChange={(e) => setRuleMarkRead(e.target.checked)} />
                      Mark read
                    </label>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                      <input type="checkbox" checked={ruleMarkStar} onChange={(e) => setRuleMarkStar(e.target.checked)} />
                      Star
                    </label>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                      <input
                        type="checkbox"
                        checked={ruleArchive}
                        onChange={(e) => {
                          setRuleArchive(e.target.checked);
                          if (e.target.checked) setRuleTrash(false);
                        }}
                      />
                      Archive
                    </label>
                    <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                      <input
                        type="checkbox"
                        checked={ruleTrash}
                        onChange={(e) => {
                          setRuleTrash(e.target.checked);
                          if (e.target.checked) setRuleArchive(false);
                        }}
                      />
                      Move to Trash
                    </label>
                  </div>
                  <button
                    className="btn btn-primary btn-sm"
                    disabled={ruleBusy || !ruleName.trim()}
                    onClick={handleCreateRule}
                  >
                    + Add Rule
                  </button>
                </div>
              </div>
            </>
          )}

          {tab === "updates" && (
            <>
              <div className="callout callout-info" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
                <div>
                  <div style={{ fontWeight: 650 }}>
                    Relay v{updateStatus.current_version}
                  </div>
                  <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 2 }}>
                    {updateStatus.message || "Ready to check GitHub Releases."}
                  </div>
                  {updateStatus.last_checked_at && (
                    <div style={{ fontSize: 11, color: "var(--text-subtle)", marginTop: 2 }}>
                      Last checked: {formatFullDate(updateStatus.last_checked_at)}
                    </div>
                  )}
                  {updateStatus.error && (
                    <div style={{ fontSize: 12, color: "var(--danger)", marginTop: 4 }}>
                      {updateStatus.error}
                    </div>
                  )}
                </div>
                <div style={{ display: "flex", gap: 8, flexShrink: 0 }}>
                  <button
                    className="btn"
                    onClick={onCheckUpdate}
                    disabled={updateStatus.state === "checking"}
                  >
                    <RefreshCw
                      size={14}
                      className={
                        updateStatus.state === "checking" ? "spin" : undefined
                      }
                    />
                    {updateStatus.state === "checking"
                      ? "Checking…"
                      : "Check for Update"}
                  </button>
                  {updateStatus.state === "available" &&
                    (updateStatus.can_auto_install ? (
                      <button className="btn btn-primary" onClick={onInstallUpdate}>
                        <Download size={14} /> Install &amp; Restart
                      </button>
                    ) : (
                      updateStatus.download_url && (
                        <button
                          className="btn btn-primary"
                          onClick={() => api.openExternal(updateStatus.download_url!)}
                        >
                          <ExternalLink size={14} /> Download
                        </button>
                      )
                    ))}
                </div>
              </div>

              {(updateStatus.state === "downloading" ||
                updateStatus.state === "installing") && (
                <div className="progress-track" style={{ width: "100%" }}>
                  <div
                    className="progress-fill"
                    style={{ width: `${updateStatus.progress_percent ?? 10}%` }}
                  />
                </div>
              )}

              <div className="setting-row">
                <div>
                  <div className="setting-label">Check for updates on startup</div>
                  <div className="setting-desc">
                    Automatically check GitHub Releases shortly after launching Relay.
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={draft.update_check_on_startup}
                  onChange={(e) =>
                    handlePersist({
                      ...draft,
                      update_check_on_startup: e.target.checked,
                    })
                  }
                />
              </div>

              <div className="setting-row" style={{ alignItems: "flex-start" }}>
                <div>
                  <div className="setting-label">Auto-check interval (minutes)</div>
                  <div className="setting-desc">
                    Default is 30 minutes. Set to 0 to only check manually or on startup.
                  </div>
                  <div className="filter-chips" style={{ marginTop: 8 }}>
                    {INTERVAL_PRESETS.map((p) => (
                      <button
                        key={p.value}
                        className={`chip ${draft.update_check_interval_minutes === p.value ? "active" : ""}`}
                        onClick={() =>
                          handlePersist({
                            ...draft,
                            update_check_interval_minutes: p.value,
                          })
                        }
                      >
                        {p.label}
                      </button>
                    ))}
                  </div>
                </div>
                <input
                  className="input"
                  type="number"
                  min={0}
                  max={10080}
                  style={{ width: 100 }}
                  value={draft.update_check_interval_minutes}
                  onChange={(e) =>
                    handlePersist({
                      ...draft,
                      update_check_interval_minutes: Math.max(
                        0,
                        Number(e.target.value) || 0,
                      ),
                    })
                  }
                />
              </div>

              <div className="callout">
                {appInfo?.signing_configured ? (
                  <>
                    <strong>Signed in-app updates enabled.</strong> Relay downloads the verified
                    Windows installer from GitHub Releases and restarts automatically.
                  </>
                ) : (
                  <>
                    <strong>Release check mode (unsigned dev build).</strong> Relay checks
                    GitHub Releases and links to the latest <code>.exe</code> installer.
                    To enable one-click silent auto-install, build releases with{" "}
                    <code>TAURI_SIGNING_PRIVATE_KEY</code> and{" "}
                    <code>TAURI_SIGNING_PUBLIC_KEY</code>.
                  </>
                )}
              </div>
            </>
          )}

          {tab === "ai" && (
            <>
              <div className="callout callout-info">
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
                  <div>
                    <div style={{ fontWeight: 650, display: "flex", alignItems: "center", gap: 6 }}>
                      <Terminal size={14} /> Antigravity CLI (<code>agy</code>)
                    </div>
                    <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 3 }}>
                      {agyStatus
                        ? agyStatus.installed
                          ? `Detected ${agyStatus.agy_version || "agy"} at ${agyStatus.agy_path}`
                          : "agy CLI not found on PATH."
                        : "Checking agy status…"}
                    </div>
                    {agyStatus?.mcp_registered && (
                      <div
                        style={{
                          fontSize: 12,
                          color: "var(--success)",
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 4,
                          marginTop: 4,
                        }}
                      >
                        <CheckCircle2 size={13} /> Relay MCP server registered in agy
                      </div>
                    )}
                  </div>
                  <button
                    className="btn btn-primary btn-sm"
                    disabled={agyBusy || !agyStatus?.installed || !agyStatus?.relay_cli_path}
                    onClick={handleRegisterAgy}
                  >
                    {agyBusy
                      ? "Registering…"
                      : agyStatus?.mcp_registered
                        ? "Re-register MCP"
                        : "Register Relay MCP"}
                  </button>
                </div>
              </div>

              {agyStatus && (
                <>
                  <div className="field">
                    <div style={{ display: "flex", justifyContent: "space-between" }}>
                      <label>CLI Registration Command</label>
                      <button
                        className="icon-btn"
                        style={{ padding: "2px 6px" }}
                        onClick={() => copyText(agyStatus.mcp_add_command, "command")}
                      >
                        <Copy size={12} /> Copy
                      </button>
                    </div>
                    <pre className="code-box">{agyStatus.mcp_add_command}</pre>
                  </div>

                  <div className="field">
                    <div style={{ display: "flex", justifyContent: "space-between" }}>
                      <label>~/.gemini/config/mcp_config.json snippet</label>
                      <button
                        className="icon-btn"
                        style={{ padding: "2px 6px" }}
                        onClick={() => copyText(agyStatus.mcp_config_snippet, "JSON snippet")}
                      >
                        <Copy size={12} /> Copy
                      </button>
                    </div>
                    <pre className="code-box">{agyStatus.mcp_config_snippet}</pre>
                  </div>
                </>
              )}

              <div className="field">
                <label>Default agy model</label>
                <div className="filter-chips" style={{ flexWrap: "wrap", marginBottom: 4 }}>
                  {AGY_MODEL_PRESETS.map((p) => (
                    <button
                      key={p.label}
                      className={`chip ${(draft.agy_default_model ?? null) === p.value ? "active" : ""}`}
                      onClick={() =>
                        handlePersist({
                          ...draft,
                          agy_default_model: p.value,
                        })
                      }
                    >
                      {p.label}
                    </button>
                  ))}
                </div>
                <input
                  className="input"
                  placeholder="e.g. gemini-helium (leave blank for agy CLI default)"
                  value={draft.agy_default_model ?? ""}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      agy_default_model: e.target.value.trim() || null,
                    })
                  }
                  onBlur={() => handlePersist(draft)}
                />
              </div>

              <div className="setting-row">
                <div>
                  <div className="setting-label">Allow MCP agents to send emails</div>
                  <div className="setting-desc">
                    Default off for safety. Agents can always create drafts when disabled.
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={draft.mcp_allow_send}
                  onChange={(e) =>
                    handlePersist({ ...draft, mcp_allow_send: e.target.checked })
                  }
                />
              </div>

              <div className="setting-row">
                <div>
                  <div className="setting-label">Allow MCP agents to permanently delete emails</div>
                  <div className="setting-desc">
                    Default off for safety. Moving emails to Trash remains allowed.
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={draft.mcp_allow_delete}
                  onChange={(e) =>
                    handlePersist({ ...draft, mcp_allow_delete: e.target.checked })
                  }
                />
              </div>
            </>
          )}
        </div>

        <div className="modal-footer">
          <span style={{ fontSize: 11.5, color: "var(--text-subtle)" }}>
            {saving ? "Saving…" : "Changes save automatically"}
          </span>
          <button className="btn btn-primary" onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
