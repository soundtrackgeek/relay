use crate::error::{RelayError, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GMAIL_SCOPE: &str = "https://mail.google.com/ email";

#[derive(Debug, Clone)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
}

pub fn build_xoauth2_string(email: &str, access_token: &str) -> String {
    format!("user={email}\x01auth=Bearer {access_token}\x01\x01")
}

/// Runs a local loopback PKCE OAuth2 flow for Gmail and returns tokens.
/// `on_auth_url` is called with the consent URL so callers can open the user's browser.
pub async fn run_gmail_oauth_flow<F>(
    client_id: &str,
    client_secret: Option<&str>,
    login_hint: Option<&str>,
    on_auth_url: F,
) -> Result<OAuthTokens>
where
    F: FnOnce(&str) -> Result<()>,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| RelayError::Auth(format!("Failed to bind local OAuth callback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| RelayError::Auth(format!("Failed to read callback port: {e}")))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let mut verifier_bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut verifier_bytes);
    let code_verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));

    let mut state_bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut state_bytes);
    let state = URL_SAFE_NO_PAD.encode(state_bytes);

    let mut auth_url = Url::parse(GOOGLE_AUTH_URL)
        .map_err(|e| RelayError::Auth(format!("Invalid OAuth URL: {e}")))?;
    {
        let mut q = auth_url.query_pairs_mut();
        q.append_pair("client_id", client_id.trim());
        q.append_pair("redirect_uri", &redirect_uri);
        q.append_pair("response_type", "code");
        q.append_pair("scope", GMAIL_SCOPE);
        q.append_pair("access_type", "offline");
        q.append_pair("prompt", "consent");
        q.append_pair("code_challenge", &challenge);
        q.append_pair("code_challenge_method", "S256");
        q.append_pair("state", &state);
        if let Some(hint) = login_hint.map(str::trim).filter(|s| !s.is_empty()) {
            q.append_pair("login_hint", hint);
        }
    }

    on_auth_url(auth_url.as_str())?;

    let (mut stream, _) = tokio::time::timeout(
        std::time::Duration::from_secs(180),
        listener.accept(),
    )
    .await
    .map_err(|_| RelayError::Auth("OAuth2 login timed out after 3 minutes.".to_string()))?
    .map_err(|e| RelayError::Auth(format!("OAuth callback accept failed: {e}")))?;

    let mut buf = [0u8; 4096];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|e| RelayError::Auth(format!("Failed reading OAuth callback: {e}")))?;
    let request = String::from_utf8_lossy(&buf[..n]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or_else(|| RelayError::Auth("Malformed OAuth callback HTTP request.".to_string()))?;

    let parsed = Url::parse(&format!("http://127.0.0.1:{port}{path}"))
        .map_err(|e| RelayError::Auth(format!("Invalid callback URL: {e}")))?;

    let mut code = None;
    let mut returned_state = None;
    let mut error = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => returned_state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }

    let ok_html = "<html><body style=\"font-family:system-ui;padding:40px;text-align:center\"><h2>Relay connected</h2><p>You can close this browser tab and return to Relay.</p></body></html>";
    let err_html = "<html><body style=\"font-family:system-ui;padding:40px;text-align:center\"><h2>Authorization failed</h2><p>Please return to Relay and try again.</p></body></html>";

    if let Some(err) = error {
        let resp = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{err_html}",
            err_html.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        return Err(RelayError::Auth(format!("Google OAuth error: {err}")));
    }

    if returned_state.as_deref() != Some(state.as_str()) {
        let resp = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{err_html}",
            err_html.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        return Err(RelayError::Auth("OAuth state mismatch.".to_string()));
    }

    let auth_code =
        code.ok_or_else(|| RelayError::Auth("No authorization code received.".to_string()))?;

    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{ok_html}",
        ok_html.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;

    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", auth_code.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("client_id", client_id.trim()),
        ("code_verifier", code_verifier.as_str()),
    ];
    if let Some(cs) = client_secret.map(str::trim).filter(|s| !s.is_empty()) {
        form.push(("client_secret", cs));
    }

    let client = reqwest::Client::new();
    let res = client.post(GOOGLE_TOKEN_URL).form(&form).send().await?;
    if !res.status().is_success() {
        let body = res.text().await.unwrap_or_default();
        return Err(RelayError::Auth(format!(
            "Google token exchange failed: {body}"
        )));
    }

    let tokens: TokenResponse = res.json().await?;
    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
    })
}

pub async fn refresh_gmail_access_token(
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
) -> Result<String> {
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("client_id", client_id.trim()),
        ("refresh_token", refresh_token.trim()),
    ];
    if let Some(cs) = client_secret.map(str::trim).filter(|s| !s.is_empty()) {
        form.push(("client_secret", cs));
    }
    let client = reqwest::Client::new();
    let res = client.post(GOOGLE_TOKEN_URL).form(&form).send().await?;
    if !res.status().is_success() {
        let body = res.text().await.unwrap_or_default();
        return Err(RelayError::Auth(format!(
            "Failed to refresh Gmail access token: {body}"
        )));
    }
    let tokens: TokenResponse = res.json().await?;
    Ok(tokens.access_token)
}
