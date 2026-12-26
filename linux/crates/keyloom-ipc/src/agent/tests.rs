//! Port of `macos/Tests/KeyloomIPCTests/MaliciousPayloadTests.swift` (hostile payloads: every case must fail cleanly,
//! no crash, bounded time, never half-accepted), plus the Linux line protocol.

use super::*;
use chrono::TimeZone;
use keyloom_templates::{
    FieldKind, MissingFieldBehavior, TemplateCompiler, TemplateContext, TemplateEngine,
    TemplateError, TemplateField, TemplateFieldValue, TemplateLimits,
};
use std::collections::HashMap;
use std::io::Cursor;
use std::time::Instant;

/// Debug builds are several times slower than Swift's; the bounds only catch pathological blowups.
const SLACK: f64 = if cfg!(debug_assertions) { 4.0 } else { 1.0 };

fn elapsed(body: impl FnOnce()) -> f64 {
    let start = Instant::now();
    body();
    start.elapsed().as_secs_f64()
}

fn field(name: &str) -> TemplateField {
    TemplateField::new(name, FieldKind::Text)
}

fn valid_request(fields: Vec<TemplateField>) -> FormRequest {
    let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
    FormRequest {
        id: "6F9619FF-8B86-D011-B42D-00C04FC964FF".into(),
        shortcut: "/f".into(),
        title: "/f".into(),
        template_source: "{field:a}".into(),
        fields: serde_json::to_value(fields).unwrap(),
        created_at: now,
        expires_at: now + chrono::Duration::seconds(120),
    }
}

/// Same decode the agent's submit path runs on the `values` blob, with the size check it does first.
fn decode_values(data: &[u8]) -> Option<HashMap<String, TemplateFieldValue>> {
    if data.len() > MAX_PAYLOAD_BYTES {
        return None;
    }
    serde_json::from_slice(data).ok()
}

/// Deterministic PRNG (SplitMix64), so failures reproduce.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn values(pairs: &[(&str, TemplateFieldValue)]) -> HashMap<String, TemplateFieldValue> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn text(s: impl Into<String>) -> TemplateFieldValue {
    TemplateFieldValue::Text(s.into())
}

// MARK: FormRequest

#[test]
fn form_request_round_trips_and_rejects_oversized_payloads() {
    let r = valid_request(vec![field("a")]);
    assert_eq!(FormRequest::decode(&r.encoded().unwrap()).unwrap(), r);
    let huge = vec![0x20u8; MAX_PAYLOAD_BYTES + 1];
    assert!(FormRequest::decode(&huge).is_err());
    // Encoding refuses too: a template with ~300 KB of field labels never becomes a request.
    let mut big = field("a");
    big.label = Some("x".repeat(300_000));
    assert!(valid_request(vec![big]).encoded().is_err());
}

