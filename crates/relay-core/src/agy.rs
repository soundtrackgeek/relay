use crate::error::{RelayError, Result};
use crate::models::AgyStatus;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const AGY_SESSION_SETTINGS: &str =
    r#"{"toolPermission":"request-review","permissions":{"allow":["mcp(relay/*)"]}}"#;

#[derive(Debug, serde::Deserialize)]
struct AgyJsonEnvelope {
    #[serde(default)]
    status: String,
    #[serde(default)]
    response: String,
    #[serde(default)]
    error: String,
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn new_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn find_agy_path(configured: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(p);
        if path.exists() {
            return Some(path);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        let names: &[&str] = if cfg!(windows) {
            &["agy.exe", "agy.cmd", "agy"]
        } else {
            &["agy"]
        };
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let candidate = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn find_relay_cli_path() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "relay-cli.exe"
    } else {
        "relay-cli"
    };

    if let Ok(curr_exe) = std::env::current_exe() {
        let file_name = curr_exe
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if file_name.eq_ignore_ascii_case(exe_name) {
            return Some(curr_exe);
        }
        if let Some(dir) = curr_exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return Some(sibling);
            }
            // In dev, `relay.exe` may sit in `target/debug/` right next to `relay-cli.exe`,
            // or in workspace `target/release/`.
            if let Some(parent) = dir.parent() {
                let rel = parent.join("release").join(exe_name);
                if rel.is_file() {
                    return Some(rel);
                }
                let dbg = parent.join("debug").join(exe_name);
                if dbg.is_file() {
                    return Some(dbg);
                }
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn mcp_config_snippet(relay_cli_path: &Path) -> String {
    let cli_str = relay_cli_path.to_string_lossy().replace('\\', "\\\\");
    format!(
        "{{\n  \"mcpServers\": {{\n    \"relay\": {{\n      \"command\": \"{cli_str}\",\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
    )
}

pub fn mcp_add_command(relay_cli_path: &Path) -> String {
    let cli_str = relay_cli_path.to_string_lossy();
    if cli_str.contains(' ') {
        format!("agy mcp add relay \"{cli_str}\" mcp")
    } else {
        format!("agy mcp add relay {cli_str} mcp")
    }
}

pub fn detect_agy(configured_agy_path: Option<&str>) -> AgyStatus {
    let agy_path = find_agy_path(configured_agy_path);
    let cli_path = find_relay_cli_path();
    let display_cli = cli_path
        .clone()
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "relay-cli.exe" } else { "relay-cli" }));

    let mut agy_version = None;
    let mut mcp_registered = false;

    if let Some(ref bin) = agy_path {
        if let Ok(output) = new_command(bin).arg("--version").output() {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !text.is_empty() {
                    agy_version = Some(text);
                }
            }
        }
        if let Ok(output) = new_command(bin).args(["mcp", "list"]).output() {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            mcp_registered = combined
                .lines()
                .any(|line| {
                    let lower = line.trim().to_ascii_lowercase();
                    lower == "relay"
                        || lower.starts_with("relay ")
                        || lower.starts_with("relay\t")
                        || lower.starts_with("relay:")
                        || lower.contains("\"relay\"")
                });
        }
    }

    AgyStatus {
        installed: agy_path.is_some(),
        agy_path: agy_path.map(|p| p.to_string_lossy().into_owned()),
        agy_version,
        relay_cli_path: cli_path.map(|p| p.to_string_lossy().into_owned()),
        mcp_registered,
        mcp_add_command: mcp_add_command(&display_cli),
        mcp_config_snippet: mcp_config_snippet(&display_cli),
    }
}

pub fn register_relay_mcp_in_agy(
    agy_path: Option<&Path>,
    relay_cli_path: &Path,
) -> Result<String> {
    let agy_bin = agy_path
        .map(PathBuf::from)
        .or_else(|| find_agy_path(None))
        .ok_or_else(|| {
            RelayError::ExternalTool(
                "Could not find 'agy' CLI on PATH. Install Antigravity CLI or set agy_path in settings."
                    .to_string(),
            )
        })?;

    let cli_str = relay_cli_path.to_string_lossy();
    let output = new_command(&agy_bin)
        .args(["mcp", "add", "relay", &cli_str, "mcp"])
        .output()
        .map_err(|e| RelayError::ExternalTool(format!("Failed to execute agy: {e}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        return Err(RelayError::ExternalTool(format!(
            "agy mcp add failed: {}",
            if !stderr.is_empty() { stderr } else { stdout }
        )));
    }

    Ok(if !stdout.is_empty() {
        stdout
    } else if !stderr.is_empty() {
        stderr
    } else {
        format!("Registered 'relay' MCP server in agy using {cli_str}")
    })
}

