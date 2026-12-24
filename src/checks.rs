use std::collections::HashMap;

use jsonschema::Validator;
use serde_json::Value;

use crate::requests::ExpectedCall;
use crate::response::{Response, ToolCall};

pub const NAMES: [&str; 7] = [
    "completed",
    "not_truncated",
    "valid_json",
    "valid_tool_call",
    "same_tool_choice",
    "expected_answer",
    "expected_tools",
];
pub const SAME_TOOL_CHOICE: usize = 4;

/// `None` means the check does not apply. An error says why it failed.
pub type Outcome = Option<Result<(), String>>;
/// One outcome per check, in the order of `NAMES`.
pub type Outcomes = [Outcome; NAMES.len()];

/// What one request asks of its response.
#[derive(Default)]
pub struct Needs {
    pub json: bool,
    json_schema: Option<Validator>,
    /// Empty when the request offers no tools.
    tools: HashMap<String, Option<Validator>>,
    expect: Option<String>,
    expect_tools: Option<Vec<ExpectedCall>>,
    /// A schema could not be read, so only JSON syntax is checked against it.
    pub unread_schema: bool,
}

impl Needs {
    pub fn new(
        body: &Value,
        expect: Option<String>,
        expect_tools: Option<Vec<ExpectedCall>>,
    ) -> Self {
        let mut needs = Self {
            expect,
            expect_tools,
            ..Self::default()
        };
        let format = &body["response_format"];
        needs.json = matches!(format["type"].as_str(), Some("json_object" | "json_schema"));
        needs.json_schema = needs.compile(format["json_schema"].get("schema"));
        for tool in body["tools"].as_array().into_iter().flatten() {
            let function = &tool["function"];
            if let Some(name) = function["name"].as_str() {
                let schema = needs.compile(function.get("parameters"));
                needs.tools.insert(name.to_string(), schema);
            }
        }
        needs
    }

    fn compile(&mut self, schema: Option<&Value>) -> Option<Validator> {
        let schema = schema.filter(|s| !s.is_null())?;
        let validator = jsonschema::validator_for(schema).ok();
        self.unread_schema |= validator.is_none();
        validator
    }

    /// Whether anything beyond completion and length can be judged.
    pub fn checks_content(&self) -> bool {
        self.json || !self.tools.is_empty() || self.expect.is_some() || self.expect_tools.is_some()
    }

    /// Runs every check. `old` is the first recording's response.
    pub fn check(&self, response: &Response, old: &Response) -> Outcomes {
        let has_tools = !self.tools.is_empty();
        let compare_tools = has_tools && completed(old).is_ok();
        if let Err(reason) = completed(response) {
            let failed = |applies: bool| applies.then(|| Err(reason.clone()));
            return [
                failed(true),
                None,
                failed(self.json),
                None,
                failed(compare_tools),
                failed(self.expect.is_some()),
                failed(self.expect_tools.is_some()),
            ];
        }
        let called = !response.tool_calls.is_empty();
        let only_called = called && response.text.trim().is_empty();
        [
            Some(Ok(())),
            Some(match response.finish_reason.as_deref() {
                Some("length") => Err("stopped at the length limit".into()),
                _ => Ok(()),
            }),
            (self.json && !only_called)
                .then(|| valid_json(&response.text, self.json_schema.as_ref())),
            called.then(|| self.valid_tool_calls(response)),
            compare_tools.then(|| same_tools(response, old)),
            self.expect.as_ref().map(|expect| {
                if response.text.trim() == expect.trim() {
                    Ok(())
                } else {
                    Err(format!("expected {expect:?}"))
                }
            }),
            self.expect_tools
                .as_ref()
                .map(|expect| expected_tools(expect, &response.tool_calls)),
        ]
    }

    fn valid_tool_calls(&self, response: &Response) -> Result<(), String> {
        for call in &response.tool_calls {
            let name = &call.name;
            let schema = self
                .tools
                .get(name)
                .ok_or_else(|| format!("unknown tool {name:?}"))?;
            valid_json(&call.arguments, schema.as_ref())
                .map_err(|e| format!("{name} arguments: {e}"))?;
        }
        Ok(())
    }
}

