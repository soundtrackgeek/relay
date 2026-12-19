import { useState } from "react";
import { Send, Sparkles, X } from "lucide-react";
import { api } from "../api/tauri";
import { MarkdownView } from "./MarkdownView";

interface AiDrawerProps {
  defaultModel: string | null;
  onClose: () => void;
}

const QUICK_PROMPTS = [
  "Use Relay MCP to summarize my unread emails by priority and action items.",
  "Search my Relay inbox for recent bills, invoices, or receipts and list amounts and due dates.",
  "Find unread emails that look like they need a reply from me and suggest brief replies.",
];

export function AiDrawer({ defaultModel, onClose }: AiDrawerProps) {
  const [prompt, setPrompt] = useState("");
  const [response, setResponse] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const runPrompt = async (text: string) => {
    const trimmed = text.trim();
    if (!trimmed) return;
    setPrompt(trimmed);
    setBusy(true);
    setError(null);
    setResponse(null);
    try {
      const reply = await api.askAgy(trimmed);
      setResponse(reply || "(No response returned by agy)");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="drawer-overlay">
      <div className="drawer-header">
        <div style={{ display: "flex", alignItems: "center", gap: 8, fontWeight: 650 }}>
          <Sparkles size={15} style={{ color: "var(--accent)" }} />
          Ask agy
          <span
            className="provider-pill"
            style={{ fontSize: 11, fontWeight: 500 }}
            title="Active agy model (change in Settings → AI & MCP)"
          >
            {defaultModel || "agy default"}
          </span>
        </div>
        <button className="icon-btn" onClick={onClose} aria-label="Close">
          <X size={16} />
        </button>
      </div>

      <div className="drawer-body">
        <div className="callout">
          Runs <code>agy -p</code>
          {defaultModel ? (
            <>
              {" "}
              with <code>--model {defaultModel}</code>
            </>
          ) : null}{" "}
          using your Antigravity subscription and Relay&apos;s local MCP server. Make sure Relay
          MCP is registered in Settings &rarr; AI &amp; MCP.
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          {QUICK_PROMPTS.map((qp) => (
            <button
              key={qp}
              className="btn btn-sm"
              style={{ justifyContent: "flex-start", textAlign: "left", fontWeight: 450 }}
              disabled={busy}
              onClick={() => runPrompt(qp)}
            >
              {qp}
            </button>
          ))}
        </div>

        <div className="field">
          <label>Prompt</label>
          <textarea
            className="textarea"
            style={{ minHeight: 90 }}
            placeholder="Ask anything about your Gmail & Yahoo Mail…"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                runPrompt(prompt);
              }
            }}
          />
          <button
            className="btn btn-primary"
            disabled={busy || !prompt.trim()}
            onClick={() => runPrompt(prompt)}
          >
            <Send size={13} />
            {busy ? "Querying agy…" : "Ask agy"}
          </button>
        </div>

        {error && <div className="callout callout-error">{error}</div>}
        {response && (
          <div className="drawer-response">
            <MarkdownView content={response} />
          </div>
        )}
      </div>
    </div>
  );
}
