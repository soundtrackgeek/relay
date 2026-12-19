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
  UpdateStatus,
} from "../types/relay";
import { formatFullDate, providerColor } from "../utils/format";

export type SettingsTab = "accounts" | "general" | "updates" | "ai";

interface SettingsModalProps {
  initialTab: SettingsTab;
  settings: AppSettings;
  accounts: AccountWithStats[];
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

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  useEffect(() => {
    if (tab === "ai") {
      api
        .getAgyStatus()
        .then(setAgyStatus)
        .catch(() => setAgyStatus(null));
    }
  }, [tab]);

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
