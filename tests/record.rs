mod common;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::Duration;

use common::{FakeServer, respond, stream_split};
use serde_json::{Value, json};

const KEY: &str = "sk-test-secret";
const OK: &str = r#"{"choices":[{"index":0,"message":{"content":"ok"},"finish_reason":"stop"}]}"#;

struct Run {
    output: Output,
    out: PathBuf,
}

impl Run {
    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }

    fn lines(&self) -> Vec<Value> {
        assert_eq!(self.output.status.code(), Some(0), "{}", self.stderr());
        let text = fs::read_to_string(&self.out).unwrap();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn response(&self, id: &str) -> Value {
        self.lines().into_iter().find(|l| l["id"] == id).unwrap()
    }
}

fn folder(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn record(test: &str, url: &str, requests: &str, extra: &[&str]) -> Run {
    let dir = folder(test);
    fs::write(dir.join("requests.jsonl"), requests).unwrap();
    record_in(dir, url, extra)
}

fn record_in(dir: PathBuf, url: &str, extra: &[&str]) -> Run {
    record_with_key(dir, url, extra, KEY)
}

fn record_with_key(dir: PathBuf, url: &str, extra: &[&str], key: &str) -> Run {
    let out = dir.join("out.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_llm-upgrade-gate"))
        .args(["record", "--url", url, "--requests"])
        .arg(dir.join("requests.jsonl"))
        .arg("--out")
        .arg(&out)
        .args(extra)
        .env("GATE_API_KEY", key)
        // Would send every request to a dead port if the proxy were used.
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env_remove("NO_PROXY")
        .output()
        .unwrap();
    Run { output, out }
}

fn line(id: &str, body: Value) -> String {
    json!({"id": id, "body": body}).to_string() + "\n"
}

fn chat(model: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": "hi"}]})
}

fn streamed(model: &str) -> Value {
    let mut body = chat(model);
    body["stream"] = json!(true);
    body
}

fn event(choice: Value) -> String {
    format!("data: {}\n\n", json!({"choices": [choice]}))
}

#[test]
fn records_streamed_text_and_tool_calls() {
    let server = FakeServer::start(|_, stream| {
        let tool = |delta: Value| event(json!({"index": 0, "delta": {"tool_calls": [delta]}}));
        let body = [
            event(json!({"index": 0, "delta": {"role": "assistant", "content": ""}})),
            event(json!({"index": 0, "delta": {"content": "Café "}})),
            event(json!({"index": 0, "delta": {"content": "🦀"}})),
            tool(json!({"index": 0, "id": "a", "function": {"name": "weather", "arguments": ""}})),
            tool(json!({"index": 1, "id": "b", "function": {"name": "time", "arguments": "{}"}})),
            tool(json!({"index": 0, "function": {"arguments": "{\"city\":"}})),
            tool(json!({"index": 0, "function": {"arguments": "\"Pune\"}"}})),
            event(json!({"index": 0, "delta": {}, "finish_reason": "tool_calls"})),
            "data: {\"choices\":[],\"usage\":{}}\n\ndata: [DONE]\n\n".to_string(),
        ]
        .concat();
        stream_split(stream, &body, 7);
    });
    let run = record("streamed", &server.url, &line("r1", streamed("m")), &[]);
    let got = run.response("r1");
    assert_eq!(got["error"], Value::Null);
    assert_eq!(got["status"], 200);
    assert_eq!(got["text"], "Café 🦀");
    assert_eq!(
        got["tool_calls"],
        json!([
            {"id": "a", "name": "weather", "arguments": "{\"city\":\"Pune\"}"},
            {"id": "b", "name": "time", "arguments": "{}"},
        ])
    );
    assert_eq!(got["finish_reason"], "tool_calls");
    assert!(got["ttft_ms"].as_u64().unwrap() <= got["total_ms"].as_u64().unwrap());
}

