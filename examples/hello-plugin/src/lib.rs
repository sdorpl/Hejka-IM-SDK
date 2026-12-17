//! Minimalna wtyczka startowa dla Hejka IM (wzór „Hello” dla twórców).

use serde_json::{Value, json};

/// Obsługa pojedynczej wiadomości z hosta (`start` lub `event`).
pub fn handle(msg: &Value) -> Vec<Value> {
    match msg.get("type").and_then(Value::as_str) {
        Some("start") => vec![],
        Some("event") => {
            let name = msg.get("name").and_then(Value::as_str).unwrap_or("");
            if name == "connect" {
                vec![json!({
                    "api": 3,
                    "type": "action",
                    "name": "connection",
                    "args": { "state": "connected" }
                })]
            } else {
                vec![]
            }
        }
        _ => vec![],
    }
}
