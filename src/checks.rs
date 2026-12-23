use std::collections::{BTreeSet, HashMap};

use jsonschema::Validator;
use serde_json::Value;

use crate::response::Response;

pub const NAMES: [&str; 6] = [
    "completed",
    "not_truncated",
    "valid_json",
    "valid_tool_call",
    "same_tool_choice",
    "expected_answer",
];
pub const SAME_TOOL_CHOICE: usize = 4;

/// `None` means the check does not apply. An error says why it failed.
pub type Outcome = Option<Result<(), String>>;

/// What one request asks of its response.
#[derive(Default)]
pub struct Needs {
    pub json: bool,
    json_schema: Option<Validator>,
    /// Empty when the request offers no tools.
    tools: HashMap<String, Option<Validator>>,
    expect: Option<String>,
    /// A schema could not be read, so only JSON syntax is checked against it.
    pub unread_schema: bool,
}

impl Needs {
    pub fn new(body: &Value, expect: Option<String>) -> Self {
        let mut needs = Self {
            expect,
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
        self.json || !self.tools.is_empty() || self.expect.is_some()
    }

    /// Runs every check, in the order of `NAMES`. `old` is the first recording's response.
    pub fn check(&self, response: &Response, old: &Response) -> [Outcome; 6] {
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
    fn names(response: &Response) -> BTreeSet<&str> {
        response.tool_calls.iter().map(|c| &*c.name).collect()
    }
    let (now, before) = (names(response), names(old));
    if now == before {
        Ok(())
    } else {
        Err(format!("called {now:?} instead of {before:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::response::ToolCall;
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
        let plain = Needs::new(&json!({}), None);
        let answer = Needs::new(&json!({}), Some("42\n".into()));
        let any_json = Needs::new(&json!({"response_format": {"type": "json_object"}}), None);
        let strict = Needs::new(
            &json!({"response_format": {"type": "json_schema", "json_schema": {"schema": schema}}}),
            None,
        );
        let tools = Needs::new(
            &json!({"tools": [{"function": {"name": "f", "parameters": schema}},
                {"function": {"name": "g"}}]}),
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
        let ok = text("hi");
        let f = call("f", "{\"a\":1}");
        for (needs, response, old, expected) in [
            (&plain, &ok, &ok, "pp----"),
            (&plain, &text(" \n"), &ok, "F-----"),
            (&plain, &error, &ok, "F-----"),
            (&plain, &cut, &ok, "pF----"),
            (&plain, &f, &ok, "pp-F--"),
            (&answer, &text(" 42 "), &ok, "pp---p"),
            (&answer, &text("42."), &ok, "pp---F"),
            (&answer, &error, &ok, "F----F"),
            (&any_json, &text(" [1] "), &ok, "ppp---"),
            (&any_json, &text("```json\n{}\n```"), &ok, "ppF---"),
            (&any_json, &cut, &ok, "pFF---"),
            (&any_json, &error, &ok, "F-F---"),
            (&strict, &text("{\"a\":1}"), &ok, "ppp---"),
            (&strict, &text("{\"a\":\"1\"}"), &ok, "ppF---"),
            (&tools, &f, &f, "pp-pp-"),
            (&tools, &call("f", "{\"b\":1}"), &f, "pp-Fp-"),
            (&tools, &call("f", ""), &f, "pp-Fp-"),
            (&tools, &call("g", "{}"), &f, "pp-pF-"),
            (&tools, &call("h", "{}"), &f, "pp-FF-"),
            (&tools, &ok, &f, "pp--F-"),
            (&tools, &ok, &ok, "pp--p-"),
            (&tools, &error, &f, "F---F-"),
            (&tools, &f, &error, "pp-p--"),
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
            let needs = Needs::new(&json!({"response_format": format}), None);
            assert!(needs.unread_schema);
            assert_eq!(letters(&needs, &text("{}"), &text("x")), "ppp---");
            assert_eq!(letters(&needs, &text("{"), &text("x")), "ppF---");
        }
    }
}
