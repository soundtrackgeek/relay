import type { RefObject } from "react";
import {
  Archive,
  Mail,
  MailOpen,
  Paperclip,
  Search,
  Star,
  Trash2,
  X,
} from "lucide-react";
import type { ServerSearchStatus } from "../hooks/useServerSearch";
import type { Draft, MessageSummary, SelectedView } from "../types/relay";
import {
  formatRelativeDate,
  providerColor,
  providerLabel,
} from "../utils/format";

function serverSearchNote(status: ServerSearchStatus): string | null {
  if (status.state === "searching") return "Searching all mail on the server…";
  if (status.errors.length > 0) return "Server search incomplete. Some mail may be missing.";
  if (status.truncated) return "Many matches. Only the newest from the server are shown.";
  return null;
}

interface MessageListProps {
  selectedView: SelectedView;
  messages: MessageSummary[];
  drafts: Draft[];
  selectedMessageId: string | null;
  searchQuery: string;
  serverSearch: ServerSearchStatus;
  filterMode: "all" | "unread" | "starred";
  isLoading: boolean;
  searchInputRef: RefObject<HTMLInputElement | null>;
  onSearchChange: (q: string) => void;
  onFilterModeChange: (mode: "all" | "unread" | "starred") => void;
  onSelectMessage: (msg: MessageSummary) => void;
  onOpenDraft: (draft: Draft) => void;
  onDeleteDraft: (draftId: string) => void;
  onToggleRead: (msg: MessageSummary) => void;
  onToggleStar: (msg: MessageSummary) => void;
  onArchive: (msg: MessageSummary) => void;
  onDelete: (msg: MessageSummary) => void;
}

