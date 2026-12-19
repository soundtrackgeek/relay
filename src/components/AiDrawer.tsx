import { useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Loader2,
  RotateCcw,
  Send,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import { api } from "../api/tauri";
import { MarkdownView } from "./MarkdownView";

interface AiDrawerProps {
  open: boolean;
  defaultModel: string | null;
  onClose: () => void;
  onMailboxChanged?: () => void;
}

interface ToolActivity {
  stepIndex: number;
  state: string;
  toolName: string;
  label: string;
  durationSeconds: number | null;
  error: string | null;
}

interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  content: string;
  error?: string | null;
  tools: ToolActivity[];
  statusText?: string;
  startedAt?: number;
  durationSeconds?: number | null;
  running?: boolean;
  toolsExpanded?: boolean;
}

const QUICK_PROMPTS = [
  "Use Relay MCP to summarize my unread emails by priority and action items.",
  "Search my Relay inbox for recent bills, invoices, or receipts and list amounts and due dates.",
  "Find unread emails that look like they need a reply from me and suggest brief replies.",
];

const MUTATING_MCP_TOOL_NAMES = [
  "run_rules",
  "create_folder",
  "rename_folder",
  "delete_folder",
  "move_message",
  "archive_message",
  "delete_message",
  "mark_message",
  "create_rule",
  "update_rule",
  "delete_rule",
  "sync_mail",
];

function isMutatingToolEvent(toolName: string, label: string): boolean {
  const lowerLabel = label.toLowerCase();
  if (lowerLabel.includes("dry run")) {
    return false;
  }
  const lowerName = toolName.toLowerCase();
  return MUTATING_MCP_TOOL_NAMES.some(
    (name) => lowerName === name || lowerLabel.includes(name),
  );
}

function formatDuration(seconds: number): string {
  if (seconds < 60) {
    return seconds < 10 ? `${seconds.toFixed(1)}s` : `${Math.round(seconds)}s`;
  }
  const mins = Math.floor(seconds / 60);
  const secs = Math.round(seconds % 60);
  return `${mins}m ${secs}s`;
}

