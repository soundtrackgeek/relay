use crate::db::AttachmentMetaInput;
use crate::models::AttachmentData;
use chrono::{DateTime, Utc};
use mail_parser::{AddressList, MessageParser, TextList};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub struct ParsedEmail {
    pub subject: String,
    pub from_name: String,
    pub from_email: String,
    pub to_addrs: Vec<String>,
    pub cc_addrs: Vec<String>,
    pub reply_to: Option<String>,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_id: String,
    pub date_ts: i64,
    pub date_iso: String,
    pub body_text: String,
    pub body_html: Option<String>,
    pub snippet: String,
    pub attachments: Vec<AttachmentMetaInput>,
}

pub fn parse_raw_email(raw: &[u8]) -> ParsedEmail {
    let parser = MessageParser::default();
    let Some(msg) = parser.parse(raw) else {
        let now = Utc::now();
        return ParsedEmail {
            subject: "(Unparseable message)".to_string(),
            from_name: String::new(),
            from_email: String::new(),
            to_addrs: vec![],
            cc_addrs: vec![],
            reply_to: None,
            message_id_header: None,
            in_reply_to: None,
            references_header: None,
            thread_id: hash_string(&format!("raw-{}", raw.len())),
            date_ts: now.timestamp(),
            date_iso: now.to_rfc3339(),
            body_text: String::from_utf8_lossy(raw).into_owned(),
            body_html: None,
            snippet: String::new(),
            attachments: vec![],
        };
    };

    let subject = msg.subject().unwrap_or("(No subject)").to_string();
    let (from_name, from_email) = extract_first_sender(msg.from());
    let to_addrs = extract_addresses(msg.to());
    let cc_addrs = extract_addresses(msg.cc());
    let reply_to = extract_addresses(msg.reply_to()).into_iter().next();

    let message_id_header = msg.message_id().map(normalize_msg_id);
    let in_reply_to = text_list_to_vec(msg.in_reply_to()).into_iter().next();
    let references_vec = text_list_to_vec(msg.references());
    let references_header = if references_vec.is_empty() {
        None
    } else {
        Some(references_vec.join(" "))
    };

    let thread_id = if let Some(first_ref) = references_vec.first() {
        hash_string(first_ref)
    } else if let Some(ref irt) = in_reply_to {
        hash_string(irt)
    } else if let Some(ref mid) = message_id_header {
        hash_string(mid)
    } else {
        hash_string(&normalize_subject(&subject))
    };

    let (date_ts, date_iso) = if let Some(dt) = msg.date() {
        let ts = dt.to_timestamp();
        let iso = DateTime::<Utc>::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        (ts, iso)
    } else {
        let now = Utc::now();
        (now.timestamp(), now.to_rfc3339())
    };

    let body_html = msg.body_html(0).map(|s| s.into_owned());
    let raw_text = msg.body_text(0).map(|s| s.into_owned());
    let body_text = match (raw_text, body_html.as_deref()) {
        (Some(t), _) if !t.trim().is_empty() => t,
        (_, Some(h)) => html_to_plain_text(h),
        (Some(t), None) => t,
        (None, None) => String::new(),
    };

    let snippet = make_snippet(&body_text, 200);

    let mut attachments = Vec::new();
    for (idx, part) in msg.attachments().enumerate() {
        let filename = part
            .attachment_name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("attachment-{}", idx + 1));
        let content_type = part
            .content_type()
            .map(|ct| {
                if let Some(sub) = ct.subtype() {
                    format!("{}/{sub}", ct.ctype())
                } else {
                    ct.ctype().to_string()
                }
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let is_inline = part
            .content_disposition()
            .map(|cd| cd.ctype().eq_ignore_ascii_case("inline"))
            .unwrap_or(false)
            && part.content_id().is_some();
        attachments.push(AttachmentMetaInput {
            part_index: idx,
            filename,
            content_type,
            size_bytes: part.decoded().len() as u64,
            content_id: part.content_id().map(|s| s.to_string()),
            is_inline,
        });
    }

    ParsedEmail {
        subject,
        from_name,
        from_email,
        to_addrs,
        cc_addrs,
        reply_to,
        message_id_header,
        in_reply_to,
        references_header,
        thread_id,
        date_ts,
        date_iso,
        body_text,
        body_html,
        snippet,
        attachments,
    }
}

pub fn extract_attachment_bytes(raw: &[u8], part_index: usize) -> Option<AttachmentData> {
    let parser = MessageParser::default();
    let msg = parser.parse(raw)?;
    let part = msg.attachments().nth(part_index)?;
    let filename = part
        .attachment_name()
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("attachment-{}", part_index + 1));
    let content_type = part
        .content_type()
        .map(|ct| {
            if let Some(sub) = ct.subtype() {
                format!("{}/{sub}", ct.ctype())
            } else {
                ct.ctype().to_string()
            }
        })
        .unwrap_or_else(|| "application/octet-stream".to_string());
    Some(AttachmentData {
        filename,
        content_type,
        bytes: part.decoded().into_owned(),
    })
}

