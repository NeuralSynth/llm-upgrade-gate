use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    /// Kept as raw text: reordering keys in a tool schema can change the prompt.
    pub body: Box<RawValue>,
    pub at_ms: Option<u64>,
    /// Variations of one prompt share a name, so together they count as one piece of evidence.
    pub group: Option<String>,
    pub expect: Option<String>,
    /// An empty list means no tool should be called.
    pub expect_tools: Option<Vec<ExpectedCall>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedCall {
    pub name: String,
    /// Only the arguments listed here are compared.
    #[serde(default)]
    pub arguments: Map<String, Value>,
}

pub struct RequestFile {
    pub sha256: String,
    pub requests: Vec<Request>,
}

/// Reads the whole file and reports every bad line at once.
pub fn load(path: &Path) -> Result<RequestFile, String> {
    let show = path.display();
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {show}: {e}"))?;
    let content = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let mut requests = Vec::new();
    let mut problems = Vec::new();
    let mut first_use = HashMap::new();
    for (index, line) in content.split(|b| *b == b'\n').enumerate() {
        let number = index + 1;
        if line.trim_ascii().is_empty() {
            continue;
        }
        match parse(line) {
            Err(problem) => problems.push(format!("line {number}: {problem}")),
            Ok(request) => match first_use.entry(request.id.clone()) {
                Entry::Occupied(first) => problems.push(format!(
                    "line {number}: duplicate id {:?}, first used on line {}",
                    request.id,
                    first.get()
                )),
                Entry::Vacant(slot) => {
                    slot.insert(number);
                    requests.push(request);
                }
            },
        }
    }
    if !problems.is_empty() {
        return Err(format!(
            "{show} has bad lines, so nothing was sent:\n  {}",
            problems.join("\n  ")
        ));
    }
    if requests.is_empty() {
        return Err(format!("{show} has no requests"));
    }
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(RequestFile { sha256, requests })
}

fn parse(line: &[u8]) -> Result<Request, String> {
    let request: Request = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_str(request.body.get()).map_err(|e| e.to_string())?;
    if !body["messages"].is_array() {
        return Err("body needs a `messages` array".into());
    }
    if !matches!(body["stream"], Value::Null | Value::Bool(_)) {
        return Err("`stream` must be true or false".into());
    }
    if body["n"].as_u64().is_some_and(|n| n > 1) {
        return Err("`n` above 1 is not supported".into());
    }
    if request.group.as_ref().is_some_and(|g| g.trim().is_empty()) {
        return Err("`group` must not be empty".into());
    }
    for call in request.expect_tools.iter().flatten() {
        let mut offered = body["tools"].as_array().into_iter().flatten();
        if !offered.any(|tool| tool["function"]["name"] == *call.name) {
            let name = &call.name;
            return Err(format!(
                "`expect_tools` names {name:?}, which the request does not offer"
            ));
        }
    }
    Ok(request)
}

impl Request {
    pub fn is_streaming(&self) -> bool {
        #[derive(Deserialize)]
        struct Body {
            stream: Option<bool>,
        }
        serde_json::from_str::<Body>(self.body.get()).is_ok_and(|b| b.stream == Some(true))
    }
}