#[test]
fn records_plain_response_and_sends_body_unchanged() {
    let server = FakeServer::start(|_, stream| {
        let reply = json!({"choices": [{"index": 0, "finish_reason": "tool_calls", "message": {
            "content": null,
            "tool_calls": [{"id": "a", "type": "function",
                "function": {"name": "f", "arguments": "not json"}}]}}]});
        respond(stream, 200, "", &reply.to_string());
    });
    // Key order and number format must survive.
    let body = r#"{"z":1.0,"messages":[],  "a":{"y":1,"b":2}}"#;
    // Windows PowerShell writes a byte-order mark and CRLF line endings.
    let requests = format!(
        "\u{feff}{{\"id\":\"r1\",\"body\":{body},\"expect\":\"42\",\"group\":\"sums\"}}\r\n\r\n"
    );
    let url = format!("{}/v1/", server.url);
    let run = record("plain", &url, &requests, &["--label", "vllm 1"]);

    let lines = run.lines();
    assert_eq!(lines[0]["gate_recording"], 3);
    assert_eq!(lines[0]["label"], "vllm 1");
    assert_eq!(lines[0]["request_count"], 1);
    assert_eq!(lines[0]["requests_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(lines[1]["expect"], "42");
    assert_eq!(lines[1]["group"], "sums");
    assert_eq!(lines[1]["text"], "");
    assert_eq!(lines[1]["tool_calls"][0]["arguments"], "not json");
    assert_eq!(lines[1]["ttft_ms"], Value::Null);
    assert!(fs::read_to_string(&run.out).unwrap().contains(body));

    let received = server.received.lock().unwrap();
    assert_eq!(received[0].body, body);
    assert_eq!(received[0].path, "/v1/chat/completions");
    let headers = received[0].headers.to_lowercase();
    assert!(headers.contains(&format!("authorization: bearer {KEY}")));
    assert!(headers.contains("content-type: application/json"));
}

#[test]
fn saves_failures_without_retrying_or_leaking_the_key() {
    let elsewhere = FakeServer::start(|_, stream| respond(stream, 200, "", OK));
    let target = format!("location: {}/v1/chat/completions\r\n", elsewhere.url);
    let server = FakeServer::start(move |body, stream| {
        let partial = event(json!({"index": 0, "delta": {"content": "part"}}));
        match body["model"].as_str().unwrap() {
            "http-500" => respond(stream, 500, "", &format!("bad key {KEY}")),
            "long-error" => respond(stream, 500, "", &format!("{}{KEY}", "x".repeat(1990))),
            "redirect" => respond(stream, 307, &target, ""),
            "bad-json" => respond(stream, 200, "", "{oops"),
            "no-choices" => respond(stream, 200, "", "{}"),
            "slow" => {
                stream_split(stream, &partial, 1000);
                sleep(Duration::from_secs(3));
            }
            "cut-off" => stream_split(stream, &partial, 1000),
            "stream-error" => {
                let error = "data: {\"error\":{\"message\":\"engine died\"}}\n\n";
                stream_split(stream, &(partial + error), 1000);
            }
            "hang-up" => {}
            other => panic!("unexpected model {other}"),
        }
    });
    let plain = [
        "http-500",
        "long-error",
        "redirect",
        "bad-json",
        "no-choices",
        "hang-up",
    ];
    let streams = ["slow", "cut-off", "stream-error"];
    let requests: String = plain
        .iter()
        .map(|m| line(m, chat(m)))
        .chain(streams.iter().map(|m| line(m, streamed(m))))
        .collect();
    let run = record("failures", &server.url, &requests, &["--timeout", "1"]);

    let error = |id: &str| run.response(id)["error"].as_str().unwrap().to_string();
    assert_eq!(run.response("http-500")["status"], 500);
    assert_eq!(error("http-500"), "HTTP 500: bad key [redacted]");
    assert_eq!(run.response("redirect")["status"], 307);
    assert!(error("bad-json").contains("{oops"));
    assert!(error("no-choices").contains("no choices"));
    assert_eq!(run.response("hang-up")["status"], Value::Null);
    assert!(!error("hang-up").is_empty());
    assert!(error("slow").contains("timed out"));
    assert!(error("cut-off").contains("ended early"));
    assert!(error("stream-error").contains("engine died"));
    for id in streams {
        assert_eq!(run.response(id)["text"], "part", "{id}");
    }

    assert!(!error("long-error").contains("sk-"));
    assert_eq!(server.received.lock().unwrap().len(), 9);
    assert!(elsewhere.received.lock().unwrap().is_empty());
    assert!(!fs::read_to_string(&run.out).unwrap().contains(KEY));
    assert!(run.stderr().contains("9 failed"), "{}", run.stderr());
    assert!(!run.stderr().contains(KEY));
}

#[test]
fn removes_a_key_echoed_in_a_successful_reply() {
    let server = FakeServer::start(|_, stream| {
        let echo = format!("Bearer {KEY}");
        let reply = json!({"choices": [{"message": {"content": echo, "tool_calls":
            [{"id": echo, "function": {"name": echo, "arguments": echo}}]}, "finish_reason": echo}]});
        respond(stream, 200, "", &reply.to_string());
    });
    let run = record("echo", &server.url, &line("a", chat("m")), &[]);
    assert_eq!(run.response("a")["text"], "Bearer [redacted]");
    assert!(!fs::read_to_string(&run.out).unwrap().contains(KEY));
    assert!(!run.stderr().contains("fewer than 12"));
}

/// A short key can be an ordinary word, so removing it could change a correct answer.
#[test]
fn warns_that_a_short_key_is_not_removed_from_replies() {
    let server = FakeServer::start(|_, stream| respond(stream, 200, "", OK));
    let dir = folder("short-key");
    fs::write(dir.join("requests.jsonl"), line("a", chat("m"))).unwrap();
    let run = record_with_key(dir, &server.url, &[], "ok");
    assert_eq!(run.response("a")["text"], "ok");
    assert!(run.stderr().contains("fewer than 12"), "{}", run.stderr());
}

#[test]
fn reports_every_bad_line_before_sending() {
    let server = FakeServer::start(|_, stream| respond(stream, 200, "", OK));
    let mut two_choices = chat("m");
    two_choices["n"] = json!(2);
    let requests = [
        line("a", chat("m")),
        "{oops\n".into(),
        line("a", chat("m")),
        line("b", json!({"model": "m"})),
        line("c", two_choices),
        "{\"id\":\"d\",\"body\":{\"messages\":[]},\"at_sm\":5}\n".into(),
        "{\"id\":\"e\",\"body\":{\"messages\":[]},\"expect_tools\":[{\"name\":\"pay\"}]}\n".into(),
        "{\"id\":\"f\",\"body\":{\"messages\":[]},\"expect_tools\":[{\"name\":\"f\",\"args\":{}}]}\n".into(),
        "{\"id\":\"g\",\"body\":{\"messages\":[]},\"group\":\" \"}\n".into(),
    ]
    .concat();
    let run = record("bad-lines", &server.url, &requests, &[]);
    assert_eq!(run.output.status.code(), Some(3));
    let stderr = run.stderr();
    for expected in [
        "line 2:",
        "line 3: duplicate id \"a\", first used on line 1",
        "line 4: body needs a `messages` array",
        "line 5: `n` above 1",
        "line 6: unknown field `at_sm`",
        "line 7: `expect_tools` names \"pay\", which the request does not offer",
        "line 8: unknown field `args`",
        "line 9: `group` must not be empty",
    ] {
        assert!(
            stderr.contains(expected),
            "missing {expected:?} in {stderr}"
        );
    }
    assert!(server.received.lock().unwrap().is_empty());
    assert!(!run.out.exists());
}

#[test]
fn refuses_to_overwrite_and_reports_usage_errors_as_3() {
    let server = FakeServer::start(|_, stream| respond(stream, 200, "", OK));
    let dir = folder("overwrite");
    fs::write(dir.join("requests.jsonl"), line("a", chat("m"))).unwrap();
    fs::write(dir.join("out.jsonl"), "precious").unwrap();
    let run = record_in(dir.clone(), &server.url, &[]);
    assert_eq!(run.output.status.code(), Some(3));
    assert_eq!(fs::read_to_string(&run.out).unwrap(), "precious");
    assert!(server.received.lock().unwrap().is_empty());

    fs::remove_file(&run.out).unwrap();
    for (url, extra) in [
        (server.url.as_str(), ["--concurrency", "0"]),
        ("localhost:8000", ["--concurrency", "1"]),
        ("http://user:pass@localhost", ["--concurrency", "1"]),
    ] {
        let run = record_in(dir.clone(), url, &extra);
        assert_eq!(run.output.status.code(), Some(3), "{url}");
        assert!(!run.out.exists());
    }
}

#[test]
fn respects_the_concurrency_limit() {
    let (now, peak) = (AtomicUsize::new(0), Arc::new(AtomicUsize::new(0)));
    let seen = peak.clone();
    let server = FakeServer::start(move |_, stream| {
        seen.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        sleep(Duration::from_millis(50));
        now.fetch_sub(1, Ordering::SeqCst);
        respond(stream, 200, "", OK);
    });
    let requests: String = (0..12).map(|i| line(&i.to_string(), chat("m"))).collect();
    let run = record("limit", &server.url, &requests, &["--concurrency", "3"]);
    assert_eq!(run.lines().len(), 13);
    assert_eq!(peak.load(Ordering::SeqCst), 3);
}

#[test]
fn follows_at_ms_and_saves_how_late_a_send_was() {
    let server = FakeServer::start(|_, stream| {
        sleep(Duration::from_millis(400));
        respond(stream, 200, "", OK);
    });
    // Out of order, and starting from a clock time rather than zero.
    let requests: String = [("late", 1_700_000_000_600u64), ("first", 1_700_000_000_000)]
        .iter()
        .map(|(id, at)| json!({"id": id, "body": chat(id), "at_ms": at}).to_string() + "\n")
        .collect();
    let run = record("timing", &server.url, &requests, &[]);
    assert!(run.response("late")["late_ms"].as_u64().unwrap() < 300);
    {
        let received = server.received.lock().unwrap();
        assert!(received[0].body.contains("first"));
        assert!(received[1].at - received[0].at >= Duration::from_millis(500));
    }

    let requests = requests.replace("600", "100");
    let run = record("blocked", &server.url, &requests, &["--concurrency", "1"]);
    assert!(run.response("late")["late_ms"].as_u64().unwrap() >= 200);
}
