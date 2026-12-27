import { useEffect, useRef, useState } from "react";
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
  const [bcc, setBcc] = useState(seed?.bcc ?? "");
  const [showCcBcc, setShowCcBcc] = useState(Boolean(seed?.cc || seed?.bcc));
  const [subject, setSubject] = useState(seed?.subject ?? "");
  const [body, setBody] = useState(seed?.body ?? "");
  const [sending, setSending] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const contentKey = (fields: string[]) => JSON.stringify(fields);
  const savedContentRef = useRef(contentKey([to, cc, bcc, subject, body]));
  const savedAccountIdRef = useRef(accountId);

  const sender = accounts.find((a) => a.id === accountId);
  const lastSenderRef = useRef(sender);

  // Reset only for a new seed. `accounts` is replaced on every background sync, and
  // depending on it here would wipe whatever the user has typed.
  useEffect(() => {
    setAccountId(seed?.accountId || "");
    setDraftId(seed?.draftId ?? null);
    setTo(seed?.to ?? "");
    setCc(seed?.cc ?? "");
    setBcc(seed?.bcc ?? "");
    setShowCcBcc(Boolean(seed?.cc || seed?.bcc));
    setSubject(seed?.subject ?? "");
    setBody(seed?.body ?? "");
    setError(null);
    savedAccountIdRef.current = seed?.accountId || "";
    savedContentRef.current = contentKey([
      seed?.to ?? "",
      seed?.cc ?? "",
      seed?.bcc ?? "",
      seed?.subject ?? "",
      seed?.body ?? "",
    ]);
  }, [seed]);

  // Pick a default sender only if none is set. If the chosen account was removed, keep it
  // selected (saving and sending are blocked) so mail never goes out from another account.
  useEffect(() => {
    if (!accountId && accounts.length > 0) {
      setAccountId(accounts[0].id);
      savedAccountIdRef.current = accounts[0].id;
    }
  }, [accounts, accountId]);

  // Remember the sender so it can still be named after its account is removed.
  useEffect(() => {
    if (sender) lastSenderRef.current = sender;
  }, [sender]);

  const removedSender =
    lastSenderRef.current?.id === accountId ? lastSenderRef.current : undefined;

  const handleClose = () => {
    const isDirty =
      accountId !== savedAccountIdRef.current ||
      contentKey([to, cc, bcc, subject, body]) !== savedContentRef.current;
    if (isDirty && !window.confirm("Discard unsaved changes to this message?")) return;
    onClose();
  };

  const handleSaveDraft = async () => {
    setSaving(true);
    setError(null);
    const savedContent = contentKey([to, cc, bcc, subject, body]);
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
      savedContentRef.current = savedContent;
      savedAccountIdRef.current = accountId;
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
    <div className="modal-backdrop" onClick={handleClose}>
      <div className="modal modal-wide" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2 className="modal-title">New Message</h2>
          <button className="icon-btn" onClick={handleClose} aria-label="Close">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          {error && <div className="callout callout-error">{error}</div>}

          <div className="field">
            <label htmlFor="compose-from">From</label>
            <select
              id="compose-from"
              className="select"
              value={accountId}
              onChange={(e) => setAccountId(e.target.value)}
            >
              {accountId && !sender && (
                <option value={accountId} disabled>
                  {removedSender
                    ? `${removedSender.display_name} <${removedSender.email}> (unavailable)`
                    : "Unavailable account"}
                </option>
              )}
              {accounts.map((acc) => (
                <option key={acc.id} value={acc.id}>
                  {acc.display_name} &lt;{acc.email}&gt; ({acc.provider})
                </option>
              ))}
            </select>
            {accountId && !sender && (
              <div className="callout callout-error" role="alert">
                This account is no longer available in Relay. Choose another sender to save or
                send.
              </div>
            )}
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
            disabled={saving || sending || !sender}
          >
            <Save size={14} />
            {saving ? "Saving…" : "Save Draft"}
          </button>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={handleClose}>
              Cancel
            </button>
            <button
              className="btn btn-primary"
              onClick={handleSend}
              disabled={sending || !sender}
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