pub fn completed(response: &Response) -> Result<(), String> {
    if let Some(error) = &response.error {
        Err(error.clone())
    } else if let Some(reason @ ("abort" | "error")) = response.finish_reason.as_deref() {
        Err(format!("the server stopped early: {reason}"))
    } else if response.text.trim().is_empty() && response.tool_calls.is_empty() {
        Err("no text and no tool call".into())
    } else {
        Ok(())
    }
}

fn valid_json(text: &str, schema: Option<&Validator>) -> Result<(), String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("not valid JSON: {e}"))?;
    match schema {
        Some(schema) => schema
            .validate(&value)
            .map_err(|e| format!("breaks the schema: {e}")),
        None => Ok(()),
    }
}

fn same_tools(response: &Response, old: &Response) -> Result<(), String> {
    // Sorted, because parallel calls have no order. Repeats count: paying twice is not the same.
    fn names(response: &Response) -> Vec<&str> {
        let mut names: Vec<_> = response.tool_calls.iter().map(|c| &*c.name).collect();
        names.sort_unstable();
        names
    }
    let (now, before) = (names(response), names(old));
    if now == before {
        Ok(())
    } else {
        Err(format!("called {now:?} instead of {before:?}"))
    }
}

/// The same calls in any order, because parallel calls have none.
fn expected_tools(expected: &[ExpectedCall], calls: &[ToolCall]) -> Result<(), String> {
    if expected.len() == calls.len() && can_pair(expected, calls) {
        return Ok(());
    }
    if expected.is_empty() {
        return Err("expected no tool call".into());
    }
    let list: Vec<_> = expected
        .iter()
        .map(|c| format!("{} {}", c.name, Value::from(c.arguments.clone())))
        .collect();
    Err(format!("expected {}", list.join(" and ")))
}

/// Whether each expected call can have a call of its own. One call can fit several of them.
fn can_pair(expected: &[ExpectedCall], calls: &[ToolCall]) -> bool {
    let fits: Vec<Vec<bool>> = expected
        .iter()
        .map(|e| calls.iter().map(|c| fits(e, c)).collect())
        .collect();
    let mut owners = vec![None; calls.len()];
    (0..expected.len()).all(|e| claim(e, &fits, &mut owners, &mut vec![false; calls.len()]))
}

/// Gives expected call `e` a call, moving earlier owners to another one if needed.
fn claim(e: usize, fits: &[Vec<bool>], owners: &mut [Option<usize>], tried: &mut [bool]) -> bool {
    for call in 0..owners.len() {
        if !fits[e][call] || std::mem::replace(&mut tried[call], true) {
            continue;
        }
        if owners[call].is_none_or(|owner| claim(owner, fits, owners, tried)) {
            owners[call] = Some(e);
            return true;
        }
    }
    false
}

fn fits(expected: &ExpectedCall, call: &ToolCall) -> bool {
    if expected.name != call.name {
        return false;
    }
    let given: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    expected
        .arguments
        .iter()
        .all(|(key, value)| given.get(key).is_some_and(|given| same_value(value, given)))
}

