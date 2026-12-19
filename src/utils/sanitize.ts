import DOMPurify from "dompurify";

export function buildSafeEmailSrcDoc(html: string, isDark: boolean): string {
  const sanitized = DOMPurify.sanitize(html, {
    FORBID_TAGS: ["script", "iframe", "object", "embed", "form", "input", "button"],
    FORBID_ATTR: ["onerror", "onload", "onclick", "onmouseover", "onfocus"],
    USE_PROFILES: { html: true },
  });

  const bg = isDark ? "#11131a" : "#ffffff";
  const fg = isDark ? "#e5e7eb" : "#1f2937";
  const link = isDark ? "#818cf8" : "#4f46e5";
  const border = isDark ? "#2d3345" : "#e5e7eb";

  return `<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <base target="_blank" />
  <style>
    html, body {
      margin: 0;
      padding: 16px 20px;
      background: ${bg};
      color: ${fg};
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, sans-serif;
      font-size: 14px;
      line-height: 1.55;
      word-break: break-word;
    }
    a { color: ${link}; }
    img { max-width: 100%; height: auto; }
    pre, code {
      background: ${isDark ? "#1a1f2c" : "#f3f4f6"};
      border-radius: 4px;
      padding: 2px 5px;
      font-size: 13px;
      overflow-x: auto;
    }
    blockquote {
      margin: 12px 0;
      padding-left: 12px;
      border-left: 3px solid ${border};
      opacity: 0.82;
    }
    table { max-width: 100%; border-collapse: collapse; }
  </style>
</head>
<body>${sanitized}</body>
</html>`;
}