function makeId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  return `${prefix}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

export function AiDrawer({
  open,
  defaultModel,
  onClose,
  onMailboxChanged,
}: AiDrawerProps) {
  const [messages, setMessages] = useState<ChatTurn[]>([]);
  const [conversationId, setConversationId] = useState<string | null>(null);
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [activeRequestId, setActiveRequestId] = useState<string | null>(null);
  const [elapsedSeconds, setElapsedSeconds] = useState(0);

  const activeRequestIdRef = useRef<string | null>(null);
  const activeAssistantIdRef = useRef<string | null>(null);
  const mutatedMailboxRef = useRef(false);
  const onMailboxChangedRef = useRef(onMailboxChanged);
  const messagesEndRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const wasBusyRef = useRef(false);

  useEffect(() => {
    onMailboxChangedRef.current = onMailboxChanged;
  }, [onMailboxChanged]);

  // Tick elapsed timer every second while a request is in flight.
  useEffect(() => {
    if (!busy) {
      setElapsedSeconds(0);
      return;
    }
    const started = Date.now();
    const timer = window.setInterval(() => {
      setElapsedSeconds(Math.floor((Date.now() - started) / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [busy]);

  // Subscribe once to live agy stream events.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;

    api
      .onAgyStream((event) => {
        if (disposed) return;
        if (event.request_id !== activeRequestIdRef.current) return;
        const assistantId = activeAssistantIdRef.current;
        if (!assistantId) return;

        if (event.kind === "init") {
          if (event.conversation_id) {
            setConversationId(event.conversation_id);
          }
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantId ? { ...m, statusText: "Thinking…" } : m,
            ),
          );
        } else if (event.kind === "status") {
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantId ? { ...m, statusText: event.message } : m,
            ),
          );
        } else if (event.kind === "tool_update") {
          if (isMutatingToolEvent(event.tool_name, event.label)) {
            mutatedMailboxRef.current = true;
          }
          setMessages((prev) =>
            prev.map((m) => {
              if (m.id !== assistantId) return m;
              const nextTools = [...m.tools];
              const idx = nextTools.findIndex(
                (t) => t.stepIndex === event.step_index,
              );
              const entry: ToolActivity = {
                stepIndex: event.step_index,
                state: event.state,
                toolName: event.tool_name,
                label: event.label,
                durationSeconds: event.duration_seconds,
                error: event.error,
              };
              if (idx >= 0) {
                nextTools[idx] = entry;
              } else {
                nextTools.push(entry);
              }
              const nextStatus =
                event.state === "ACTIVE"
                  ? `Running ${event.label}…`
                  : event.error
                    ? `Tool error: ${event.label}`
                    : "Thinking…";
              return {
                ...m,
                tools: nextTools,
                statusText: nextStatus,
              };
            }),
          );
        } else if (event.kind === "text_delta") {
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantId
                ? {
                    ...m,
                    content: m.content + event.delta,
                    statusText: "Writing response…",
                  }
                : m,
            ),
          );
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {
        // Non-Tauri environment fallback (no-op).
      });

    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, []);

  // Auto-scroll chat feed when messages or streamed content change while open.
  useEffect(() => {
    if (!open) return;
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [open, messages]);

  // Focus composer when drawer opens or a turn finishes.
  useEffect(() => {
    if (open && (!busy || (wasBusyRef.current && !busy))) {
      const id = window.setTimeout(() => textareaRef.current?.focus(), 20);
      wasBusyRef.current = busy;
      return () => window.clearTimeout(id);
    }
    wasBusyRef.current = busy;
  }, [open, busy]);

  const toggleToolsExpanded = (turnId: string) => {
    setMessages((prev) =>
      prev.map((m) =>
        m.id === turnId ? { ...m, toolsExpanded: !m.toolsExpanded } : m,
      ),
    );
  };

  const handleNewChat = () => {
    if (busy) return;
    setMessages([]);
    setConversationId(null);
    setPrompt("");
    textareaRef.current?.focus();
  };

  const handleStop = async () => {
    const reqId = activeRequestIdRef.current;
    if (!reqId) return;
    try {
      await api.cancelAgyChat(reqId);
    } catch {
      // Request may have already exited.
    }
  };

  const runPrompt = async (text: string) => {
    const trimmed = text.trim();
    if (!trimmed || busy) return;

    const reqId = makeId("agy-req");
    const userMsgId = makeId("user");
    const assistantMsgId = makeId("assistant");
    const startedAt = Date.now();

    activeRequestIdRef.current = reqId;
    activeAssistantIdRef.current = assistantMsgId;
    mutatedMailboxRef.current = false;

    setActiveRequestId(reqId);
    setBusy(true);
    setPrompt("");
    setMessages((prev) => [
      ...prev,
      {
        id: userMsgId,
        role: "user",
        content: trimmed,
        tools: [],
      },
      {
        id: assistantMsgId,
        role: "assistant",
        content: "",
        tools: [],
        statusText: "Starting agy…",
        startedAt,
        running: true,
        toolsExpanded: true,
      },
    ]);

    try {
      const reply = await api.askAgyChat(reqId, trimmed, conversationId, null);
      if (reply.conversation_id) {
        setConversationId(reply.conversation_id);
      }
      const duration = reply.duration_seconds ?? (Date.now() - startedAt) / 1000;
      setMessages((prev) =>
        prev.map((m) =>
          m.id === assistantMsgId
            ? {
                ...m,
                content: reply.response,
                running: false,
                statusText: undefined,
                durationSeconds: duration,
                toolsExpanded: false,
              }
            : m,
        ),
      );
      if (mutatedMailboxRef.current) {
        onMailboxChangedRef.current?.();
      }
    } catch (e) {
      const duration = (Date.now() - startedAt) / 1000;
      setMessages((prev) =>
        prev.map((m) =>
          m.id === assistantMsgId
            ? {
                ...m,
                running: false,
                statusText: undefined,
                durationSeconds: duration,
                error: String(e),
                toolsExpanded: m.tools.some((t) => Boolean(t.error)),
              }
            : m,
        ),
      );
    } finally {
      activeRequestIdRef.current = null;
      activeAssistantIdRef.current = null;
      setActiveRequestId(null);
      setBusy(false);
    }
  };

  return (
    <div
      className="drawer-overlay"
      style={open ? undefined : { display: "none" }}
    >
      <div className="drawer-header">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontWeight: 650,
            minWidth: 0,
          }}
        >
          <Sparkles size={15} style={{ color: "var(--accent)", flexShrink: 0 }} />
          <span>Ask agy</span>
          <span
            className="provider-pill"
            style={{ fontSize: 11, fontWeight: 500 }}
            title="Active agy model (change in Settings → AI & MCP)"
          >
            {defaultModel || "agy default"}
          </span>
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
          {messages.length > 0 && !busy && (
            <button
              className="icon-btn"
              onClick={handleNewChat}
              title="Start a new conversation"
              aria-label="New chat"
            >
              <RotateCcw size={14} />
              <span>New chat</span>
            </button>
          )}
          <button
            className="icon-btn"
            onClick={onClose}
            aria-label="Close"
            title="Hide drawer (keeps conversation)"
          >
            <X size={16} />
          </button>
        </div>
      </div>

      <div className="drawer-messages">
        {messages.length === 0 ? (
          <>
            <div className="callout">
              Multi-turn chat via <code>agy -p</code>
              {defaultModel ? (
                <>
                  {" "}
                  with <code>--model {defaultModel}</code>
                </>
              ) : null}{" "}
              using Relay&apos;s local MCP server. Follow-ups keep conversation
              context automatically.
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              {QUICK_PROMPTS.map((qp) => (
                <button
                  key={qp}
                  className="btn btn-sm"
                  style={{
                    justifyContent: "flex-start",
                    textAlign: "left",
                    fontWeight: 450,
                  }}
                  disabled={busy}
                  onClick={() => runPrompt(qp)}
                >
                  {qp}
                </button>
              ))}
            </div>
          </>
        ) : (
          messages.map((turn) => {
            if (turn.role === "user") {
              return (
                <div key={turn.id} className="chat-turn chat-user">
                  {turn.content}
                </div>
              );
            }

            const hasTools = turn.tools.length > 0;
            const expanded = turn.toolsExpanded ?? false;

            return (
              <div key={turn.id} className="chat-turn chat-assistant">
                {(turn.running || hasTools) && (
                  <div className="chat-activity">
                    <button
                      type="button"
                      className="chat-activity-header"
                      onClick={() => toggleToolsExpanded(turn.id)}
                      disabled={!hasTools}
                    >
                      <span className="chat-tool-status">
                        {turn.running ? (
                          <Loader2 size={13} className="spin" />
                        ) : turn.error ? (
                          <AlertCircle
                            size={13}
                            style={{ color: "var(--danger)" }}
                          />
                        ) : (
                          <Check size={13} style={{ color: "var(--success, #16a34a)" }} />
                        )}
                        <span className="chat-activity-label">
                          {turn.running
                            ? `${turn.statusText || "Working…"}`
                            : hasTools
                              ? `${turn.tools.length} tool step${turn.tools.length === 1 ? "" : "s"}`
                              : turn.error
                                ? "Failed"
                                : "Done"}
                        </span>
                      </span>
                      <span className="chat-activity-meta">
                        {turn.running
                          ? `${formatDuration(elapsedSeconds)}`
                          : turn.durationSeconds != null
                            ? formatDuration(turn.durationSeconds)
                            : ""}
                        {hasTools ? (
                          expanded ? (
                            <ChevronDown size={13} />
                          ) : (
                            <ChevronRight size={13} />
                          )
                        ) : null}
                      </span>
                    </button>

                    {hasTools && expanded && (
                      <div className="chat-activity-list">
                        {turn.tools.map((t) => (
                          <div key={t.stepIndex} className="chat-tool-row">
                            <span className="chat-tool-status">
                              {t.state === "ACTIVE" ? (
                                <Loader2 size={11} className="spin" />
                              ) : t.error ? (
                                <AlertCircle
                                  size={11}
                                  style={{ color: "var(--danger)" }}
                                />
                              ) : (
                                <Check
                                  size={11}
                                  style={{ color: "var(--text-muted)" }}
                                />
                              )}
                              <span>{t.label}</span>
                            </span>
                            {t.durationSeconds != null && (
                              <span className="chat-tool-duration">
                                {formatDuration(t.durationSeconds)}
                              </span>
                            )}
                            {t.error && (
                              <div className="chat-tool-error">{t.error}</div>
                            )}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {turn.content && (
                  <div className="drawer-response">
                    <MarkdownView content={turn.content} />
                  </div>
                )}

                {turn.error && (
                  <div className="callout callout-error">{turn.error}</div>
                )}
              </div>
            );
          })
        )}
        <div ref={messagesEndRef} />
      </div>

      <div className="drawer-composer">
        <textarea
          ref={textareaRef}
          className="textarea"
          style={{ minHeight: 68, maxHeight: 160, resize: "vertical" }}
          placeholder={
            messages.length > 0
              ? "Reply to continue the conversation… (Enter to send, Shift+Enter for newline)"
              : "Ask anything about your Gmail & Yahoo Mail…"
          }
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          onKeyDown={(e) => {
            if (
              (e.key === "Enter" && !e.shiftKey) ||
              ((e.ctrlKey || e.metaKey) && e.key === "Enter")
            ) {
              e.preventDefault();
              runPrompt(prompt);
            }
          }}
        />
        <div className="drawer-composer-row">
          <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
            {conversationId
              ? "Conversation active"
              : "Enter to send · Shift+Enter newline"}
          </span>
          {busy ? (
            <button
              className="btn btn-sm btn-stop"
              disabled={!activeRequestId}
              onClick={handleStop}
            >
              <Square size={12} />
              Stop
            </button>
          ) : (
            <button
              className="btn btn-primary btn-sm"
              disabled={!prompt.trim()}
              onClick={() => runPrompt(prompt)}
            >
              <Send size={12} />
              Send
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