export function MessageList({
  selectedView,
  messages,
  drafts,
  selectedMessageId,
  searchQuery,
  serverSearch,
  filterMode,
  isLoading,
  searchInputRef,
  onSearchChange,
  onFilterModeChange,
  onSelectMessage,
  onOpenDraft,
  onDeleteDraft,
  onToggleRead,
  onToggleStar,
  onArchive,
  onDelete,
}: MessageListProps) {
  const isDrafts = selectedView.kind === "drafts";
  const searchNote = searchQuery.trim() ? serverSearchNote(serverSearch) : null;

  return (
    <section className="list-pane">
      <div className="list-header">
        <div className="list-title-row">
          <span className="list-title">{selectedView.label}</span>
          <span className="list-count">
            {isDrafts ? drafts.length : messages.length}
          </span>
        </div>

        {!isDrafts && (
          <>
            <div className="search-box">
              <Search size={13} style={{ color: "var(--text-subtle)", flexShrink: 0 }} />
              <input
                ref={searchInputRef}
                value={searchQuery}
                onChange={(e) => onSearchChange(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") onSearchChange("");
                }}
                placeholder="Search mail…"
              />
              {searchQuery && (
                <button
                  onClick={() => onSearchChange("")}
                  aria-label="Clear search"
                  style={{ color: "var(--text-subtle)", padding: 0 }}
                >
                  <X size={13} />
                </button>
              )}
            </div>

            <div className="filter-chips">
              {(["all", "unread", "starred"] as const).map((mode) => (
                <button
                  key={mode}
                  className={`chip ${filterMode === mode ? "active" : ""}`}
                  onClick={() => onFilterModeChange(mode)}
                >
                  {mode[0].toUpperCase() + mode.slice(1)}
                </button>
              ))}
            </div>
            {searchNote && (
              <div
                className="search-note"
                role="status"
                title={serverSearch.errors.join("\n") || undefined}
              >
                {searchNote}
              </div>
            )}
          </>
        )}
      </div>

      <div className="message-list-scroll">
        {isDrafts ? (
          drafts.length === 0 ? (
            <div className="empty-state" style={{ padding: 24 }}>
              <p>No local drafts saved yet.</p>
            </div>
          ) : (
            drafts.map((draft) => (
              <div
                key={draft.id}
                className="message-row"
                onClick={() => onOpenDraft(draft)}
              >
                <div className="message-row-top">
                  <span className="message-sender">
                    {draft.to_addrs.join(", ") || "(No recipient)"}
                  </span>
                  <span className="message-date">
                    {formatRelativeDate(draft.updated_at)}
                  </span>
                </div>
                <div className="message-subject">
                  {draft.subject || "(No subject)"}
                </div>
                <div className="message-row-meta">
                  <span className="message-snippet" style={{ flex: 1 }}>
                    {draft.body_text.slice(0, 80) || "Empty draft"}
                  </span>
                  <button
                    className="icon-btn danger"
                    onClick={(e) => {
                      e.stopPropagation();
                      onDeleteDraft(draft.id);
                    }}
                    title="Delete draft"
                  >
                    <Trash2 size={13} />
                  </button>
                </div>
              </div>
            ))
          )
        ) : isLoading && messages.length === 0 ? (
          <div className="empty-state" style={{ padding: 24 }}>
            <p>Loading messages…</p>
          </div>
        ) : messages.length === 0 ? (
          <div className="empty-state" style={{ padding: 24 }}>
            <p>
              {searchQuery && serverSearch.state === "searching"
                ? "No downloaded mail matches yet."
                : searchQuery
                ? `No results for "${searchQuery}".`
                : "No messages here yet."}
            </p>
          </div>
        ) : (
          messages.map((msg) => {
            const selected = msg.id === selectedMessageId;
            return (
              <div
                key={msg.id}
                className={`message-row ${!msg.is_read ? "unread" : ""} ${selected ? "selected" : ""}`}
                onClick={() => onSelectMessage(msg)}
              >
                <div className="message-row-top">
                  <span className="message-sender">
                    {!msg.is_read && <span className="unread-dot" />}
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                      {msg.from_name || msg.from_email || "(Unknown)"}
                    </span>
                  </span>
                  <span className="message-date">
                    {formatRelativeDate(msg.date_iso)}
                  </span>
                </div>

                <div className="message-subject">
                  {msg.subject || "(No subject)"}
                </div>
                <div className="message-snippet">{msg.snippet || " "}</div>

                <div className="message-row-meta">
                  <div className="message-badges">
                    <span className="provider-pill">
                      <span
                        className="provider-dot"
                        style={{
                          width: 6,
                          height: 6,
                          background: providerColor(msg.account_provider),
                        }}
                      />
                      {providerLabel(msg.account_provider)}
                    </span>
                    {searchQuery.trim() && (
                      <span className="provider-pill">{msg.folder_name}</span>
                    )}
                    {msg.has_attachments && <Paperclip size={11} />}
                    {msg.is_starred && (
                      <Star
                        size={11}
                        fill="#f59e0b"
                        color="#f59e0b"
                      />
                    )}
                  </div>
                  <div className="quick-actions">
                    <button
                      className="icon-btn"
                      style={{ padding: 3 }}
                      title={msg.is_read ? "Mark unread" : "Mark read"}
                      onClick={(e) => {
                        e.stopPropagation();
                        onToggleRead(msg);
                      }}
                    >
                      {msg.is_read ? <Mail size={12} /> : <MailOpen size={12} />}
                    </button>
                    <button
                      className="icon-btn"
                      style={{ padding: 3 }}
                      title={msg.is_starred ? "Unstar" : "Star"}
                      onClick={(e) => {
                        e.stopPropagation();
                        onToggleStar(msg);
                      }}
                    >
                      <Star
                        size={12}
                        fill={msg.is_starred ? "#f59e0b" : "none"}
                        color={msg.is_starred ? "#f59e0b" : "currentColor"}
                      />
                    </button>
                    <button
                      className="icon-btn"
                      style={{ padding: 3 }}
                      title="Archive"
                      onClick={(e) => {
                        e.stopPropagation();
                        onArchive(msg);
                      }}
                    >
                      <Archive size={12} />
                    </button>
                    <button
                      className="icon-btn danger"
                      style={{ padding: 3 }}
                      title="Delete"
                      onClick={(e) => {
                        e.stopPropagation();
                        onDelete(msg);
                      }}
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>
    </section>
  );
}
