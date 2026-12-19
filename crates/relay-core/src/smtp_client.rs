use crate::error::{RelayError, Result};
use crate::models::{Account, AuthMethod, SendEmailInput};
use lettre::message::{header, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

pub async fn send_smtp_email(
    account: &Account,
    secret: &str,
    input: &SendEmailInput,
) -> Result<Vec<u8>> {
    if input.to_addrs.is_empty() {
        return Err(RelayError::InvalidInput(
            "At least one recipient ('to') is required.".to_string(),
        ));
    }

    let from_mb = if account.display_name.trim().is_empty()
        || account.display_name.eq_ignore_ascii_case(&account.email)
    {
        account
            .email
            .parse::<Mailbox>()
            .map_err(|e| RelayError::InvalidInput(format!("Invalid sender email: {e}")))?
    } else {
        format!("{} <{}>", account.display_name.trim(), account.email.trim())
            .parse::<Mailbox>()
            .map_err(|e| RelayError::InvalidInput(format!("Invalid sender mailbox: {e}")))?
    };

    let mut builder = Message::builder().from(from_mb).subject(&input.subject);

    for addr in &input.to_addrs {
        let mb = addr
            .trim()
            .parse::<Mailbox>()
            .map_err(|e| RelayError::InvalidInput(format!("Invalid 'To' address '{addr}': {e}")))?;
        builder = builder.to(mb);
    }
    for addr in &input.cc_addrs {
        if addr.trim().is_empty() {
            continue;
        }
        let mb = addr
            .trim()
            .parse::<Mailbox>()
            .map_err(|e| RelayError::InvalidInput(format!("Invalid 'Cc' address '{addr}': {e}")))?;
        builder = builder.cc(mb);
    }
    for addr in &input.bcc_addrs {
        if addr.trim().is_empty() {
            continue;
        }
        let mb = addr
            .trim()
            .parse::<Mailbox>()
            .map_err(|e| {
                RelayError::InvalidInput(format!("Invalid 'Bcc' address '{addr}': {e}"))
            })?;
        builder = builder.bcc(mb);
    }

    if let Some(ref irt) = input.in_reply_to {
        let trimmed = irt.trim();
        if !trimmed.is_empty() {
            builder = builder.in_reply_to(trimmed.to_string());
        }
    }
    if let Some(ref refs) = input.references_header {
        let trimmed = refs.trim();
        if !trimmed.is_empty() {
            builder = builder.references(trimmed.to_string());
        }
    }

    let message = if let Some(ref html) = input.body_html {
        builder
            .multipart(
                MultiPart::alternative()
                    .singlepart(
                        SinglePart::builder()
                            .header(header::ContentType::TEXT_PLAIN)
                            .body(input.body_text.clone()),
                    )
                    .singlepart(
                        SinglePart::builder()
                            .header(header::ContentType::TEXT_HTML)
                            .body(html.clone()),
                    ),
            )
            .map_err(|e| RelayError::Smtp(format!("Failed to compose MIME message: {e}")))?
    } else {
        builder
            .body(input.body_text.clone())
            .map_err(|e| RelayError::Smtp(format!("Failed to compose message: {e}")))?
    };

    let raw_bytes = message.formatted();

    let mut transport_builder = if account.smtp_use_ssl || account.smtp_port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&account.smtp_host)
            .map_err(|e| RelayError::Smtp(format!("Invalid SMTP host '{}': {e}", account.smtp_host)))?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&account.smtp_host)
            .map_err(|e| RelayError::Smtp(format!("Invalid SMTP host '{}': {e}", account.smtp_host)))?
    }
    .port(account.smtp_port)
    .credentials(Credentials::new(account.email.clone(), secret.to_string()));

    if account.auth_method == AuthMethod::OAuth2 {
        transport_builder = transport_builder.authentication(vec![Mechanism::Xoauth2]);
    }

    let mailer = transport_builder.build();
    mailer
        .send(message)
        .await
        .map_err(|e| RelayError::Smtp(format!("SMTP send failed: {e}")))?;

    Ok(raw_bytes)
}
