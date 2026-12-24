mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{FakeServer, respond};
use serde_json::{Value, json};

fn folder(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("compare-{test}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a recording of `n` responses, each a plain answer changed by `edit`.
fn recording(dir: &Path, name: &str, n: usize, edit: impl Fn(usize, &mut Value)) {
    let header = json!({"gate_recording": 1, "requests_sha256": "h", "request_count": n});
    let mut text = header.to_string() + "\n";
    for index in 0..n {
        let mut line = json!({"id": format!("r{index}"), "body": {"messages": []}, "expect": "ok",
            "status": 200, "error": null, "text": "ok", "tool_calls": [],
            "finish_reason": "stop", "ttft_ms": null, "total_ms": 5});
        edit(index, &mut line);
        text += &(line.to_string() + "\n");
    }
    fs::write(dir.join(name), text).unwrap();
}

fn compare(dir: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_llm-upgrade-gate"))
        .current_dir(dir)
        .args([
            "compare",
            "--old",
            "old",
            "--control",
            "control",
            "--new",
            "new",
        ])
        .args(extra)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn exit_code_follows_the_verdict() {
    let dir = folder("codes");
    let same = |_: usize, _: &mut Value| {};
    let wrong = |index: usize, line: &mut Value| {
        if index < 40 {
            line["text"] = json!("\u{1b}[31mno\u{9b}2J\u{202e}\nsecond");
        }
    };
    recording(&dir, "old", 200, same);
    recording(&dir, "control", 200, same);
    recording(&dir, "new", 200, same);
    let pass = compare(&dir, &[]);
    assert_eq!(code(&pass), 0, "{}", stdout(&pass));
    assert!(stdout(&pass).starts_with("PASS"));
    // 200 clean requests are not enough for a one-point margin.
    let undecided = compare(&dir, &["--margin", "1"]);
    assert_eq!(code(&undecided), 2);
    assert!(stdout(&undecided).contains("needs 268 requests"));

    recording(&dir, "new", 200, wrong);
    let fail = compare(&dir, &[]);
    assert_eq!(code(&fail), 1);
    let text = stdout(&fail);
    assert!(text.contains("expected_answer: 40 newly failing, showing 5"));
    assert!(text.contains("| [31mno2J"), "{text}");
    assert!(!text.contains(['\u{1b}', '\u{9b}', '\u{202e}']));

    let raw = stdout(&compare(&dir, &["--json"]));
    assert!(!raw.contains(['\u{1b}', '\u{9b}', '\u{202e}']));
    let report: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(report["verdict"], "FAIL");
    let check = &report["checks"][2];
    assert_eq!(check["name"], "expected_answer");
    assert_eq!(check["new_rate"], 0.2);
    assert_eq!(check["examples"].as_array().unwrap().len(), 5);
    assert_eq!(
        check["examples"][0]["new"]["text"],
        "\u{1b}[31mno\u{9b}2J\u{202e}\nsecond"
    );
    assert_eq!(report["text_changes"]["new"]["changed"], 40);

    // If the old setup is just as bad against itself, it cannot be judged.
    recording(&dir, "control", 200, wrong);
    let unstable = compare(&dir, &[]);
    assert_eq!(code(&unstable), 2);
    assert!(stdout(&unstable).contains("too unstable to judge"));
}

fn fail_first(count: usize) -> impl Fn(usize, &mut Value) {
    move |index, line| {
        if index < count {
            line["error"] = json!("HTTP 500");
        }
    }
}

#[test]
fn does_not_pass_when_the_old_runs_cannot_be_trusted() {
    let dir = folder("untrusted");
    // Nothing ever worked, so nothing could get worse.
    for name in ["old", "control", "new"] {
        recording(&dir, name, 200, fail_first(200));
    }
    let output = compare(&dir, &[]);
    assert_eq!(code(&output), 2, "{}", stdout(&output));
    assert!(stdout(&output).contains("completed: the old setup failed every time"));

    // One bad old run must not excuse the new one.
    recording(&dir, "old", 500, fail_first(50));
    recording(&dir, "control", 500, fail_first(0));
    recording(&dir, "new", 500, fail_first(45));
    let output = compare(&dir, &[]);
    assert_eq!(code(&output), 2, "{}", stdout(&output));
    assert!(stdout(&output).contains("too unstable to judge"));
}

/// 200 requests in 20 groups of 10 are worth 20, far too few for a PASS.
#[test]
fn grouped_requests_count_as_one_piece_of_evidence() {
    let dir = folder("groups");
    let grouped =
        |index: usize, line: &mut Value| line["group"] = json!(format!("g{}", index / 10));
    for name in ["old", "control", "new"] {
        recording(&dir, name, 200, grouped);
    }
    let output = compare(&dir, &[]);
    assert_eq!(code(&output), 2, "{}", stdout(&output));
    let text = stdout(&output);
    assert!(
        text.contains("expected_answer: 200 requests count as 20 separate ones"),
        "{text}"
    );
    assert!(text.contains("needs 133 separate requests"), "{text}");
    let report: Value = serde_json::from_str(&stdout(&compare(&dir, &["--json"]))).unwrap();
    assert_eq!(report["checks"][2]["requests"], 200);
    assert_eq!(report["checks"][2]["evidence"], 20.0);

    // 100 alone and 100 in one group: 200 x 200 / (100 x 1 + 100 x 100).
    recording(&dir, "old", 200, |index, line| {
        if index < 100 {
            line["group"] = json!("big");
        }
    });
    let report: Value = serde_json::from_str(&stdout(&compare(&dir, &["--json"]))).unwrap();
    let evidence = report["checks"][2]["evidence"].as_f64().unwrap();
    assert!((evidence - 40000.0 / 10100.0).abs() < 1e-9, "{evidence}");
}

#[test]
fn says_when_nothing_checks_the_content() {
    let dir = folder("coverage");
    for name in ["old", "control", "new"] {
        recording(&dir, name, 200, |index, line| {
            if index >= 50 {
                line["expect"] = Value::Null;
            }
        });
    }
    let output = compare(&dir, &["--margin", "10"]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("150 of 200 requests had no content check"));
}

#[test]
fn refuses_recordings_it_cannot_compare() {
    let dir = folder("refuse");
    let same = |_: usize, _: &mut Value| {};
    for name in ["old", "control", "new"] {
        recording(&dir, name, 3, same);
    }
    let refuses = |reason: &str| {
        let output = compare(&dir, &[]);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(code(&output), 3, "{stderr}");
        assert!(stderr.contains(reason), "{stderr}");
        assert!(output.stdout.is_empty());
    };
    let good = fs::read_to_string(dir.join("new")).unwrap();
    let change = |text: String| fs::write(dir.join("new"), text).unwrap();

    change(good.replace("\"h\"", "\"other\""));
    refuses("different request files");
    change(good.lines().take(3).collect::<Vec<_>>().join("\n"));
    refuses("2 of 3 responses");
    change(good[..good.len() - 20].to_string());
    refuses("damaged or incomplete at response 3");
    change(good.replace("\"r2\"", "\"r1\""));
    refuses("no response for \"r2\"");
    change(good.replace("\"gate_recording\":1", "\"gate_recording\":4"));
    refuses("unsupported format version 4");
    change("hello".into());
    refuses("not an llm-upgrade-gate recording");
    fs::remove_file(dir.join("new")).unwrap();
    refuses("cannot read");

    change(good);
    assert_eq!(code(&compare(&dir, &["--margin", "-1"])), 3);
    assert_eq!(code(&compare(&dir, &["--margin", "NaN"])), 3);
    let output = Command::new(env!("CARGO_BIN_EXE_llm-upgrade-gate"))
        .current_dir(&dir)
        .args([
            "compare",
            "--old",
            "old",
            "--control",
            "./old",
            "--new",
            "new",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&output), 3);
    assert!(String::from_utf8_lossy(&output.stderr).contains("given twice"));
}

/// Records `out` from a server that always sends `reply`, using the file `requests`.
fn record(dir: &Path, out: &str, reply: &Value) {
    let _ = fs::remove_file(dir.join(out));
    let reply = reply.to_string();
    let server = FakeServer::start(move |_, stream| respond(stream, 200, "", &reply));
    let status = Command::new(env!("CARGO_BIN_EXE_llm-upgrade-gate"))
        .current_dir(dir)
        .args(["record", "--requests", "requests", "--out", out, "--url"])
        .arg(&server.url)
        .status()
        .unwrap();
    assert!(status.success());
}

fn write_requests(dir: &Path, request: &Value) {
    let mut request = request.clone();
    let lines: String = (0..150)
        .map(|index| {
            request["id"] = json!(format!("r{index}"));
            request.to_string() + "\n"
        })
        .collect();
    fs::write(dir.join("requests"), lines).unwrap();
}

/// Compares, expects FAIL, and returns the names of the checks that failed.
fn failed_checks(dir: &Path) -> Vec<String> {
    let output = compare(dir, &["--json"]);
    assert_eq!(code(&output), 1);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(report["report_version"], 1);
    let checks = report["checks"].as_array().unwrap().iter();
    checks
        .filter(|c| c["verdict"] == "FAIL")
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect()
}

/// A reply that calls `pay` once for each name.
fn pay(names: &[&str]) -> Value {
    let calls: Vec<_> = names
        .iter()
        .map(|to| {
            json!({"id": "a", "function":
                {"name": "pay", "arguments": json!({"to": to}).to_string()}})
        })
        .collect();
    json!({"choices": [{"finish_reason": "tool_calls", "message": {"tool_calls": calls}}]})
}

fn pay_request() -> Value {
    json!({"body": {"messages": [], "tools": [{"type": "function", "function": {"name": "pay",
        "parameters": {"type": "object", "properties": {"to": {"type": "string"}},
            "required": ["to"]}}}]}})
}

/// The whole workflow. With the wrong tool parser, a server returns tool calls as plain text.
#[test]
fn catches_a_wrong_tool_parser() {
    let dir = folder("parser");
    write_requests(&dir, &pay_request());
    for out in ["old", "control", "new"] {
        record(&dir, out, &pay(&["Asha"]));
    }
    let output = compare(&dir, &[]);
    assert_eq!(code(&output), 0, "{}", stdout(&output));

    let text = "<tool_call>{\"name\":\"pay\",\"arguments\":{\"to\":\"Asha\"}}</tool_call>";
    let bad = json!({"choices": [{"finish_reason": "stop", "message": {"content": text}}]});
    record(&dir, "new", &bad);
    assert_eq!(failed_checks(&dir), ["same_tool_choice"]);

    record(&dir, "new", &pay(&["Asha", "Asha"]));
    assert_eq!(failed_checks(&dir), ["same_tool_choice"], "paid twice");
}

/// Same tool, valid arguments, wrong value: only `expect_tools` can see this.
#[test]
fn catches_valid_but_wrong_tool_arguments() {
    let dir = folder("arguments");
    let mut request = pay_request();
    request["expect_tools"] = json!([{"name": "pay", "arguments": {"to": "Asha"}}]);
    write_requests(&dir, &request);
    for (out, to) in [("old", "Asha"), ("control", "Asha"), ("new", "Bruno")] {
        record(&dir, out, &pay(&[to]));
    }
    assert_eq!(failed_checks(&dir), ["expected_tools"]);
}

#[test]
fn published_demo_reports_still_match() {
    for (folder, names) in [
        ("demo", ["no-change", "wrong-parser", "quantized"]),
        (
            "demo/llama-cpp",
            ["no-change", "wrong-template", "quantized"],
        ),
    ] {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        for name in names {
            let output = Command::new(env!("CARGO_BIN_EXE_llm-upgrade-gate"))
                .current_dir(&folder)
                .args([
                    "compare",
                    "--old",
                    "old-1.jsonl",
                    "--control",
                    "old-2.jsonl",
                ])
                .args(["--new", &format!("{name}.jsonl")])
                .output()
                .unwrap();
            let published = fs::read_to_string(folder.join(format!("{name}.txt"))).unwrap();
            assert!(
                stdout(&output) == published,
                "{name} in {}",
                folder.display()
            );
        }
    }
}