/// Like `==`, but 5 and 5.0 are the same number.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        // Whole numbers are compared exactly: a long account number does not fit in an f64.
        (Value::Number(x), Value::Number(y)) if x.is_f64() || y.is_f64() => {
            x.as_f64() == y.as_f64()
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, x)| y.get(key).is_some_and(|y| same_value(x, y)))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(text: &str) -> Response {
        Response {
            text: text.into(),
            ..Response::default()
        }
    }

    fn call(name: &str, arguments: &str) -> Response {
        Response {
            tool_calls: vec![ToolCall {
                name: name.into(),
                arguments: arguments.into(),
                ..ToolCall::default()
            }],
            ..Response::default()
        }
    }

    /// One letter per check: p pass, F fail, - not applicable.
    fn letters(needs: &Needs, response: &Response, old: &Response) -> String {
        needs
            .check(response, old)
            .iter()
            .map(|o| match o {
                None => '-',
                Some(Ok(())) => 'p',
                Some(Err(_)) => 'F',
            })
            .collect()
    }

    #[test]
    fn judges_each_kind_of_response() {
        let schema = json!({"type": "object", "properties": {"a": {"type": "integer"}},
            "required": ["a"], "additionalProperties": false});
        let plain = Needs::new(&json!({}), None, None);
        let answer = Needs::new(&json!({}), Some("42\n".into()), None);
        let any_json = Needs::new(
            &json!({"response_format": {"type": "json_object"}}),
            None,
            None,
        );
        let strict = Needs::new(
            &json!({"response_format": {"type": "json_schema", "json_schema": {"schema": schema}}}),
            None,
            None,
        );
        let tools = Needs::new(
            &json!({"tools": [{"function": {"name": "f", "parameters": schema}},
                {"function": {"name": "g"}}]}),
            None,
            None,
        );
        let error = Response {
            error: Some("HTTP 500".into()),
            ..text("part")
        };
        let cut = Response {
            finish_reason: Some("length".into()),
            ..text("{\"a\"")
        };
        let stopped = |reason: &str| Response {
            finish_reason: Some(reason.into()),
            ..text("part")
        };
        let ok = text("hi");
        let f = call("f", "{\"a\":1}");
        let mut twice = f.clone();
        twice.tool_calls.extend(f.tool_calls.clone());
        for (needs, response, old, expected) in [
            (&plain, &ok, &ok, "pp-----"),
            (&plain, &text(" \n"), &ok, "F------"),
            (&plain, &error, &ok, "F------"),
            (&plain, &cut, &ok, "pF-----"),
            (&plain, &stopped("abort"), &ok, "F------"),
            (&plain, &stopped("error"), &ok, "F------"),
            (&plain, &f, &ok, "pp-F---"),
            (&answer, &text(" 42 "), &ok, "pp---p-"),
            (&answer, &text("42."), &ok, "pp---F-"),
            (&answer, &error, &ok, "F----F-"),
            (&any_json, &text(" [1] "), &ok, "ppp----"),
            (&any_json, &text("```json\n{}\n```"), &ok, "ppF----"),
            (&any_json, &cut, &ok, "pFF----"),
            (&any_json, &error, &ok, "F-F----"),
            (&strict, &text("{\"a\":1}"), &ok, "ppp----"),
            (&strict, &text("{\"a\":\"1\"}"), &ok, "ppF----"),
            (&tools, &f, &f, "pp-pp--"),
            (&tools, &call("f", "{\"b\":1}"), &f, "pp-Fp--"),
            (&tools, &call("f", ""), &f, "pp-Fp--"),
            (&tools, &call("g", "{}"), &f, "pp-pF--"),
            (&tools, &call("h", "{}"), &f, "pp-FF--"),
            (&tools, &ok, &f, "pp--F--"),
            (&tools, &ok, &ok, "pp--p--"),
            (&tools, &error, &f, "F---F--"),
            (&tools, &f, &error, "pp-p---"),
            (&tools, &twice, &f, "pp-pF--"),
            (&tools, &twice, &twice, "pp-pp--"),
        ] {
            let got = letters(needs, response, old);
            assert_eq!(got, expected, "{:?} {:?}", response.text, response.error);
        }
        assert!(!plain.checks_content());
        assert!(answer.checks_content() && any_json.checks_content() && tools.checks_content());
    }

    #[test]
    fn unreadable_schema_still_checks_syntax() {
        // A remote reference must never be fetched.
        for schema in [json!({"type": 5}), json!({"$ref": "http://127.0.0.1:9/x"})] {
            let format = json!({"type": "json_schema", "json_schema": {"schema": schema}});
            let needs = Needs::new(&json!({"response_format": format}), None, None);
            assert!(needs.unread_schema);
            assert_eq!(letters(&needs, &text("{}"), &text("x")), "ppp----");
            assert_eq!(letters(&needs, &text("{"), &text("x")), "ppF----");
        }
    }

    /// Trying every order took 17 seconds for 11 calls.
    #[test]
    fn pairs_many_calls_quickly() {
        let mut expect = vec![json!({"name": "f"}); 40];
        expect.push(json!({"name": "f", "arguments": {"city": "Rome"}}));
        let expect = serde_json::from_value(expect.into()).unwrap();
        let mut response = Response::default();
        for _ in 0..41 {
            let more = call("f", r#"{"city":"Oslo"}"#).tool_calls;
            response.tool_calls.extend(more);
        }
        let needs = Needs::new(&json!({}), None, Some(expect));
        let passes = |r: &Response| needs.check(r, r)[NAMES.len() - 1] == Some(Ok(()));
        assert!(!passes(&response));
        response.tool_calls[0].arguments = r#"{"city":"Rome"}"#.into();
        assert!(passes(&response));
    }

    #[test]
    fn compares_tool_calls_with_the_expected_ones() {
        let calls = |calls: &[(&str, &str)]| Response {
            tool_calls: calls
                .iter()
                .map(|(name, arguments)| ToolCall {
                    id: String::new(),
                    name: name.to_string(),
                    arguments: arguments.to_string(),
                })
                .collect(),
            ..Response::default()
        };
        let pay = json!([{"name": "pay", "arguments": {"to": "Asha", "amount": 5}}]);
        let any_pay = json!([{"name": "pay"}]);
        // The first entry also accepts Rome, so matching in order would wrongly fail.
        let two = json!([{"name": "f"}, {"name": "f", "arguments": {"city": "Rome"}}]);
        let big = json!([{"name": "pay", "arguments": {"to": 9_007_199_254_740_993_u64}}]);
        let ok = r#"{"to":"Asha","amount":5}"#;
        for (expected, response, passes) in [
            (&pay, calls(&[("pay", ok)]), true),
            (
                &pay,
                calls(&[("pay", r#"{"amount":5.0,"to":"Asha"}"#)]),
                true,
            ),
            (
                &pay,
                calls(&[("pay", r#"{"to":"Asha","amount":5,"note":"x"}"#)]),
                true,
            ),
            (
                &pay,
                calls(&[("pay", r#"{"to":"Bruno","amount":5}"#)]),
                false,
            ),
            (
                &pay,
                calls(&[("pay", r#"{"to":"Asha","amount":"5"}"#)]),
                false,
            ),
            (&pay, calls(&[("pay", r#"{"to":"Asha"}"#)]), false),
            (&pay, calls(&[("pay", "{oops")]), false),
            (&pay, calls(&[("refund", ok)]), false),
            (&pay, calls(&[("pay", ok), ("pay", ok)]), false),
            (&pay, text("I paid Asha."), false),
            (&any_pay, calls(&[("pay", "{oops")]), true),
            (
                &two,
                calls(&[("f", r#"{"city":"Rome"}"#), ("f", r#"{"city":"Oslo"}"#)]),
                true,
            ),
            (
                &two,
                calls(&[("f", r#"{"city":"Oslo"}"#), ("f", "{}")]),
                false,
            ),
            (&big, calls(&[("pay", r#"{"to":9007199254740993}"#)]), true),
            (&big, calls(&[("pay", r#"{"to":9007199254740992}"#)]), false),
            (&json!([]), text("You're welcome."), true),
            (&json!([]), calls(&[("pay", ok)]), false),
            (
                &json!([]),
                Response {
                    error: Some("HTTP 500".into()),
                    ..text("")
                },
                false,
            ),
        ] {
            let expect = serde_json::from_value(expected.clone()).unwrap();
            let needs = Needs::new(&json!({}), None, Some(expect));
            assert!(needs.checks_content());
            let outcome = needs.check(&response, &text("x"))[NAMES.len() - 1].clone();
            assert_eq!(
                outcome.unwrap().is_ok(),
                passes,
                "{expected} {:?}",
                response.text
            );
        }
    }
}