pub fn html_to_plain_text(html: &str) -> String {
    // Strip <script> and <style> blocks first (case-insensitive).
    let without_blocks = strip_tag_block(&strip_tag_block(html, "style"), "script");

    // Convert common block-level tags to newlines before stripping tags.
    let mut with_breaks = String::with_capacity(without_blocks.len());
    let lower = without_blocks.to_ascii_lowercase();
    let bytes = without_blocks.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = lower[i..].find('>') {
                let tag_raw = &lower[i + 1..i + rel_end];
                let tag = tag_raw.trim();
                let is_break = tag.starts_with("br")
                    || tag.starts_with("/p")
                    || tag.starts_with("/div")
                    || tag.starts_with("/li")
                    || tag.starts_with("/tr")
                    || tag.starts_with("/h1")
                    || tag.starts_with("/h2")
                    || tag.starts_with("/h3")
                    || tag.starts_with("/h4")
                    || tag.starts_with("hr");
                if is_break {
                    with_breaks.push('\n');
                } else if tag.starts_with("li") {
                    with_breaks.push_str("\n• ");
                } else if tag.starts_with("/td") {
                    with_breaks.push(' ');
                }
                i += rel_end + 1;
                continue;
            }
        }
        // Copy UTF-8 character safely
        if let Some(ch) = without_blocks[i..].chars().next() {
            with_breaks.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    let decoded = decode_html_entities(&with_breaks);
    // Collapse excess blank lines and horizontal whitespace.
    let mut lines = Vec::new();
    let mut blank_run = 0;
    for line in decoded.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            blank_run = 0;
            lines.push(collapsed);
        }
    }
    lines.join("\n").trim().to_string()
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}");
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let mut cursor = 0;

    while let Some(rel_start) = lower[cursor..].find(&open_pat) {
        let start = cursor + rel_start;
        out.push_str(&input[cursor..start]);
        if let Some(rel_close) = lower[start..].find(&close_pat) {
            let close_pos = start + rel_close;
            if let Some(rel_end) = lower[close_pos..].find('>') {
                cursor = close_pos + rel_end + 1;
                continue;
            }
        }
        // Unclosed tag: drop remainder.
        cursor = input.len();
        break;
    }
    if cursor < input.len() {
        out.push_str(&input[cursor..]);
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
}

fn make_snippet(text: &str, max_chars: usize) -> String {
    let single_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", taken.trim_end())
    } else {
        taken
    }
}

fn extract_first_sender(addr: Option<AddressList<'_>>) -> (String, String) {
    if let Some(first) = addr.and_then(|a| a.first()) {
        let email = first.address().unwrap_or("").to_string();
        let name = first
            .name()
            .map(|n| n.to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| email.clone());
        (name, email)
    } else {
        (String::new(), String::new())
    }
}

