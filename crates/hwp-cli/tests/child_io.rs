//! Regression test for `common/child_io.rs::feed_and_wait` (#204, #205): feeding a child more
//! stdin than a pipe buffers while it answers with more stdout than a pipe buffers must finish.
//! Writing all input before draining any output deadlocks on every OS (64 KiB pipes on Linux
//! and macOS), which hung the Mac's strict local gate for 55 minutes.

#[path = "common/child_io.rs"]
mod child_io;

use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Replies large enough to fill the stdout pipe first (each `tools/list` reply carries every
/// tool schema), then stdin large enough to fill the stdin pipe behind them.
const TOOL_LISTS: usize = 40;
const PINGS: usize = 4000;

fn requests() -> String {
    let mut input = String::from(concat!(
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","#,
        r#""capabilities":{},"clientInfo":{"name":"child-io","version":"0"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
    ));
    let mut id = 1;
    for _ in 0..TOOL_LISTS {
        input.push_str(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/list\"}}\n"
        ));
        id += 1;
    }
    let pad = "x".repeat(480);
    for _ in 0..PINGS {
        input.push_str(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\",\"params\":{{\"pad\":\"{pad}\"}}}}\n"
        ));
        id += 1;
    }
    input
}

/// Force-kills `pid`, returning how the kill command ended (for the failure message).
fn kill(pid: u32) -> String {
    let pid = pid.to_string();
    let status = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid]).status()
    } else {
        Command::new("kill").args(["-9", &pid]).status()
    };
    match status {
        Ok(status) => status.to_string(),
        Err(error) => format!("failed: {error}"),
    }
}

#[test]
fn feed_and_wait_survives_full_stdin_and_stdout_pipes() {
    let input = requests();
    assert!(input.len() > 1 << 20, "stdin must exceed any pipe buffer");
    let child = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start MCP server");
    let pid = child.id();
    let (done, finished) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let output = child_io::feed_and_wait(child, input);
        let _ = done.send(());
        output
    });
    match finished.recv_timeout(Duration::from_secs(30)) {
        Ok(()) => {}
        // The worker panicked inside feed_and_wait before signalling. The child has already
        // been reaped or dropped, so its PID may be reused: surface the panic, never signal it.
        Err(mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(_) => unreachable!("the worker signals before returning"),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let killed = kill(pid);
            // Bounded cleanup: give the killed child a moment to exit, then fail either way
            // without joining a worker that may still be blocked.
            let reaped = finished.recv_timeout(Duration::from_secs(10)).is_ok();
            panic!(
                "feeding the MCP server deadlocked: no exit within 30 s \
                 (kill {killed}, worker finished after kill: {reaped})"
            );
        }
    }
    let output = worker.join().expect("feed_and_wait thread");
    assert!(
        output.status.success(),
        "MCP server must exit cleanly: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.len() > 1 << 20,
        "stdout must exceed any pipe buffer"
    );
    let replies = output
        .stdout
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .count();
    assert_eq!(replies, 1 + TOOL_LISTS + PINGS, "one reply per request");
}
