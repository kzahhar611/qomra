//! A stand-in for the three clients, for the tests only: it speaks their line formats, sends nothing anywhere and touches nothing.
//! The first argument says which one and how it behaves.

use std::io::{BufRead, Write};

fn say(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}

fn main() {
    let how = std::env::args().nth(1).unwrap_or_default();
    let stdin = std::io::stdin();
    match how.as_str() {
        "claude" => {
            // print mode: the whole of stdin is the question
            let question = std::io::read_to_string(stdin).unwrap_or_default();
            say(r#"{"type":"system","subtype":"init","session_id":"s-1","tools":["mcp__qamra__drives"],"mcp_servers":[{"name":"qamra","status":"connected"}]}"#);
            say(r#"{"type":"stream_event","event":{"type":"message_start"}}"#);
            for word in question.split_whitespace() {
                say(&format!(r#"{{"type":"stream_event","event":{{"delta":{{"type":"text_delta","text":"{word} "}}}}}}"#));
            }
            say(r#"{"type":"result","subtype":"success","is_error":false}"#);
        }
        "claude-slow" => {
            let _ = std::io::read_to_string(stdin);
            say(r#"{"type":"system","subtype":"init","session_id":"s-1","tools":[],"mcp_servers":[{"name":"qamra","status":"connected"}]}"#);
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        "claude-own-tool" => {
            let _ = std::io::read_to_string(stdin);
            say(r#"{"type":"system","subtype":"init","session_id":"s-1","tools":["Bash"],"mcp_servers":[{"name":"qamra","status":"connected"}]}"#);
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        "old" => {
            eprintln!("error: unknown option '--strict-mcp-config'");
            std::process::exit(1);
        }
        "env" => {
            let _ = std::io::read_to_string(stdin);
            let has = std::env::var_os("ANTHROPIC_API_KEY").is_some();
            say(&format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"key {has}"}}]}}}}"#));
            say(r#"{"type":"result","subtype":"success","is_error":false}"#);
        }
        // the way from a client to the tools, started like a client starts it: a moment after the client itself, which is what gives
        // Qomra the time to put it into its job
        #[cfg(windows)]
        "bridge" => {
            std::thread::sleep(std::time::Duration::from_millis(700));
            std::process::exit(qamra_assistant::bridge::main());
        }
        #[cfg(windows)]
        qamra_assistant::bridge::ARG => std::process::exit(qamra_assistant::bridge::main()),
        // a client with a screen of its own, started the way Claude Code is
        #[cfg(windows)]
        "--tools" | "screen" => screen::main(),
        "sleep" => std::thread::sleep(std::time::Duration::from_secs(60)),
        "version" => say("2.1.89 (Fake)"),
        "codex" => {
            for line in stdin.lock().lines().map_while(Result::ok) {
                let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
                let id = v["id"].clone();
                match v["method"].as_str().unwrap_or("") {
                    "initialize" => say(&format!(r#"{{"id":{id},"result":{{}}}}"#)),
                    "account/read" => say(&format!(r#"{{"id":{id},"result":{{"account":{{"type":"chatgpt"}}}}}}"#)),
                    "thread/start" => say(&format!(r#"{{"id":{id},"result":{{"thread":{{"id":"t1"}}}}}}"#)),
                    "turn/start" => {
                        say(&format!(r#"{{"id":{id},"result":{{"turn":{{"id":"u1"}}}}}}"#));
                        let text = v["params"]["input"][0]["text"].as_str().unwrap_or("");
                        if text == "wait" {
                            continue; // until it is interrupted
                        }
                        // it asks to run a command first, and says what it was told
                        say(r#"{"method":"item/commandExecution/requestApproval","id":99,"params":{}}"#);
                    }
                    "turn/interrupt" => {
                        say(&format!(r#"{{"id":{id},"result":{{}}}}"#));
                        say(r#"{"method":"turn/completed","params":{"turn":{"status":"interrupted"}}}"#);
                    }
                    "" if id == 99 => {
                        let d = v["result"]["decision"].as_str().unwrap_or("none").to_string();
                        say(&format!(r#"{{"method":"item/agentMessage/delta","params":{{"itemId":"1","delta":"told: {d}"}}}}"#));
                        say(r#"{"method":"turn/completed","params":{"turn":{"status":"completed"}}}"#);
                    }
                    _ => {}
                }
            }
        }
        _ => std::process::exit(2),
    }
}

/// Draws, tells what it gets from its terminal, and uses the tools like a model would. One key each: `s` its size, `c` starts a program
/// and leaves it, `m` proposes to recycle the file named by `QAMRA_FAKE_FILE`, `o` asks for the
/// terminal's modes, `q` ends. Anything else is told as it came.
#[cfg(windows)]
mod screen {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};

    use windows::Win32::System::Console::{
        CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, ENABLE_WRAP_AT_EOL_OUTPUT, GetConsoleScreenBufferInfo,
        GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    fn put(s: &str) {
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(s.as_bytes());
        let _ = o.flush();
    }

    /// What is after `--tools`, `--settings` and so on, read like the real one reads it.
    fn after(name: &str) -> Option<String> {
        let a: Vec<String> = std::env::args().collect();
        a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
    }

    fn propose() -> Option<String> {
        let config: serde_json::Value = serde_json::from_str(&after("--mcp-config")?).ok()?;
        let server = &config["mcpServers"]["qamra"];
        let mut c = Command::new(server["command"].as_str()?);
        c.args(server["args"].as_array()?.iter().filter_map(|a| a.as_str())).stdin(Stdio::piped()).stdout(Stdio::piped());
        for (k, v) in server["env"].as_object()? {
            // "${NAME}" from its own environment
            let name = v.as_str()?.trim_start_matches("${").trim_end_matches('}');
            c.env(k, std::env::var(name).ok()?);
        }
        let mut child = c.spawn().ok()?;
        let (mut to, mut from) = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
        let mut ask = |v: serde_json::Value| {
            writeln!(to, "{v}").ok()?;
            let mut l = String::new();
            from.read_line(&mut l).ok()?;
            serde_json::from_str::<serde_json::Value>(&l).ok()
        };
        let list = ask(serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))?;
        let file = std::env::var("QAMRA_FAKE_FILE").ok()?;
        ask(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "propose_recycle", "arguments": {"path": file, "reason": "test"}}}))?;
        Some(format!("proposed, {} tools", list["result"]["tools"].as_array()?.len()))
    }

    pub fn main() {
        // SAFETY: the process's own console handles.
        unsafe {
            if let (Ok(i), Ok(o)) = (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE)) {
                let _ = SetConsoleMode(i, ENABLE_VIRTUAL_TERMINAL_INPUT);
                let _ = SetConsoleMode(o, CONSOLE_MODE(ENABLE_PROCESSED_OUTPUT.0 | ENABLE_WRAP_AT_EOL_OUTPUT.0 | ENABLE_VIRTUAL_TERMINAL_PROCESSING.0));
            }
        }
        put("\x1b[38;2;200;100;50mSTAND-IN\x1b[0m \x1b[1mready\x1b[0m\r\n");
        put("\x1b]8;;https://sign.example/start\x1b\\sign in\x1b]8;;\x1b\\ \u{645}\u{631}\u{62D}\u{628}\u{627}\r\n");
        if after("--tools").is_some_and(|t| t.is_empty()) {
            put("own tools: none\r\n");
        }
        let mut b = [0u8; 4096];
        while let Ok(n @ 1..) = std::io::stdin().lock().read(&mut b) {
            match &b[..n] {
                b"q" => return,
                b"s" => {
                    let mut i = CONSOLE_SCREEN_BUFFER_INFO::default();
                    // SAFETY: the process's own console, a valid out-pointer.
                    unsafe {
                        let _ = GetStdHandle(STD_OUTPUT_HANDLE).and_then(|o| GetConsoleScreenBufferInfo(o, &mut i));
                    }
                    put(&format!("size {}x{}\r\n", i.srWindow.Right - i.srWindow.Left + 1, i.srWindow.Bottom - i.srWindow.Top + 1));
                }
                b"c" => {
                    let c = std::env::current_exe().and_then(|e| Command::new(e).arg("sleep").spawn());
                    put(&format!("started {}\r\n", c.map_or(0, |c| c.id())));
                }
                // asks for the mouse, for marked pastes and for the other screen
                b"o" => put("\x1b[?1049h\x1b[?2004h\x1b[?1000h\x1b[?1006hother screen\r\n"),
                b"m" => put(&format!("{}\r\n", propose().unwrap_or_else(|| "no tools".into()))),
                other => put(&format!("got {}\r\n", other.iter().map(|b| format!("{b:02x}")).collect::<String>())),
            }
        }
    }
}
