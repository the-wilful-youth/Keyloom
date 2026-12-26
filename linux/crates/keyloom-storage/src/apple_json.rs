//! JSON written exactly like Apple's `JSONEncoder` with `.sortedKeys` (docs/sync-format.md, "Canonical JSON"): keys
//! sorted by byte order, no whitespace, `/` escaped as `\/`, `\b \f \n \r \t` short forms, other characters below
//! U+0020 as `\u00xx` (lower-case hex), everything else (U+007F, non-ASCII) as raw UTF-8. Content hashes are computed
//! over these bytes, so any difference turns every received edit into a conflict.

use serde_json::Value;

/// Compact, sorted-key encoding of `v`.
pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = String::new();
    write(v, &mut out);
    out.into_bytes()
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            // Sorted here, not by the map: serde_json's `preserve_order` feature may be on elsewhere in the workspace.
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(k, out);
                out.push(':');
                write(&m[k], out);
            }
            out.push('}');
        }
    }
}

/// Integers as integers; an integral float without a fraction (`1767225600000`), as Swift prints a `Double`.
fn number(n: &serde_json::Number) -> String {
    if let Some(f) = n
        .as_f64()
        .filter(|f| n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15)
    {
        return format!("{}", f as i64);
    }
    n.to_string()
}

fn string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_apple_json_encoder() {
        let v = serde_json::json!({"a": "x/y\n\t\"✓\u{1}\u{1f}\u{7f}é\u{8}\u{c}\r"});
        assert_eq!(
            String::from_utf8(encode(&v)).unwrap(),
            "{\"a\":\"x\\/y\\n\\t\\\"✓\\u0001\\u001f\u{7f}é\\b\\f\\r\"}"
        );
    }

    #[test]
    fn sorts_keys_by_bytes_and_prints_integral_floats_without_fraction() {
        let v = serde_json::json!({"b": 1, "B": 2.0, "a": [true, null, 1.5]});
        assert_eq!(
            String::from_utf8(encode(&v)).unwrap(),
            "{\"B\":2,\"a\":[true,null,1.5],\"b\":1}"
        );
    }
}
