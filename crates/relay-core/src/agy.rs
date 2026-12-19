use crate::error::{RelayError, Result};
use crate::models::{AgyChatReply, AgyStatus, AgyStreamEvent};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const AGY_SESSION_SETTINGS: &str =
    r#"{"toolPermission":"request-review","permissions":{"allow":["mcp(relay/*)"]}}"#;

#[derive(Clone, Default)]
pub struct AgyCancelHandle {
    cancelled: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl AgyCancelHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.child.lock() {
            if let Some(ref mut child) = *guard {
                let _ = child.kill();
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn attach(&self, mut child: Child) -> bool {
        if self.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        if let Ok(mut guard) = self.child.lock() {
            if self.is_cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
            *guard = Some(child);
            true
        } else {
            let _ = child.kill();
            false
        }
    }

    pub fn take_child(&self) -> Option<Child> {
        self.child.lock().ok().and_then(|mut g| g.take())
    }
}

#[derive(Debug, Clone)]
struct AgyStreamResult {
    conversation_id: Option<String>,
    status: String,
    response: String,
    error: String,
    duration_seconds: Option<f64>,
}

#[derive(Debug, Clone)]
enum ParsedStreamEvent {
    Init {
        conversation_id: String,
        model: Option<String>,
    },
    ToolUpdate {
        step_index: u64,
        state: String,
        tool_name: String,
        label: String,
        duration_seconds: Option<f64>,
        error: Option<String>,
    },
    TextDelta {
        step_index: Option<u64>,
        delta: String,
    },
    Result(AgyStreamResult),
}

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

pub fn ask_agy_streaming<F>(
    prompt: &str,
    model: Option<&str>,
    conversation_id: Option<&str>,
    configured_agy_path: Option<&str>,
    request_id: &str,
    cancel: Option<AgyCancelHandle>,
    mut on_event: F,
) -> Result<AgyChatReply>
where
    F: FnMut(AgyStreamEvent),
{
    let agy_bin = find_agy_path(configured_agy_path).ok_or_else(|| {
        RelayError::ExternalTool(
            "Could not find 'agy' CLI. Install Antigravity CLI or set agy_path in Settings."
                .to_string(),
        )
    })?;

    let mut cmd = new_command(&agy_bin);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.args([
        "-p",
        prompt,
        "--output-format",
        "stream-json",
        "--disable-slash-commands",
        "--settings",
        AGY_SESSION_SETTINGS,
    ]);
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--model", m]);
    }
    if let Some(cid) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--conversation", cid]);
    }

    on_event(AgyStreamEvent::Status {
        request_id: request_id.to_string(),
        message: "Starting agy…".to_string(),
    });

    let mut child = cmd
        .spawn()
        .map_err(|e| RelayError::ExternalTool(format!("Failed to run agy: {e}")))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| RelayError::ExternalTool("Failed to capture agy stdout".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| RelayError::ExternalTool("Failed to capture agy stderr".to_string()))?;

    let cancel_handle = cancel.unwrap_or_default();
    if !cancel_handle.attach(child) {
        return Err(RelayError::ExternalTool("Cancelled by user.".to_string()));
    }

    let stderr_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        let mut reader = BufReader::new(stderr);
        let _ = reader.read_to_string(&mut buf);
        buf
    });

    let mut captured_conv_id = conversation_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut accumulated_text = String::new();
    let mut last_response_step_index: Option<u64> = None;
    let mut final_result: Option<AgyStreamResult> = None;
    let mut raw_lines: Vec<String> = Vec::new();

    let reader = BufReader::new(stdout);
    for line_res in reader.lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match parse_stream_line(trimmed) {
            Some(ParsedStreamEvent::Init {
                conversation_id: cid,
                model: init_model,
            }) => {
                if !cid.is_empty() {
                    captured_conv_id = Some(cid.clone());
                }
                on_event(AgyStreamEvent::Init {
                    request_id: request_id.to_string(),
                    conversation_id: cid,
                    model: init_model,
                });
            }
            Some(ParsedStreamEvent::ToolUpdate {
                step_index,
                state,
                tool_name,
                label,
                duration_seconds,
                error,
            }) => {
                on_event(AgyStreamEvent::ToolUpdate {
                    request_id: request_id.to_string(),
                    step_index,
                    state,
                    tool_name,
                    label,
                    duration_seconds,
                    error,
                });
            }
            Some(ParsedStreamEvent::TextDelta { step_index, delta }) => {
                if !delta.is_empty() {
                    let mut emit_delta = delta;
                    if step_index != last_response_step_index
                        && !accumulated_text.is_empty()
                        && !accumulated_text.ends_with('\n')
                    {
                        emit_delta.insert_str(0, "\n\n");
                    }
                    last_response_step_index = step_index;
                    accumulated_text.push_str(&emit_delta);
                    on_event(AgyStreamEvent::TextDelta {
                        request_id: request_id.to_string(),
                        delta: emit_delta,
                    });
                }
            }
            Some(ParsedStreamEvent::Result(res)) => {
                if let Some(ref cid) = res.conversation_id {
                    if !cid.is_empty() {
                        captured_conv_id = Some(cid.clone());
                    }
                }
                final_result = Some(res);
            }
            None => {
                raw_lines.push(line);
            }
        }
    }

    let stderr_text = stderr_thread.join().unwrap_or_default();
    let exit_status = cancel_handle
        .take_child()
        .and_then(|mut c| c.wait().ok());

    if cancel_handle.is_cancelled() {
        return Err(RelayError::ExternalTool("Cancelled by user.".to_string()));
    }

    let exit_code = exit_status.and_then(|s| s.code());
    let success = exit_status.map(|s| s.success()).unwrap_or(false);
    let raw_stdout = raw_lines.join("\n");

    finalize_stream_result(
        exit_code,
        success,
        captured_conv_id,
        &accumulated_text,
        final_result,
        &raw_stdout,
        &stderr_text,
    )
}