#[test]
fn form_request_dates_are_whole_second_iso8601() {
    let json = String::from_utf8(valid_request(vec![]).encoded().unwrap()).unwrap();
    assert!(
        json.contains(r#""createdAt":"2027-01-15T08:00:00Z""#),
        "{json}"
    );
    assert!(json.contains(r#""templateSource":"{field:a}""#));
}

#[test]
fn form_request_truncated_and_garbage_input_fails() {
    let data = valid_request(vec![field("a")]).encoded().unwrap();
    for cut in (0..data.len()).step_by(3) {
        assert!(FormRequest::decode(&data[..cut]).is_err(), "cut {cut}");
    }
    let mut rng = SplitMix(0xC0FFEE);
    for _ in 0..2_000 {
        let n = (rng.next() % 512) as usize;
        let garbage: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        let _ = FormRequest::decode(&garbage); // must not panic
    }
    for _ in 0..2_000 {
        let mut d = data.clone();
        for _ in 0..(1 + rng.next() % 4) {
            let i = (rng.next() % d.len() as u64) as usize;
            d[i] ^= 1 << (rng.next() % 8);
        }
        let _ = FormRequest::decode(&d);
    }
}

#[test]
fn form_request_wrong_types_fail() {
    let cases = [
        r#"{"id":1,"shortcut":"/f","title":"t","templateSource":"","fields":[],"createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        r#"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":"","createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        r#"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":{"a":1},"createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        r#"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":[],"createdAt":12,"expiresAt":"2027-01-01T00:00:00Z"}"#,
        r#"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":[],"createdAt":"yesterday","expiresAt":"2027-01-01T00:00:00Z"}"#,
        r#"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":[],"createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z","extra":1}"#,
        r#"{"id":"x"}"#,
        "[]",
        "null",
        "\"x\"",
        "",
    ];
    for c in cases {
        assert!(FormRequest::decode(c.as_bytes()).is_err(), "accepted: {c}");
    }
}

#[test]
fn deeply_nested_json_is_rejected_without_crashing() {
    // Within the payload limit, as deep as it gets: the decoder's own depth limit must stop it (no stack overflow).
    let depth = 120_000;
    let arrays = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    assert!(arrays.len() <= MAX_PAYLOAD_BYTES);
    assert!(FormRequest::decode(arrays.as_bytes()).is_err());
    assert!(decode_values(arrays.as_bytes()).is_none());
    // Hidden in an unknown key of an otherwise valid object.
    let objects = format!(
        "{{\"x\":{}1{}",
        "{\"a\":".repeat(40_000),
        "}".repeat(40_001)
    );
    assert!(objects.len() <= MAX_PAYLOAD_BYTES);
    assert!(FormRequest::decode(objects.as_bytes()).is_err());
    assert!(decode_values(objects.as_bytes()).is_none());
    // Nested inside a field value list.
    let nested = format!(
        "{{\"a\":{{\"list\":{{\"_0\":{}{}}}}}}}",
        "[".repeat(60_000),
        "]".repeat(60_000)
    );
    assert!(decode_values(nested.as_bytes()).is_none());
    // And as a whole request line.
    let line = format!(
        "{{\"type\":\"submit_form\",\"id\":\"x\",\"values\":{}{}}}",
        "[".repeat(60_000),
        "]".repeat(60_000)
    );
    assert!(decode_line::<Request>(line.as_bytes()).is_err());
}

#[test]
fn huge_field_arrays_in_a_request_stay_bounded() {
    // 10,000 fields fit in 256 KB only barely; whatever decodes must be resolvable quickly.
    let fields: Vec<TemplateField> = (0..10_000).map(|i| field(&format!("f{i}"))).collect();
    let data = serde_json::to_vec(&fields).unwrap();
    let decoded: Vec<TemplateField> = serde_json::from_slice(&data).unwrap();
    let t = elapsed(|| {
        assert_eq!(
            TemplateEngine::visible_fields_of(&decoded, &HashMap::new()).len(),
            10_000
        );
        assert!(TemplateEngine::validate_fields_of(&HashMap::new(), &decoded).is_empty());
    });
    assert!(t < 2.0 * SLACK, "{t}");
}

// MARK: field values

#[test]
fn field_value_payloads_with_wrong_shapes_fail() {
    let bad = [
        r#"{"a":5}"#,
        r#"{"a":"plain"}"#,
        r#"{"a":{"number":{"_0":"1"}}}"#,
        r#"{"a":{"text":{"_0":5}}}"#,
        r#"{"a":{"list":{"_0":"x"}}}"#,
        r#"{"a":{"bool":{"_0":"yes"}}}"#,
        r#"{"a":{"text":{"_0":"x"},"bool":{"_0":true}}}"#,
        r#"["a"]"#,
        "null",
        "",
    ];
    for b in bad {
        assert!(decode_values(b.as_bytes()).is_none(), "accepted: {b}");
    }
    assert!(decode_values(&vec![0x7B; MAX_PAYLOAD_BYTES + 1]).is_none());
}

#[test]
fn oversized_and_mistyped_field_values_are_rejected_by_validation() {
    let t =
        TemplateCompiler::compile("{field:a} {multiselect:m|x|y} {checkbox:c} {number:n}").unwrap();
    let too_long = "x".repeat(TemplateLimits::OUTPUT_LENGTH + 1);
    // One grapheme carrying 50,000 UTF-16 units (S-02): passes a character count, fails the UTF-16 cap.
    let zalgo = format!("e{}", "\u{0301}".repeat(50_000));
    let list = |v: &[&str]| TemplateFieldValue::List(v.iter().map(|s| s.to_string()).collect());
    let cases = vec![
        values(&[("a", text(too_long.clone()))]),
        values(&[("a", text(zalgo.clone()))]),
        values(&[("a", list(&["x"]))]),
        values(&[("a", TemplateFieldValue::Bool(true))]),
        values(&[("m", list(&vec!["x"; 10_000]))]),
        values(&[("m", list(&["z"]))]),
        values(&[("m", text("x"))]),
        values(&[("c", text("true"))]),
        values(&[("n", text("1e9"))]),
        values(&[("n", text(zalgo.clone()))]),
    ];
    for v in cases {
        let mut keys: Vec<_> = v.keys().cloned().collect();
        keys.sort();
        assert!(
            !TemplateEngine::validate_fields(&v, &t).is_empty(),
            "accepted {keys:?}"
        );
        // Evaluation applies the same validation: nothing is produced.
        let ctx = TemplateContext {
            field_values: v,
            ..Default::default()
        };
        let r: Result<_, TemplateError> =
            TemplateEngine::evaluate(&t, None, &ctx, MissingFieldBehavior::Fail);
        assert!(r.is_err(), "evaluated {keys:?}");
    }
}

#[test]
fn unknown_field_names_never_reach_output_or_validation() {
    let t = TemplateCompiler::compile("[{field:a}]").unwrap();
    let v = values(&[
        ("a", text("ok")),
        ("zz", text("x".repeat(100_000))),
        ("{clipboard}", text("x")),
    ]);
    assert!(TemplateEngine::validate_fields(&v, &t).is_empty());
    let ctx = TemplateContext {
        field_values: v,
        ..Default::default()
    };
    assert_eq!(
        TemplateEngine::evaluate(&t, None, &ctx, MissingFieldBehavior::Fail)
            .unwrap()
            .text,
        "[ok]"
    );
}

// MARK: tampered field lists (as received by the app in FormRequest.fields)

fn conditional(name: &str, visible_if: Option<&str>, required_if: Option<&str>) -> TemplateField {
    let mut f = field(name);
    f.visible_if = visible_if.map(str::to_owned);
    f.required_if = required_if.map(str::to_owned);
    f
}

#[test]
fn condition_cycles_in_tampered_field_lists_terminate() {
    let mut selfish = conditional("self", Some("{empty:{value:self}}"), None);
    selfish.required = true;
    let fields = vec![
        conditional("a", Some("{value:b}"), None),
        conditional("b", Some("{value:c}"), Some("{value:a}")),
        conditional("c", Some("{not:{value:a}}"), None),
        selfish,
    ];
    let v = values(&[("a", text("1")), ("b", text("1")), ("c", text("1"))]);
    let t = elapsed(|| {
        let _ = TemplateEngine::visible_fields_of(&fields, &v);
        let _ = TemplateEngine::validate_fields_of(&v, &fields);
        let _ = TemplateEngine::validate_fields_of(&HashMap::new(), &fields);
    });
    assert!(t < 1.0 * SLACK, "{t}");
}

#[test]
fn side_effect_functions_in_tampered_conditions_never_run() {
    // The pure condition context has no clipboard, counters or snippets, and condition mode rejects the calls.
    for condition in [
        "{clipboard}",
        "{clipboard:x}",
        "{counter:n}",
        "{snippet:/x}",
        "{var:secret|x}",
        "{uuid}",
        "{random:a|b}",
        "{date}",
        "{each:a\nb|{item}}",
        "{field:z}",
        "{if:{clipboard}|1|1}",
        "{and:1|{counter:n}}",
        "{cursor}",
    ] {
        let mut f = conditional("a", Some(condition), None);
        f.required = true;
        let fields = vec![f];
        assert!(
            TemplateEngine::visible_fields_of(&fields, &HashMap::new()).is_empty(),
            "{condition} made the field visible"
        );
        assert!(TemplateEngine::validate_fields_of(&HashMap::new(), &fields).is_empty());
    }
}

#[test]
fn unparseable_condition_sources_are_false() {
    let deep = format!("{}1{}", "{not:".repeat(40), "}".repeat(40));
    let long = "x".repeat(TemplateLimits::SOURCE_LENGTH + 1);
    for condition in [
        "{",
        "}",
        "{value:",
        "{nope}",
        deep.as_str(),
        long.as_str(),
        "{value:a|b|c}",
        "{value:a}",
        "{not}",
        "{eq:x}",
        "{if:1}",
        "{sub:1}",
        "{empty}",
        "{round}",
    ] {
        let fields = vec![conditional("a", Some(condition), None)];
        assert!(
            TemplateEngine::visible_fields_of(&fields, &HashMap::new()).is_empty(),
            "{condition}"
        );
    }
}

#[test]
fn ten_thousand_chained_conditions_stay_bounded_and_do_not_overflow_the_stack() {
    // f0 depends on f1 … on f9999: a compiled template can't be like this (chain depth limit), a tampered list can.
    let n = 10_000;
    let fields: Vec<TemplateField> = (0..n)
        .map(|i| {
            let cond = (i + 1 < n).then(|| format!("{{empty:{{value:f{}}}}}", i + 1));
            let mut f = conditional(&format!("f{i}"), cond.as_deref(), None);
            f.required = true;
            f
        })
        .collect();
    // Deep recursion in debug builds needs more than the default 2 MiB test-thread stack; macOS runs it on main.
    let t = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            elapsed(|| {
                let _ = TemplateEngine::visible_fields_of(&fields, &HashMap::new());
                let _ = TemplateEngine::validate_fields_of(&HashMap::new(), &fields);
            })
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(t < 5.0 * SLACK, "{t}"); // reaching here proves no stack overflow
}

#[test]
fn expensive_conditions_share_one_budget() {
    // Each condition alone stays under the expression limit; together they must not multiply it by the field count.
    let heavy = format!(
        "{{and:{}}}",
        vec!["{contains:{upper:{value:big}}|ZZZ}"; 90].join("|")
    );
    let mut fields = vec![field("big")];
    fields.extend((0..10_000).map(|i| conditional(&format!("f{i}"), Some(&heavy), None)));
    let v = values(&[("big", text("zzz ".repeat(5_000)))]);
    let t = elapsed(|| {
        let _ = TemplateEngine::validate_fields_of(&v, &fields);
    });
    assert!(t < 10.0 * SLACK, "{t}");
    // Load-independent proof of the shared budget: only about 36 fields pass before it runs out (per-condition: 10,001).
    let visible = TemplateEngine::visible_fields_of(&fields, &v).len();
    assert!(visible > 1, "{visible}");
    assert!(visible < 100, "{visible}");
}

#[test]
fn oversized_values_are_ignored_by_conditions() {
    // A value over the cap counts as empty in conditions (and is reported by validation where the field is visible).
    let fields = vec![field("big"), conditional("x", Some("{value:big}"), None)];
    let v = values(&[("big", text("y".repeat(TemplateLimits::OUTPUT_UTF16 + 1)))]);
    let names: Vec<String> = TemplateEngine::visible_fields_of(&fields, &v)
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["big"]);
    assert!(TemplateEngine::validate_fields_of(&v, &fields).contains_key("big"));
}

// MARK: line protocol (Linux)

fn status() -> StatusReply {
    StatusReply {
        snippet_count: 3,
        generation: 7,
        listen: true,
        post: false,
        paused: false,
        agent_version: "0.1.0".into(),
        agent_status: AgentStatus {
            pid: 42,
            running: true,
            ..Default::default()
        },
        layout: "de(nodeadkeys)".into(),
        layout_source: "gnome".into(),
        focus_backend: "wlroots".into(),
        paste_available: true,
    }
}

#[test]
fn requests_and_replies_round_trip_as_single_lines() {
    let requests = vec![
        Request::Hello { version: 2 },
        Request::Status,
        Request::Pause,
        Request::Resume,
        Request::Reload,
        Request::Shutdown,
        Request::Subscribe,
        Request::PendingForm,
        Request::SubmitForm {
            id: "x".into(),
            values: serde_json::json!({"a": {"text": {"_0": "line\nbreak"}}}),
        },
        Request::CancelForm { id: "x".into() },
    ];
    for r in requests {
        let line = encode_line(&r).unwrap();
        assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1);
        assert_eq!(decode_line::<Request>(&line[..line.len() - 1]).unwrap(), r);
    }
    let replies = vec![
        Reply::Hello {
            version: 2,
            agent_version: "0.1.0".into(),
        },
        Reply::Status(status()),
        Reply::Paused { paused: true },
        Reply::Reloaded {
            generation: 2,
            snippet_count: 10,
        },
        Reply::Ok,
        Reply::Form { request: None },
        Reply::Form {
            request: Some(valid_request(vec![field("a")])),
        },
        Reply::FormResult {
            outcome: FormOutcome::ContextLost,
            message: None,
            text: Some("t".into()),
        },
        Reply::Cancelled { cancelled: false },
        Reply::Error {
            message: "no".into(),
        },
        Reply::PresentForm {
            request: valid_request(vec![]),
        },
        Reply::StatusChanged {
            status: AgentStatus::default(),
        },
    ];
    for r in replies {
        let line = encode_line(&r).unwrap();
        assert_eq!(decode_line::<Reply>(&line[..line.len() - 1]).unwrap(), r);
    }
}

#[test]
fn wire_format_is_stable() {
    assert_eq!(
        encode_line(&Request::Reload).unwrap(),
        b"{\"type\":\"reload\"}\n"
    );
    // The line keyloom-storage's ChangeNotification sends is a valid request.
    assert_eq!(
        decode_line::<Request>(b"{\"type\":\"reload\"}").unwrap(),
        Request::Reload
    );
    assert_eq!(
        String::from_utf8(encode_line(&Request::CancelForm { id: "A".into() }).unwrap()).unwrap(),
        "{\"type\":\"cancel_form\",\"id\":\"A\"}\n"
    );
    let r = Reply::FormResult {
        outcome: FormOutcome::UnknownRequest,
        message: None,
        text: None,
    };
    assert_eq!(
        String::from_utf8(encode_line(&r).unwrap()).unwrap(),
        "{\"type\":\"form_result\",\"outcome\":\"unknownRequest\"}\n"
    );
    let s = String::from_utf8(encode_line(&Reply::Status(status())).unwrap()).unwrap();
    assert!(
        s.starts_with("{\"type\":\"status\",\"snippetCount\":3,"),
        "{s}"
    );
    assert!(
        s.contains("\"agentStatus\":{\"pid\":42,\"running\":true,"),
        "{s}"
    );
    assert_eq!(
        [
            FormOutcome::Inserted,
            FormOutcome::UnknownRequest,
            FormOutcome::Invalid,
            FormOutcome::Failed,
            FormOutcome::ContextLost,
            FormOutcome::Cancelled
        ]
        .map(FormOutcome::raw_value),
        [0, 1, 2, 3, 4, 5]
    );
}

#[test]
fn malformed_requests_are_errors() {
    for bad in [
        "",
        "{}",
        "{\"type\":\"nope\"}",
        "{\"type\":\"hello\"}",
        "{\"type\":\"hello\",\"version\":\"2\"}",
        "{\"type\":\"submit_form\",\"id\":5,\"values\":{}}",
        "{\"type\":\"cancel_form\"}",
        "[\"reload\"]",
        "{\"type\":\"reload\"} trailing",
        "\u{feff}{\"type\":\"reload\"}",
    ] {
        assert!(
            decode_line::<Request>(bad.as_bytes()).is_err(),
            "accepted {bad}"
        );
    }
    // A reply carrying a form whose fields aren't a list is refused as a whole.
    let bad_form = r#"{"type":"present_form","request":{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":"AAAA","createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}}"#;
    assert!(decode_line::<Reply>(bad_form.as_bytes()).is_err());
}

#[test]
fn line_reader_bounds_lines_and_reports_partial_ones() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"type\":\"status\"}\n");
    input.extend_from_slice(b"{\"type\":\"pause\"}\n");
    let mut r = LineReader::new(Cursor::new(input));
    assert_eq!(r.read_message::<Request>().unwrap(), Some(Request::Status));
    assert_eq!(r.read_message::<Request>().unwrap(), Some(Request::Pause));
    assert_eq!(r.read_message::<Request>().unwrap(), None);

    let mut r = LineReader::new(Cursor::new(b"{\"type\":\"status\"}".to_vec()));
    assert_eq!(
        r.read_line().unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );

    // Exactly at the limit is fine; one byte more is refused without reading the whole stream.
    let mut at = vec![b' '; MAX_LINE_BYTES];
    at.push(b'\n');
    assert_eq!(
        LineReader::new(Cursor::new(at))
            .read_line()
            .unwrap()
            .unwrap()
            .len(),
        MAX_LINE_BYTES
    );
    let over = vec![b'x'; MAX_LINE_BYTES * 3];
    assert_eq!(
        LineReader::new(Cursor::new(over))
            .read_line()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert!(
        encode_line(&Request::CancelForm {
            id: "x".repeat(MAX_LINE_BYTES)
        })
        .is_err()
    );
}

