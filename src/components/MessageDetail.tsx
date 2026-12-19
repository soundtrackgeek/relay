import { useEffect, useState } from "react";
import {
  Archive,
  Code,
  Download,
  FileText,
  Forward,
  Mail,
  MailOpen,
  Reply,
  ReplyAll,
  Send,
  Sparkles,
  Star,
  Trash2,
  X,
} from "lucide-react";
import type { MessageDetail } from "../types/relay";
import { MarkdownView } from "./MarkdownView";
import {
  avatarColorFor,
  formatBytes,
  formatFullDate,
  getInitials,
  providerColor,
  providerLabel,
} from "../utils/format";
import { buildSafeEmailSrcDoc } from "../utils/sanitize";

interface MessageDetailProps {
  hasAccounts: boolean;
  message: MessageDetail | null;
  thread: MessageDetail[];
  isDark: boolean;
  aiSummary: string | null;
  isAiBusy: boolean;
  onSelectThreadMessage: (msg: MessageDetail) => void;
  onReply: (msg: MessageDetail, mode: "reply" | "reply_all" | "forward") => void;
  onToggleRead: (msg: MessageDetail) => void;
  onToggleStar: (msg: MessageDetail) => void;
  onArchive: (msg: MessageDetail) => void;
  onDelete: (msg: MessageDetail) => void;
  onSaveAttachment: (messageId: string, partIndex: number) => void;
  onSummarizeWithAgy: (msg: MessageDetail) => void;
  onDraftReplyWithAgy: (msg: MessageDetail) => void;
  onClearSummary: () => void;
  onAddAccount: (provider?: "gmail" | "yahoo") => void;
}

