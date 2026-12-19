use crate::error::{RelayError, Result};
use crate::models::AgyStatus;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    cmd.args(["-p", prompt, "--output-format", "text"]);
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--model", m]);
    }

    let output = cmd
        .output()
        .map_err(|e| RelayError::ExternalTool(format!("Failed to run agy: {e}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        return Err(RelayError::ExternalTool(format!(
            "agy returned exit status {:?}: {}",
            output.status.code(),
            if !stderr.is_empty() { stderr } else { stdout }
        )));
    }

    Ok(stdout)
}
