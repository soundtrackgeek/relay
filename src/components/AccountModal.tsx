import { useState } from "react";
import { CheckCircle2, ExternalLink, X } from "lucide-react";
import { api } from "../api/tauri";
import type { AuthMethod, NewAccountInput, ProviderKind } from "../types/relay";

interface AccountModalProps {
  initialProvider?: ProviderKind;
  onClose: () => void;
  onAdded: () => void;
}

const HELP_URLS: Record<ProviderKind, string> = {
  gmail: "https://myaccount.google.com/apppasswords",
  yahoo: "https://login.yahoo.com/myaccount/security/app-password",
  custom: "",
};

export function AccountModal({
  initialProvider = "gmail",
  onClose,
  onAdded,
}: AccountModalProps) {
  const [provider, setProvider] = useState<ProviderKind>(initialProvider);
  const [authMethod, setAuthMethod] = useState<AuthMethod>("app_password");
  const [email, setEmail] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [oauthClientId, setOauthClientId] = useState("");
  const [oauthClientSecret, setOauthClientSecret] = useState("");
  const [oauthRefreshToken, setOauthRefreshToken] = useState("");

  const [imapHost, setImapHost] = useState("");
  const [imapPort, setImapPort] = useState("993");
  const [smtpHost, setSmtpHost] = useState("");
  const [smtpPort, setSmtpPort] = useState("465");

  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [oauthBusy, setOauthBusy] = useState(false);
  const [testOk, setTestOk] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const buildInput = (): NewAccountInput => ({
    email: email.trim(),
    display_name: displayName.trim() || undefined,
    provider,
    auth_method: provider === "gmail" ? authMethod : "app_password",
    password: authMethod === "app_password" ? password : undefined,
    oauth_client_id:
      provider === "gmail" && authMethod === "oauth2"
        ? oauthClientId.trim()
        : undefined,
    oauth_client_secret:
      provider === "gmail" && authMethod === "oauth2"
        ? oauthClientSecret.trim() || undefined
        : undefined,
    oauth_refresh_token:
      provider === "gmail" && authMethod === "oauth2"
        ? oauthRefreshToken.trim()
        : undefined,
    imap_host: provider === "custom" ? imapHost.trim() : undefined,
    imap_port: provider === "custom" ? Number(imapPort) || 993 : undefined,
    smtp_host: provider === "custom" ? smtpHost.trim() : undefined,
    smtp_port: provider === "custom" ? Number(smtpPort) || 465 : undefined,
    smtp_use_ssl:
      provider === "custom" ? (Number(smtpPort) || 465) === 465 : undefined,
  });

  const handleOAuth = async () => {
    if (!oauthClientId.trim()) {
      setError("Enter your Google Desktop OAuth Client ID first.");
      return;
    }
    setOauthBusy(true);
    setError(null);
    try {
      const token = await api.startGmailOAuth(
        oauthClientId.trim(),
        oauthClientSecret.trim() || undefined,
        email.trim() || undefined,
      );
      if (token) {
        setOauthRefreshToken(token);
        setTestOk("Google OAuth2 authorized! You can now test or save.");
      } else {
        setError(
          "Google did not return a refresh token. Ensure access_type=offline and revoke previous access if retrying.",
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setOauthBusy(false);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    setTestOk(null);
    setError(null);
    try {
      const count = await api.testAccountInput(buildInput());
      setTestOk(`Connected successfully! Discovered ${count} folders.`);
    } catch (e) {
      setError(String(e));
    } finally {
      setTesting(false);
    }
  };

  const handleSave = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.addAccount(buildInput());
      onAdded();
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2 className="modal-title">Add Email Account</h2>
          <button className="icon-btn" onClick={onClose} aria-label="Close">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div className="provider-cards">
            {(["gmail", "yahoo", "custom"] as ProviderKind[]).map((p) => (
              <button
                key={p}
                className={`provider-card ${provider === p ? "selected" : ""}`}
                onClick={() => {
                  setProvider(p);
                  if (p !== "gmail") setAuthMethod("app_password");
                  setTestOk(null);
                  setError(null);
                }}
              >
                <span
                  className="provider-dot"
                  style={{
                    width: 12,
                    height: 12,
                    background:
                      p === "gmail"
                        ? "#ea4335"
                        : p === "yahoo"
                          ? "#7e22ce"
                          : "#6366f1",
                  }}
                />
                <span>
                  {p === "gmail"
                    ? "Gmail"
                    : p === "yahoo"
                      ? "Yahoo Mail"
                      : "Custom IMAP"}
                </span>
              </button>
            ))}
          </div>

          {provider === "gmail" && (
            <div className="callout callout-info">
              <strong>Gmail Setup (App Password recommended):</strong>
              <ol style={{ margin: "6px 0 4px", paddingLeft: 18 }}>
                <li>Turn on 2-Step Verification on your Google Account.</li>
                <li>Generate a 16-character App Password for &ldquo;Relay&rdquo;.</li>
                <li>Paste it below — stored securely in Windows Credential Manager.</li>
              </ol>
              <button
                style={{
                  color: "var(--accent)",
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 4,
                  fontWeight: 600,
                  padding: 0,
                }}
                onClick={() => api.openExternal(HELP_URLS.gmail)}
              >
                Open Google App Passwords <ExternalLink size={12} />
              </button>
            </div>
          )}

          {provider === "yahoo" && (
            <div className="callout callout-info">
              <strong>Yahoo Mail Setup:</strong>
              <ol style={{ margin: "6px 0 4px", paddingLeft: 18 }}>
                <li>Open Yahoo Account Security settings.</li>
                <li>Select &ldquo;Generate app password&rdquo; for &ldquo;Relay&rdquo;.</li>
                <li>Paste the generated password below (stored in OS keyring).</li>
              </ol>
              <button
                style={{
                  color: "var(--accent)",
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 4,
                  fontWeight: 600,
                  padding: 0,
                }}
                onClick={() => api.openExternal(HELP_URLS.yahoo)}
              >
                Open Yahoo App Passwords <ExternalLink size={12} />
              </button>
            </div>
          )}

          {provider === "gmail" && (
            <div className="filter-chips">
              <button
                className={`chip ${authMethod === "app_password" ? "active" : ""}`}
                onClick={() => setAuthMethod("app_password")}
              >
                App Password
              </button>
              <button
                className={`chip ${authMethod === "oauth2" ? "active" : ""}`}
                onClick={() => setAuthMethod("oauth2")}
              >
                OAuth2 (PKCE)
              </button>
            </div>
          )}

          {error && <div className="callout callout-error">{error}</div>}
          {testOk && (
            <div
              className="callout callout-success"
              style={{ display: "flex", alignItems: "center", gap: 6 }}
            >
              <CheckCircle2 size={14} /> {testOk}
            </div>
          )}

          <div className="grid-2">
            <div className="field">
              <label>Email Address</label>
              <input
                className="input"
                type="email"
                placeholder={
                  provider === "yahoo" ? "you@yahoo.com" : "you@gmail.com"
                }
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            </div>
            <div className="field">
              <label>Display Name (optional)</label>
              <input
                className="input"
                placeholder="Personal"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
              />
            </div>
          </div>

          {authMethod === "app_password" ? (
            <div className="field">
              <label>
                {provider === "custom" ? "Password" : "App Password (spaces allowed)"}
              </label>
              <input
                className="input"
                type="password"
                placeholder="xxxx xxxx xxxx xxxx"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            </div>
          ) : (
            <>
              <div className="grid-2">
                <div className="field">
                  <label>Google OAuth Client ID</label>
                  <input
                    className="input"
                    placeholder="xxxx.apps.googleusercontent.com"
                    value={oauthClientId}
                    onChange={(e) => setOauthClientId(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label>Client Secret (optional)</label>
                  <input
                    className="input"
                    type="password"
                    value={oauthClientSecret}
                    onChange={(e) => setOauthClientSecret(e.target.value)}
                  />
                </div>
              </div>
              <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                <button
                  className="btn"
                  onClick={handleOAuth}
                  disabled={oauthBusy}
                >
                  {oauthBusy ? "Waiting for browser…" : "Sign in with Google"}
                </button>
                {oauthRefreshToken && (
                  <span style={{ fontSize: 12, color: "var(--success)" }}>
                    Token received
                  </span>
                )}
              </div>
            </>
          )}

          {provider === "custom" && (
            <div className="grid-2">
              <div className="field">
                <label>IMAP Host</label>
                <input
                  className="input"
                  placeholder="imap.example.com"
                  value={imapHost}
                  onChange={(e) => setImapHost(e.target.value)}
                />
              </div>
              <div className="field">
                <label>IMAP Port (TLS)</label>
                <input
                  className="input"
                  value={imapPort}
                  onChange={(e) => setImapPort(e.target.value)}
                />
              </div>
              <div className="field">
                <label>SMTP Host</label>
                <input
                  className="input"
                  placeholder="smtp.example.com"
                  value={smtpHost}
                  onChange={(e) => setSmtpHost(e.target.value)}
                />
              </div>
              <div className="field">
                <label>SMTP Port</label>
                <input
                  className="input"
                  value={smtpPort}
                  onChange={(e) => setSmtpPort(e.target.value)}
                />
              </div>
            </div>
          )}
        </div>

        <div className="modal-footer">
          <button
            className="btn"
            onClick={handleTest}
            disabled={testing || busy || !email.trim()}
          >
            {testing ? "Testing…" : "Test Connection"}
          </button>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={onClose}>
              Cancel
            </button>
            <button
              className="btn btn-primary"
              onClick={handleSave}
              disabled={busy || !email.trim()}
            >
              {busy ? "Connecting…" : "Save Account"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