export function MessageDetailPane({
  hasAccounts,
  message,
  thread,
  isDark,
  aiSummary,
  isAiBusy,
  onSelectThreadMessage,
  onReply,
  onToggleRead,
  onToggleStar,
  onArchive,
  onDelete,
  onSaveAttachment,
  onSummarizeWithAgy,
  onDraftReplyWithAgy,
  onClearSummary,
  onAddAccount,
}: MessageDetailProps) {
  const [viewMode, setViewMode] = useState<"html" | "plain">("html");

  useEffect(() => {
    setViewMode(message?.body_html ? "html" : "plain");
  }, [message?.id, message?.body_html]);

  if (!hasAccounts) {
    return (
      <main className="detail-pane">
        <div className="empty-state">
          <div className="brand-mark" style={{ width: 48, height: 48, borderRadius: 14 }}>
            <Send size={22} />
          </div>
          <h2>Welcome to Relay</h2>
          <p>
            A fast, lightweight email client for Gmail and Yahoo Mail with a built-in CLI,
            MCP server, and Antigravity (<code>agy</code>) integration.
          </p>
          <div className="onboarding-cards">
            <button className="btn btn-primary" onClick={() => onAddAccount("gmail")}>
              <span className="provider-dot" style={{ background: "#fff" }} />
              Connect Gmail
            </button>
            <button className="btn" onClick={() => onAddAccount("yahoo")}>
              <span className="provider-dot" style={{ background: "#7e22ce" }} />
              Connect Yahoo Mail
            </button>
          </div>
        </div>
      </main>
    );
  }

  if (!message) {
    return (
      <main className="detail-pane">
        <div className="empty-state">
          <Mail size={36} style={{ opacity: 0.35 }} />
          <h2>Select a message</h2>
          <p>
            Press <code>j</code>/<code>k</code> to navigate, <code>/</code> to search,{" "}
            <code>c</code> to compose, or click <strong>Ask agy</strong> to query your inbox.
          </p>
        </div>
      </main>
    );
  }

  const displayName = message.from_name || message.from_email || "(Unknown)";
  const hasHtml = Boolean(message.body_html);

  return (
    <main className="detail-pane">
      <div className="detail-toolbar">
        <div className="toolbar-group">
          <button
            className="icon-btn"
            onClick={() => onReply(message, "reply")}
            title="Reply (r)"
          >
            <Reply size={14} /> Reply
          </button>
          <button
            className="icon-btn"
            onClick={() => onReply(message, "reply_all")}
            title="Reply All"
          >
            <ReplyAll size={14} /> All
          </button>
          <button
            className="icon-btn"
            onClick={() => onReply(message, "forward")}
            title="Forward"
          >
            <Forward size={14} /> Forward
          </button>
          <button
            className="icon-btn"
            onClick={() => onToggleRead(message)}
            title={message.is_read ? "Mark unread" : "Mark read"}
          >
            {message.is_read ? <Mail size={14} /> : <MailOpen size={14} />}
          </button>
          <button
            className="icon-btn"
            onClick={() => onToggleStar(message)}
            title={message.is_starred ? "Unstar (s)" : "Star (s)"}
          >
            <Star
              size={14}
              fill={message.is_starred ? "#f59e0b" : "none"}
              color={message.is_starred ? "#f59e0b" : "currentColor"}
            />
          </button>
          <button
            className="icon-btn"
            onClick={() => onArchive(message)}
            title="Archive (e)"
          >
            <Archive size={14} />
          </button>
          <button
            className="icon-btn danger"
            onClick={() => onDelete(message)}
            title="Move to Trash"
          >
            <Trash2 size={14} />
          </button>
        </div>

        <div className="toolbar-group">
          <button
            className="icon-btn ai"
            disabled={isAiBusy}
            onClick={() => onSummarizeWithAgy(message)}
            title="Summarize this email using agy CLI (Gemini Ultra)"
          >
            <Sparkles size={13} />
            {isAiBusy ? "Thinking…" : "Summarize"}
          </button>
          <button
            className="icon-btn ai"
            disabled={isAiBusy}
            onClick={() => onDraftReplyWithAgy(message)}
            title="Draft a reply using agy CLI"
          >
            Draft Reply
          </button>
          {hasHtml && (
            <button
              className="icon-btn"
              onClick={() => setViewMode((m) => (m === "html" ? "plain" : "html"))}
              title="Toggle HTML / Plain Text"
            >
              {viewMode === "html" ? <FileText size={14} /> : <Code size={14} />}
            </button>
          )}
        </div>
      </div>

      {thread.length > 1 && (
        <div className="thread-strip">
          {thread.map((t, idx) => (
            <button
              key={t.id}
              className={`thread-pill ${t.id === message.id ? "active" : ""}`}
              onClick={() => onSelectThreadMessage(t)}
            >
              {idx + 1}. {t.from_name || t.from_email} · {formatFullDate(t.date_iso)}
            </button>
          ))}
        </div>
      )}

      <div className="detail-header">
        <div className="detail-subject-row">
          <h1 className="detail-subject">{message.subject || "(No subject)"}</h1>
          <span className="provider-pill" style={{ flexShrink: 0, fontSize: 11 }}>
            <span
              className="provider-dot"
              style={{
                width: 7,
                height: 7,
                background: providerColor(message.account_provider),
              }}
            />
            {providerLabel(message.account_provider)} · {message.folder_name}
          </span>
        </div>

        <div className="detail-meta">
          <div
            className="avatar"
            style={{ background: avatarColorFor(message.from_email || displayName) }}
          >
            {getInitials(displayName)}
          </div>
          <div className="detail-meta-text">
            <div className="detail-from">
              {displayName}{" "}
              {message.from_email && message.from_email !== displayName && (
                <span style={{ fontWeight: 400, color: "var(--text-muted)" }}>
                  &lt;{message.from_email}&gt;
                </span>
              )}
            </div>
            <div className="detail-sub">
              To: {message.to_addrs.join(", ") || message.account_email}
              {message.cc_addrs.length > 0 && ` · Cc: ${message.cc_addrs.join(", ")}`}
            </div>
          </div>
          <span className="message-date">{formatFullDate(message.date_iso)}</span>
        </div>
      </div>

      {aiSummary && (
        <div className="ai-summary-card">
          <div className="ai-summary-header">
            <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
              <Sparkles size={13} /> Summary (via agy)
            </span>
            <button
              className="icon-btn"
              style={{ padding: 2 }}
              onClick={onClearSummary}
              title="Close summary"
            >
              <X size={13} />
            </button>
          </div>
          <MarkdownView content={aiSummary} />
        </div>
      )}

      {message.attachments.length > 0 && (
        <div className="attachments-bar">
          {message.attachments.map((att) => (
            <button
              key={att.id}
              className="attachment-chip"
              onClick={() => onSaveAttachment(message.id, att.part_index)}
              title={`Save ${att.filename} to Downloads`}
            >
              <Download size={13} />
              <span>{att.filename}</span>
              <span style={{ color: "var(--text-subtle)" }}>
                ({formatBytes(att.size_bytes)})
              </span>
            </button>
          ))}
        </div>
      )}

      <div className="detail-body-wrap">
        {viewMode === "html" && message.body_html ? (
          <iframe
            title="Email content"
            className="email-iframe"
            sandbox="allow-popups allow-popups-to-escape-sandbox"
            srcDoc={buildSafeEmailSrcDoc(message.body_html, isDark)}
          />
        ) : (
          <div className="email-plain">{message.body_text || "(Empty message body)"}</div>
        )}
      </div>
    </main>
  );
}