#[test]
fn peer_checks() {
    assert!(peer_allowed(1000, 1000));
    assert!(!peer_allowed(0, 1000));
    assert!(!peer_allowed(1001, 1000));
    let (a, _b) = UnixStream::pair().unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(peer_uid(&a).unwrap(), own_uid());
        assert!(check_peer(&a).is_ok());
    } else {
        // Fail closed where credentials can't be read.
        assert!(check_peer(&a).is_err());
    }
}

#[test]
fn client_handshake_and_calls_skip_events() {
    let (client, server) = UnixStream::pair().unwrap();
    let agent = std::thread::spawn(move || {
        let mut reader = LineReader::new(server.try_clone().unwrap());
        let mut w = server;
        assert_eq!(
            reader.read_message::<Request>().unwrap(),
            Some(Request::Hello { version: 2 })
        );
        write_line(
            &mut w,
            &Reply::Hello {
                version: PROTOCOL_VERSION,
                agent_version: "9".into(),
            },
        )
        .unwrap();
        assert_eq!(
            reader.read_message::<Request>().unwrap(),
            Some(Request::Pause)
        );
        write_line(
            &mut w,
            &Reply::StatusChanged {
                status: AgentStatus::default(),
            },
        )
        .unwrap();
        write_line(&mut w, &Reply::Paused { paused: true }).unwrap();
    });
    let mut c = AgentClient::handshake(client).unwrap();
    assert_eq!(c.agent_version, "9");
    assert_eq!(
        c.call(&Request::Pause, REQUEST_TIMEOUT).unwrap(),
        Reply::Paused { paused: true }
    );
    agent.join().unwrap();
    assert!(c.next_event().unwrap().is_none());

    // A different protocol version is refused.
    let (client, server) = UnixStream::pair().unwrap();
    std::thread::spawn(move || {
        let mut reader = LineReader::new(server.try_clone().unwrap());
        let _ = reader.read_line();
        let mut w = server;
        write_line(
            &mut w,
            &Reply::Hello {
                version: 1,
                agent_version: "old".into(),
            },
        )
        .unwrap();
    });
    assert!(AgentClient::handshake(client).is_err());
}
