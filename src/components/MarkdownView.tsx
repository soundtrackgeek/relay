import { type MouseEvent, useMemo } from "react";
import DOMPurify from "dompurify";
import { marked } from "marked";
import { api } from "../api/tauri";

interface MarkdownViewProps {
  content: string;
}

export function MarkdownView({ content }: MarkdownViewProps) {
  const safeHtml = useMemo(() => {
    const rawHtml = marked.parse(content, {
      async: false,
      gfm: true,
      breaks: true,
    }) as string;
    return DOMPurify.sanitize(rawHtml, {
      USE_PROFILES: { html: true },
    });
  }, [content]);

  const handleClick = (e: MouseEvent<HTMLDivElement>) => {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor) return;
    const href = anchor.getAttribute("href");
    if (!href) return;
    if (/^(https?:\/\/|mailto:)/i.test(href)) {
      e.preventDefault();
      api.openExternal(href).catch(() => {});
    }
  };

  return (
    <div
      className="markdown-view"
      onClick={handleClick}
      dangerouslySetInnerHTML={{ __html: safeHtml }}
    />
  );
}