fn strip_surrounding_quotes(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn format_tool_label(tool_name: &str, tool_info: Option<&Value>) -> String {
    let params = tool_info.and_then(|i| i.get("parameters"));
    if tool_name == "call_mcp_tool" {
        let server = params
            .and_then(|p| p.get("ServerName"))
            .and_then(|v| v.as_str())
            .map(strip_surrounding_quotes)
            .unwrap_or_default();
        let tool = params
            .and_then(|p| p.get("ToolName"))
            .and_then(|v| v.as_str())
            .map(strip_surrounding_quotes)
            .unwrap_or_default();
        if !server.is_empty() && !tool.is_empty() {
            let mut label = format!("{server} / {tool}");
            if tool == "run_rules" {
                let raw_args = params
                    .and_then(|p| p.get("Arguments"))
                    .and_then(|v| {
                        v.as_str()
                            .map(ToString::to_string)
                            .or_else(|| Some(v.to_string()))
                    })
                    .unwrap_or_default();
                let compact = raw_args.replace(' ', "");
                if compact.contains("\"dry_run\":true") {
                    label.push_str(" (dry run)");
                }
            }
            return label;
        }
    } else if tool_name == "read_file" {
        if let Some(path) = params
            .and_then(|p| p.get("Path"))
            .and_then(|v| v.as_str())
            .map(strip_surrounding_quotes)
        {
            let norm = path.replace('\\', "/");
            if let Some(idx) = norm.find("/mcp/relay/") {
                let rest = &norm[idx + "/mcp/relay/".len()..];
                let stem = rest.strip_suffix(".json").unwrap_or(rest);
                return format!("Inspecting relay/{stem}");
            }
        }
    }
    tool_name.to_string()
}

fn parse_stream_line(line: &str) -> Option<ParsedStreamEvent> {
    let val: Value = serde_json::from_str(line).ok()?;
    let event = val.get("event")?.as_str()?;

    match event {
        "init" => {
            let init = val.get("init");
            let cid = val
                .get("conversation_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let model = init
                .and_then(|i| i.get("model"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            Some(ParsedStreamEvent::Init {
                conversation_id: cid,
                model,
            })
        }
        "step_update" => {
            let step = val.get("step_update")?;
            let step_type = step.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
            match step_type {
                "tool" => {
                    let step_index = step.get("step_index").and_then(|v| v.as_u64()).unwrap_or(0);
                    let state = step
                        .get("state")
                        .and_then(|v| v.as_str())
                        .unwrap_or("ACTIVE")
                        .to_string();
                    let tool_info = step.get("tool_info");
                    let tool_name = step
                        .get("tool_name")
                        .and_then(|v| v.as_str())
                        .or_else(|| {
                            tool_info
                                .and_then(|i| i.get("name"))
                                .and_then(|v| v.as_str())
                        })
                        .unwrap_or("tool")
                        .to_string();
                    let duration_seconds = step.get("duration_seconds").and_then(|v| v.as_f64());
                    let error = tool_info
                        .and_then(|i| i.get("error"))
                        .and_then(|e| {
                            e.get("message")
                                .and_then(|v| v.as_str())
                                .or_else(|| e.as_str())
                        })
                        .map(ToString::to_string);
                    let label = format_tool_label(&tool_name, tool_info);
                    Some(ParsedStreamEvent::ToolUpdate {
                        step_index,
                        state,
                        tool_name,
                        label,
                        duration_seconds,
                        error,
                    })
                }
                "agent_response" => {
                    let delta = step
                        .get("text_delta")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let step_index = step.get("step_index").and_then(|v| v.as_u64());
                    Some(ParsedStreamEvent::TextDelta { step_index, delta })
                }
                _ => None,
            }
        }
        "result" => {
            let res = val.get("result")?;
            let cid = res
                .get("conversation_id")
                .or_else(|| val.get("conversation_id"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            Some(ParsedStreamEvent::Result(AgyStreamResult {
                conversation_id: cid,
                status: res
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                response: res
                    .get("response")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                error: res
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                duration_seconds: res.get("duration_seconds").and_then(|v| v.as_f64()),
            }))
        }
        _ => None,
    }
}

fn finalize_stream_result(
    exit_code: Option<i32>,
    success: bool,
    captured_conv_id: Option<String>,
    accumulated_text: &str,
    final_result: Option<AgyStreamResult>,
    raw_stdout: &str,
    stderr: &str,
) -> Result<AgyChatReply> {
    let stderr_trimmed = stderr.trim();
    let acc_trimmed = accumulated_text.trim();

    if let Some(res) = final_result {
        let status = res.status.trim();
        let response = res.response.trim();
        let error = res.error.trim();
        let conv_id = res.conversation_id.or(captured_conv_id);

        if success && status.eq_ignore_ascii_case("SUCCESS") {
            let final_text = if !response.is_empty() {
                response
            } else {
                acc_trimmed
            };
            if !final_text.is_empty() {
                return Ok(AgyChatReply {
                    conversation_id: conv_id,
                    response: final_text.to_string(),
                    duration_seconds: res.duration_seconds,
                });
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
        } else if !acc_trimmed.is_empty() {
            acc_trimmed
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

    if success && !acc_trimmed.is_empty() {
        return Ok(AgyChatReply {
            conversation_id: captured_conv_id,
            response: acc_trimmed.to_string(),
            duration_seconds: None,
        });
    }

    let response = parse_agy_output(exit_code, success, raw_stdout, stderr)?;
    Ok(AgyChatReply {
        conversation_id: captured_conv_id,
        response,
        duration_seconds: None,
    })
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

    #[test]
    fn parses_stream_init_tool_and_text_events() {
        use super::{finalize_stream_result, parse_stream_line, ParsedStreamEvent};

        let init_line = r#"{"event":"init","conversation_id":"conv-123","init":{"model":"gemini-helium-medium"}}"#;
        match parse_stream_line(init_line) {
            Some(ParsedStreamEvent::Init {
                conversation_id,
                model,
            }) => {
                assert_eq!(conversation_id, "conv-123");
                assert_eq!(model.as_deref(), Some("gemini-helium-medium"));
            }
            other => panic!("expected Init, got {other:?}"),
        }

        let mcp_line = r#"{"event":"step_update","step_update":{"step_index":4,"state":"ACTIVE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"\"relay\"","ToolName":"\"run_rules\"","Arguments":"{\"dry_run\": true}"}}}}"#;
        match parse_stream_line(mcp_line) {
            Some(ParsedStreamEvent::ToolUpdate { label, state, .. }) => {
                assert_eq!(label, "relay / run_rules (dry run)");
                assert_eq!(state, "ACTIVE");
            }
            other => panic!("expected ToolUpdate, got {other:?}"),
        }

        let schema_line = r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"read_file","tool_info":{"name":"read_file","parameters":{"Path":"C:\\Users\\test\\.gemini\\antigravity-cli\\mcp\\relay\\list_rules.json"}}}}"#;
        match parse_stream_line(schema_line) {
            Some(ParsedStreamEvent::ToolUpdate { label, .. }) => {
                assert_eq!(label, "Inspecting relay/list_rules");
            }
            other => panic!("expected ToolUpdate, got {other:?}"),
        }

        let delta_line = r#"{"event":"step_update","step_update":{"step_index":7,"state":"ACTIVE","step_type":"agent_response","text_delta":"Done!"}}"#;
        match parse_stream_line(delta_line) {
            Some(ParsedStreamEvent::TextDelta { step_index, delta }) => {
                assert_eq!(step_index, Some(7));
                assert_eq!(delta, "Done!");
            }
            other => panic!("expected TextDelta, got {other:?}"),
        }

        let res_line = r#"{"event":"result","result":{"conversation_id":"conv-123","status":"SUCCESS","response":"All 106 moved.","duration_seconds":4.2}}"#;
        let final_res = match parse_stream_line(res_line) {
            Some(ParsedStreamEvent::Result(r)) => Some(r),
            other => panic!("expected Result, got {other:?}"),
        };
        let reply = finalize_stream_result(
            Some(0),
            true,
            Some("conv-123".to_string()),
            "Done!",
            final_res,
            "",
            "",
        )
        .unwrap();
        assert_eq!(reply.conversation_id.as_deref(), Some("conv-123"));
        assert_eq!(reply.response, "All 106 moved.");
        assert_eq!(reply.duration_seconds, Some(4.2));
    }

    #[test]
    fn finalizes_stream_errors_and_accumulated_fallback() {
        use super::{finalize_stream_result, AgyStreamResult};

        let canceled = finalize_stream_result(
            Some(0),
            true,
            Some("c1".to_string()),
            "",
            Some(AgyStreamResult {
                conversation_id: Some("c1".to_string()),
                status: "CANCELED".to_string(),
                response: String::new(),
                error: String::new(),
                duration_seconds: None,
            }),
            "",
            "permission check failed",
        )
        .unwrap_err()
        .to_string();
        assert!(canceled.contains("CANCELED"));
        assert!(canceled.contains("permission check failed"));

        let fallback = finalize_stream_result(
            Some(0),
            true,
            Some("c2".to_string()),
            "Streamed partial reply",
            None,
            "",
            "",
        )
        .unwrap();
        assert_eq!(fallback.conversation_id.as_deref(), Some("c2"));
        assert_eq!(fallback.response, "Streamed partial reply");
    }
}