fn extract_addresses(addr: Option<AddressList<'_>>) -> Vec<String> {
    let Some(address) = addr else {
        return Vec::new();
    };
    address
        .mailboxes()
        .filter_map(|item| {
            let email = item.address()?.trim();
            if email.is_empty() {
                return None;
            }
            if let Some(name) = item.name().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                if name.eq_ignore_ascii_case(email) {
                    Some(email.to_string())
                } else {
                    Some(format!("{name} <{email}>"))
                }
            } else {
                Some(email.to_string())
            }
        })
        .collect()
}

fn text_list_to_vec(value: Option<TextList<'_>>) -> Vec<String> {
    let Some(list) = value else {
        return Vec::new();
    };
    list.iter()
        .flat_map(|s| s.split_whitespace())
        .map(normalize_msg_id)
        .filter(|x| !x.is_empty())
        .collect()
}

fn normalize_msg_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let inner = trimmed.trim_start_matches('<').trim_end_matches('>');
    if inner.is_empty() {
        String::new()
    } else {
        format!("<{inner}>")
    }
}

fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim().to_lowercase();
    loop {
        if let Some(rest) = s.strip_prefix("re:") {
            s = rest.trim().to_string();
        } else if let Some(rest) = s.strip_prefix("fwd:") {
            s = rest.trim().to_string();
        } else if let Some(rest) = s.strip_prefix("fw:") {
            s = rest.trim().to_string();
        } else {
            break;
        }
    }
    s
}

fn hash_string(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_threading_headers() {
        let raw = b"From: Alice <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Re: Sprint Plan\r\n\
Message-ID: <msg-2@example.com>\r\n\
In-Reply-To: <msg-1@example.com>\r\n\
References: <root@example.com> <msg-1@example.com>\r\n\
Date: Mon, 14 Nov 2023 12:00:00 +0000\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Looks great, let's ship it!\r\n";

        let parsed = parse_raw_email(raw);
        assert_eq!(parsed.subject, "Re: Sprint Plan");
        assert_eq!(parsed.from_name, "Alice");
        assert_eq!(parsed.from_email, "alice@example.com");
        assert_eq!(parsed.to_addrs, vec!["Bob <bob@example.com>"]);
        assert_eq!(parsed.message_id_header.as_deref(), Some("<msg-2@example.com>"));
        assert_eq!(parsed.in_reply_to.as_deref(), Some("<msg-1@example.com>"));
        assert_eq!(parsed.thread_id, hash_string("<root@example.com>"));
        assert!(parsed.body_text.contains("let's ship it"));
    }

    #[test]
    fn converts_html_only_email_to_plain_text() {
        let raw = b"From: Store <news@store.com>\r\n\
To: me@gmail.com\r\n\
Subject: Order Ready\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<html><head><style>body{color:red;}</style></head>\
<body><h1>Order #42</h1><p>Ready for &amp; pickup.</p><script>alert(1)</script></body></html>";

        let parsed = parse_raw_email(raw);
        assert!(parsed.body_html.is_some());
        assert!(parsed.body_text.contains("Order #42"));
        assert!(parsed.body_text.contains("Ready for & pickup."));
        assert!(!parsed.body_text.contains("alert(1)"));
        assert!(!parsed.body_text.contains("color:red"));
    }

    #[test]
    fn parses_multipart_attachment() {
        let raw = b"From: Sender <s@example.com>\r\n\
To: r@example.com\r\n\
Subject: Report\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"BND\"\r\n\
\r\n\
--BND\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
See attached.\r\n\
--BND\r\n\
Content-Type: text/plain; name=\"notes.txt\"\r\n\
Content-Disposition: attachment; filename=\"notes.txt\"\r\n\
\r\n\
hello attachment\r\n\
--BND--\r\n";

        let parsed = parse_raw_email(raw);
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].filename, "notes.txt");
        let extracted = extract_attachment_bytes(raw, 0).unwrap();
        assert_eq!(extracted.filename, "notes.txt");
        assert!(String::from_utf8_lossy(&extracted.bytes).contains("hello attachment"));
    }
}
