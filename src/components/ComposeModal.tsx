import { useEffect, useState } from "react";
import { Save, Send, X } from "lucide-react";
import { api } from "../api/tauri";
import type { AccountWithStats, ComposeSeed } from "../types/relay";
import { parseAddressList } from "../utils/format";

interface ComposeModalProps {
  accounts: AccountWithStats[];
  seed: ComposeSeed | null;
  onClose: () => void;
  onSent: () => void;
  onDraftSaved: () => void;
}

export function ComposeModal({
  accounts,
  seed,
  onClose,
  onSent,
  onDraftSaved,
}: ComposeModalProps) {
  const [accountId, setAccountId] = useState(
    seed?.accountId || accounts[0]?.id || "",
  );
  const [draftId, setDraftId] = useState<string | null>(seed?.draftId ?? null);
  const [to, setTo] = useState(seed?.to ?? "");
  const [cc, setCc] = useState(seed?.cc ?? "");
  const [bcc, setBcc] = useState("");
  const [showCcBcc, setShowCcBcc] = useState(Boolean(seed?.cc));
  const [subject, setSubject] = useState(seed?.subject ?? "");
  const [body, setBody] = useState(seed?.body ?? "");
  const [sending, setSending] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setAccountId(seed?.accountId || accounts[0]?.id || "");
    setDraftId(seed?.draftId ?? null);
    setTo(seed?.to ?? "");
    setCc(seed?.cc ?? "");
    setShowCcBcc(Boolean(seed?.cc));
    setSubject(seed?.subject ?? "");
    setBody(seed?.body ?? "");
    setError(null);
  }, [seed, accounts]);

  const handleSaveDraft = async () => {
    setSaving(true);
    setError(null);
    try {
      const saved = await api.saveDraft({
        id: draftId,
        account_id: accountId,
        to_addrs: parseAddressList(to),
        cc_addrs: parseAddressList(cc),
        bcc_addrs: parseAddressList(bcc),
        subject,
        body_text: body,
        in_reply_to: seed?.inReplyTo ?? null,
        references_header: seed?.referencesHeader ?? null,
      });
      setDraftId(saved.id);
      onDraftSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const handleSend = async () => {
    const toList = parseAddressList(to);
    if (toList.length === 0) {
      setError("Please add at least one recipient.");
      return;
    }
    setSending(true);
    setError(null);
    try {
      await api.sendEmail({
        account_id: accountId,
        to_addrs: toList,
        cc_addrs: parseAddressList(cc),
        bcc_addrs: parseAddressList(bcc),
        subject: subject.trim() || "(No subject)",
        body_text: body,
        in_reply_to: seed?.inReplyTo ?? null,
        references_header: seed?.referencesHeader ?? null,
        draft_id: draftId,
      });
      onSent();
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal modal-wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2 className="modal-title">New Message</h2>
          <button className="icon-btn" onClick={onClose} aria-label="Close">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          {error && <div className="callout callout-error">{error}</div>}

          <div className="field">
            <label>From</label>
            <select
              className="select"
              value={accountId}
              onChange={(e) => setAccountId(e.target.value)}
            >
              {accounts.map((acc) => (
                <option key={acc.id} value={acc.id}>
                  {acc.display_name} &lt;{acc.email}&gt; ({acc.provider})
                </option>
              ))}
            </select>
          </div>

          <div className="field">
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <label>To</label>
              {!showCcBcc && (
                <button
                  style={{ fontSize: 11.5, color: "var(--accent)" }}
                  onClick={() => setShowCcBcc(true)}
                >
                  + Cc / Bcc
                </button>
              )}
            </div>
            <input
              className="input"
              placeholder="recipient@example.com, other@example.com"
              value={to}
              onChange={(e) => setTo(e.target.value)}
              autoFocus
            />
          </div>

          {showCcBcc && (
            <div className="grid-2">
              <div className="field">
                <label>Cc</label>
                <input
                  className="input"
                  placeholder="cc@example.com"
                  value={cc}
                  onChange={(e) => setCc(e.target.value)}
                />
              </div>
              <div className="field">
                <label>Bcc</label>
                <input
                  className="input"
                  placeholder="bcc@example.com"
                  value={bcc}
                  onChange={(e) => setBcc(e.target.value)}
                />
              </div>
            </div>
          )}

          <div className="field">
            <label>Subject</label>
            <input
              className="input"
              placeholder="Subject"
              value={subject}
              onChange={(e) => setSubject(e.target.value)}
            />
          </div>

          <div className="field">
            <label>Message</label>
            <textarea
              className="textarea"
              placeholder="Write your message…"
              value={body}
              onChange={(e) => setBody(e.target.value)}
            />
          </div>
        </div>

        <div className="modal-footer">
          <button
            className="btn"
            onClick={handleSaveDraft}
            disabled={saving || sending || !accountId}
          >
            <Save size={14} />
            {saving ? "Saving…" : "Save Draft"}
          </button>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={onClose}>
              Cancel
            </button>
            <button
              className="btn btn-primary"
              onClick={handleSend}
              disabled={sending || !accountId}
            >
              <Send size={14} />
              {sending ? "Sending…" : "Send"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
