//! The subcommands that talk over a stream (`mcp` and `serve` on stdio, through the real binary,
//! which owns stdin and stdout) and the environment variable of the control token.

use std::io::Write;
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};

fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_materialcraft-cli"));
    command.env("MATERIALCRAFT_NO_PREFS", "1").env_remove("MATERIALCRAFT_CONTROL_TOKEN");
    command
}

/// A port nothing listens on, with no token file (a server on a port with one would replace it). The
/// listener stays bound while the port is checked.
fn free_port() -> String {
    loop {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if !materialcraft_automation::security::token_file(port).exists() {
            return port.to_string();
        }
    }
}

#[test]
fn serve_writes_nothing_but_json_lines_to_stdout() {
    let mut child = binary().arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, r#"{{"id":1,"method":"engine.commands","params":{{}}}}"#).unwrap();
    writeln!(stdin, "not json").unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let lines: Vec<_> = String::from_utf8(output.stdout).unwrap().lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for line in &lines {
        assert!(serde_json::from_str::<serde_json::Value>(line).unwrap().get("ok").is_some(), "{line}");
    }
}

#[test]
fn serve_ends_quietly_and_mcp_reports_it_when_stdin_is_closed() {
    let output = binary().arg("serve").stdin(Stdio::null()).output().unwrap();
    assert_eq!((output.status.code(), output.stdout.is_empty(), output.stderr.is_empty()), (Some(0), true, true));

    // Supply both required roots so the server reaches the handshake
    let root = std::env::temp_dir();
    let output =
        binary().args(["mcp", "--automation-read-root"]).arg(&root).args(["--automation-write-root"]).arg(&root).stdin(Stdio::null()).output().unwrap();
    assert_eq!((output.status.code(), output.stdout.is_empty()), (Some(1), true));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("error: MCP start: "), "{}", String::from_utf8_lossy(&output.stderr));
}

fn bridge(token_flag: Option<&str>, env: Option<&str>) -> Output {
    let port = free_port();
    let mut command = binary();
    command.args(["mcp", "--bridge", &port]);
    if let Some(token) = token_flag {
        command.args(["--token", token]);
    }
    if let Some(token) = env {
        command.env("MATERIALCRAFT_CONTROL_TOKEN", token);
    }
    command.stdin(Stdio::null()).output().unwrap()
}

#[test]
fn the_control_token_variable_is_a_fallback_the_flag_wins_and_an_empty_one_is_unset() {
    let secret = "env-token-0123456789-secret";

    // Treat empty and whitespace-only values as unset
    for blank in ["", "   "] {
        let output = bridge(None, Some(blank));
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{err}");
        assert!(err.contains("no control token: set MATERIALCRAFT_CONTROL_TOKEN"), "{err}");
    }

    // With no flag the environment token reaches the connection attempt
    let err = String::from_utf8_lossy(&bridge(None, Some(secret)).stderr).into_owned();
    assert!(!err.contains("16 to 1024") && !err.contains(secret), "{err}");

    // An invalid flag takes precedence over a valid environment token
    let err = String::from_utf8_lossy(&bridge(Some("short"), Some(secret)).stderr).into_owned();
    assert!(err.contains("control token must be 16 to 1024"), "{err}");
    assert!(!err.contains(secret) && !err.contains("short\n"), "{err}");

    // An invalid environment token reports its variable name without exposing the value
    let output = bridge(None, Some("bad token"));
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(2), "{err}");
    assert!(err.contains("MATERIALCRAFT_CONTROL_TOKEN is not a control token") && !err.contains("bad token"), "{err}");

    // A valid flag overrides an invalid environment token
    let err = String::from_utf8_lossy(&bridge(Some(secret), Some("bad token")).stderr).into_owned();
    assert!(!err.contains("MATERIALCRAFT_CONTROL_TOKEN is not a control token") && !err.contains("bad token"), "{err}");
}

#[test]
fn help_lists_the_variable_but_never_its_value() {
    let output = binary().args(["mcp", "--help"]).env("MATERIALCRAFT_CONTROL_TOKEN", "do-not-print-this-0123456789").output().unwrap();
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("MATERIALCRAFT_CONTROL_TOKEN") && !help.contains("do-not-print-this"), "{help}");
}

#[test]
fn a_variable_alone_grants_no_file_access() {
    // Authentication leaves both headless roots required
    let mut child =
        binary().arg("serve").env("MATERIALCRAFT_CONTROL_TOKEN", "env-token-0123456789-secret").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, r#"{{"id":1,"method":"package.open","params":{{"path":"x.sbs"}}}}"#).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let reply: serde_json::Value = serde_json::from_str(String::from_utf8(output.stdout).unwrap().lines().next().unwrap()).unwrap();

    // Check that file access is the refusal reason
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().is_some_and(|error| error.contains("file access is not granted")), "{reply}");
}