pub fn ask_agy(
    prompt: &str,
    model: Option<&str>,
    configured_agy_path: Option<&str>,
) -> Result<String> {
    let agy_bin = find_agy_path(configured_agy_path).ok_or_else(|| {
        RelayError::ExternalTool(
            "Could not find 'agy' CLI. Install Antigravity CLI or set agy_path in Settings."
                .to_string(),
        )
    })?;

    let mut cmd = new_command(&agy_bin);
    cmd.stdin(Stdio::null());
    cmd.args([
        "-p",
        prompt,
        "--output-format",
        "json",
        "--disable-slash-commands",
        "--settings",
        AGY_SESSION_SETTINGS,
    ]);
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--model", m]);
    }

    let output = cmd
        .output()
        .map_err(|e| RelayError::ExternalTool(format!("Failed to run agy: {e}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    parse_agy_output(output.status.code(), output.status.success(), &stdout, &stderr)
}

fn parse_json_envelope(stdout_trimmed: &str) -> Option<AgyJsonEnvelope> {
    if let Ok(env) = serde_json::from_str::<AgyJsonEnvelope>(stdout_trimmed) {
        return Some(env);
    }
    stdout_trimmed
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .find_map(|line| serde_json::from_str::<AgyJsonEnvelope>(line).ok())
}

fn parse_agy_output(
    exit_code: Option<i32>,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> Result<String> {
    let stdout_trimmed = stdout.trim();
    let stderr_trimmed = stderr.trim();

    if let Some(env) = parse_json_envelope(stdout_trimmed) {
        let status = env.status.trim();
        let response = env.response.trim();
        let error = env.error.trim();

        if success && status.eq_ignore_ascii_case("SUCCESS") {
            if !response.is_empty() {
                return Ok(response.to_string());
            }
            let detail = if !error.is_empty() {
                error
            } else if !stderr_trimmed.is_empty() {
                stderr_trimmed
            } else {
                "agy completed without returning a response."
            };
            return Err(RelayError::ExternalTool(format!(
                "agy returned no response: {detail}"
            )));
        }

        let detail = if !error.is_empty() {
            error
        } else if !stderr_trimmed.is_empty() {
            stderr_trimmed
        } else if !response.is_empty() {
            response
        } else {
            "No diagnostic output."
        };

        let mut msg = String::from("agy failed");
        if !status.is_empty() {
            msg.push_str(&format!(" (status {status}"));
            if !success || detail == "No diagnostic output." {
                msg.push_str(&format!(", exit {exit_code:?}"));
            }
            msg.push(')');
        } else if !success || detail == "No diagnostic output." {
            msg.push_str(&format!(" (exit {exit_code:?})"));
        }
        msg.push_str(&format!(": {detail}"));
        return Err(RelayError::ExternalTool(msg));
    }

    if !success {
        return Err(RelayError::ExternalTool(format!(
            "agy returned exit status {exit_code:?}: {}",
            if !stderr_trimmed.is_empty() {
                stderr_trimmed
            } else {
                stdout_trimmed
            }
        )));
    }

    if !stdout_trimmed.is_empty() {
        return Ok(stdout_trimmed.to_string());
    }

    if !stderr_trimmed.is_empty() {
        return Err(RelayError::ExternalTool(format!(
            "agy returned no response. Diagnostics:\n{stderr_trimmed}"
        )));
    }

    Err(RelayError::ExternalTool(
        "agy returned an empty response. Make sure you are signed in to agy (`agy login --status`) and Relay MCP is registered."
            .to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::parse_agy_output;

    #[test]
    fn parses_success_json_envelope() {
        let stdout = r#"{"conversation_id":"abc","status":"SUCCESS","response":"  Hello from agy!\n  "}"#;
        let result = parse_agy_output(Some(0), true, stdout, "").unwrap();
        assert_eq!(result, "Hello from agy!");
    }

    #[test]
    fn surfaces_canceled_json_envelope_with_exit_zero_and_stderr() {
        let stdout = r#"{"status":"CANCELED","response":"","error":""}"#;
        let stderr = "permission check failed for mcp \"relay/list_folders\"";
        let err = parse_agy_output(Some(0), true, stdout, stderr)
            .unwrap_err()
            .to_string();
        assert!(err.contains("CANCELED"), "unexpected error: {err}");
        assert!(err.contains("list_folders"), "unexpected error: {err}");
    }

    #[test]
    fn extracts_error_from_error_json_envelope() {
        let stdout = r#"{"status":"ERROR","response":"","error":"invalid model selection"}"#;
        let err = parse_agy_output(Some(1), false, stdout, "noisy stderr")
            .unwrap_err()
            .to_string();
        assert!(err.contains("ERROR"), "unexpected error: {err}");
        assert!(
            err.contains("invalid model selection"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn rejects_success_json_envelope_with_empty_response_and_stderr() {
        let stdout = r#"{"status":"SUCCESS","response":"   "}"#;
        let stderr = "soft-denied tool call";
        let err = parse_agy_output(Some(0), true, stdout, stderr)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("soft-denied tool call"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn falls_back_to_plain_text_stdout_on_success() {
        let result = parse_agy_output(Some(0), true, "Plain text answer\n", "").unwrap();
        assert_eq!(result, "Plain text answer");
    }

    #[test]
    fn rejects_empty_stdout_with_exit_zero_and_stderr() {
        let err = parse_agy_output(Some(0), true, "", "auth expired")
            .unwrap_err()
            .to_string();
        assert!(err.contains("auth expired"), "unexpected error: {err}");
    }

    #[test]
    fn rejects_completely_empty_output_with_exit_zero() {
        let err = parse_agy_output(Some(0), true, "   \n", "")
            .unwrap_err()
            .to_string();
        assert!(err.contains("agy login --status"), "unexpected error: {err}");
    }
}
