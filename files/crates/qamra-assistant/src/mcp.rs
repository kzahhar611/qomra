//! The Model Context Protocol, as much of it as a server with tools needs: JSON-RPC 2.0, one message per line.

use serde_json::{Value, json};

use crate::tools::{Desk, definitions};

/// Versions we speak, newest first. A client that asks for another one is offered the newest and decides.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Longer than any call of our tools can be.
pub const MAX_LINE: usize = 1 << 20;

fn error(id: Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// Answers one line. `None`: nothing is to be said (a notification).
pub fn answer(line: &str, desk: &Desk) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if line.len() > MAX_LINE {
        return Some(error(Value::Null, -32600, "Message too long"));
    }
    let Ok(msg) = serde_json::from_str::<Value>(line) else { return Some(error(Value::Null, -32700, "Parse error")) };
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // (an answer to something we never asked, or a batch: neither is ours)
        return if msg.get("result").is_some() || msg.get("error").is_some() { None } else { Some(error(Value::Null, -32600, "Invalid request")) };
    };
    let id = match msg.get("id") {
        None => return None,
        Some(id @ (Value::String(_) | Value::Number(_))) => id.clone(),
        Some(_) => return Some(error(Value::Null, -32600, "Invalid request")),
    };
    let params = msg.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "qamra", "title": "Qomra", "version": env!("CARGO_PKG_VERSION")},
                "instructions": crate::tools::instructions(rf_core::qamra::arabic()),
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": definitions()}),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else { return Some(error(id, -32602, "Missing tool name")) };
            let r = desk.call(name, params.get("arguments").unwrap_or(&Value::Null));
            json!({"content": [{"type": "text", "text": r.text}], "isError": r.error})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::fake::Fake;
    use crate::tools::{Allow, tests::desk};

    fn ask(v: Value) -> Value {
        serde_json::from_str(&answer(&v.to_string(), &desk(Fake::new(), Allow::default())).unwrap()).unwrap()
    }

    #[test]
    fn it_says_hello_in_a_version_both_know() {
        let r = ask(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}));
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        let r = ask(json!({"jsonrpc":"2.0","id":"x","method":"initialize","params":{"protocolVersion":"1999-01-01"}}));
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
        assert_eq!(r["id"], "x");
    }

    #[test]
    fn it_lists_and_calls_tools() {
        let r = ask(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        assert!(r["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "drives"));
        let r = ask(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"drives","arguments":{}}}));
        assert_eq!(r["result"]["isError"], false);
        let r = ask(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"nope"}}));
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn broken_and_unknown_messages() {
        let d = desk(Fake::new(), Allow::default());
        assert_eq!(answer(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, &d), None);
        assert_eq!(answer("  ", &d), None);
        assert_eq!(answer(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#, &d), None);
        assert!(answer("{", &d).unwrap().contains("-32700"));
        assert!(answer("[]", &d).unwrap().contains("-32600"));
        assert!(answer(r#"{"id":{},"method":"ping"}"#, &d).unwrap().contains("-32600"));
        assert!(answer(r#"{"id":1,"method":"resources/list"}"#, &d).unwrap().contains("-32601"));
        assert!(answer(&"x".repeat(MAX_LINE + 1), &d).unwrap().contains("too long"));
    }
}
