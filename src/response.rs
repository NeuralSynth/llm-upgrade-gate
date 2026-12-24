use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What came back for one request, as saved in the recording.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Response {
    /// Missing when no HTTP response arrived.
    pub status: Option<u16>,
    pub error: Option<String>,
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: Option<String>,
    /// Streaming only.
    pub ttft_ms: Option<u64>,
    pub total_ms: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The server's text, which may not be valid JSON.
    pub arguments: String,
}

/// A whole reply or one streamed chunk. They differ only in `message` against `delta`.
#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(alias = "delta")]
    message: Option<Message>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
    // Counted for time to first token only; servers use either name.
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<ToolCallPart>>,
}

#[derive(Deserialize)]
struct ToolCallPart {
    /// Meaningful only when streamed: SGLang puts other numbers here in whole replies.
    index: Option<i64>,
    id: Option<String>,
    function: Option<FunctionPart>,
}

#[derive(Deserialize)]
struct FunctionPart {
    name: Option<String>,
    arguments: Option<String>,
}

impl Response {
    pub fn read_plain(&mut self, body: &[u8]) -> Result<(), String> {
        if self.add(body, false)? {
            Ok(())
        } else {
            Err(format!("response has no choices: {}", as_text(body)))
        }
    }

    /// Adds one reply or chunk. Returns whether it held a choice.
    fn add(&mut self, json: &[u8], streamed: bool) -> Result<bool, String> {
        let reply: Reply = serde_json::from_slice(json)
            .map_err(|e| format!("unexpected response ({e}): {}", as_text(json)))?;
        if let Some(error) = reply.error {
            return Err(format!("server reported an error: {error}"));
        }
        let Some(choice) = reply.choices.into_iter().next() else {
            return Ok(false);
        };
        if let Some(message) = choice.message {
            self.text += &message.content.unwrap_or_default();
            for (position, part) in message.tool_calls.into_iter().flatten().enumerate() {
                let index = match part.index {
                    Some(index) if streamed => usize::try_from(index)
                        .map_err(|_| format!("bad tool call index {index}"))?,
                    _ => position,
                };
                self.add_tool_call(index, part)?;
            }
        }
        if choice.finish_reason.is_some() {
            self.finish_reason = choice.finish_reason;
        }
        Ok(true)
    }

    fn add_tool_call(&mut self, index: usize, part: ToolCallPart) -> Result<(), String> {
        // Also stops a huge index from a broken server using up memory.
        if index > self.tool_calls.len() {
            return Err(format!("tool call {index} arrived out of order"));
        }
        if index == self.tool_calls.len() {
            self.tool_calls.push(ToolCall::default());
        }
        let call = &mut self.tool_calls[index];
        if let Some(id) = part.id.filter(|id| !id.is_empty()) {
            call.id = id;
        }
        if let Some(function) = part.function {
            // Some servers repeat the whole name in every chunk.
            if call.name.is_empty() {
                call.name = function.name.unwrap_or_default();
            }
            call.arguments += &function.arguments.unwrap_or_default();
        }
        Ok(())
    }
}

/// Reads server-sent events from pieces that may be split at any byte.
#[derive(Default)]
pub struct StreamReader {
    line: Vec<u8>,
    data: Vec<u8>,
    done: bool,
    pub has_token: bool,
}

impl StreamReader {
    /// Returns true once the server says the stream is done.
    pub fn read(&mut self, piece: &[u8], into: &mut Response) -> Result<bool, String> {
        for &byte in piece {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            self.end_line(line.strip_suffix(b"\r").unwrap_or(&line), into)?;
            if self.done {
                break;
            }
        }
        Ok(self.done)
    }

    /// Call at the end. A finish reason is needed, because a server that fails partway can still
    /// send `[DONE]`, and some servers never send it.
    pub fn finish(mut self, into: &mut Response) -> Result<(), String> {
        let line = std::mem::take(&mut self.line);
        self.end_line(&line, into)?;
        self.end_line(b"", into)?;
        if into.finish_reason.is_some() {
            Ok(())
        } else {
            Err("stream ended early".into())
        }
    }

    fn end_line(&mut self, line: &[u8], into: &mut Response) -> Result<(), String> {
        if let Some(data) = line.strip_prefix(b"data:") {
            if !self.data.is_empty() {
                self.data.push(b'\n');
            }
            self.data.extend(data.strip_prefix(b" ").unwrap_or(data));
        } else if line.is_empty() && !self.data.is_empty() {
            let data = std::mem::take(&mut self.data);
            if data == b"[DONE]" {
                self.done = true;
            } else {
                into.add(&data, true)?;
                self.has_token |= has_token(&data);
            }
        }
        Ok(())
    }
}

fn has_token(chunk: &[u8]) -> bool {
    let Ok(reply) = serde_json::from_slice::<Reply>(chunk) else {
        return false;
    };
    let filled = |text: Option<String>| text.is_some_and(|t| !t.is_empty());
    reply
        .choices
        .into_iter()
        .filter_map(|c| c.message)
        .any(|m| {
            filled(m.content)
                || filled(m.reasoning_content)
                || filled(m.reasoning)
                || m.tool_calls.is_some_and(|calls| !calls.is_empty())
        })
}

/// A reply as text, for error messages. The caller removes the key, then shortens it.
pub fn as_text(body: &[u8]) -> String {
    String::from_utf8_lossy(body).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_a_stream_split_at_any_byte() {
        let stream = concat!(
            ": keep-alive\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"é🦀\"}}]}\n\n",
            "data:{\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",",
            "\"function\":{\"name\":\"f\",\"arguments\":\"{\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"\",",
            "\"function\":{\"arguments\":\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        )
        .as_bytes();
        for cut in 0..=stream.len() {
            let mut response = Response::default();
            let mut reader = StreamReader::default();
            reader.read(&stream[..cut], &mut response).unwrap();
            reader.read(&stream[cut..], &mut response).unwrap();
            assert!(reader.has_token);
            // No [DONE], but there is a finish reason.
            reader.finish(&mut response).unwrap();
            assert_eq!(response.text, "é🦀");
            let call = &response.tool_calls[0];
            assert_eq!((&*call.id, &*call.name, &*call.arguments), ("a", "f", "{}"));
        }
    }

    /// SGLang numbers these by the tool's place in the request, or sends -1.
    #[test]
    fn plain_tool_calls_ignore_the_servers_index() {
        for (first, second) in [("-1", "-1"), ("1", "1"), ("3", "0"), ("null", "null")] {
            let call = |index, id| {
                format!(
                    r#"{{"index":{index},"id":"{id}","function":{{"name":"f","arguments":"{{}}"}}}}"#
                )
            };
            let calls = [call(first, "a"), call(second, "b")].join(",");
            let body = format!(r#"{{"choices":[{{"message":{{"tool_calls":[{calls}]}}}}]}}"#);
            let mut response = Response::default();
            response.read_plain(body.as_bytes()).unwrap();
            let got: Vec<_> = response
                .tool_calls
                .iter()
                .map(|c| (&*c.id, &*c.arguments))
                .collect();
            assert_eq!(got, [("a", "{}"), ("b", "{}")], "{first} {second}");
        }
    }

    /// vLLM before 0.9 repeats the name in every chunk when the tool is forced.
    #[test]
    fn repeated_tool_name_is_saved_once() {
        let mut response = Response::default();
        for part in ["{", "}"] {
            let chunk = format!(
                r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"function":{{"name":"f","arguments":"{part}"}}}}]}}}}]}}"#
            );
            response.add(chunk.as_bytes(), true).unwrap();
        }
        let call = &response.tool_calls[0];
        assert_eq!((&*call.name, &*call.arguments), ("f", "{}"));
    }

    /// A server that fails partway can still say it is done.
    #[test]
    fn done_without_a_finish_reason_is_an_error() {
        let (mut reader, mut response) = (StreamReader::default(), Response::default());
        let stream =
            b"data: {\"choices\":[{\"delta\":{\"content\":\"Half\"}}]}\n\ndata: [DONE]\n\n";
        assert!(reader.read(stream, &mut response).unwrap());
        assert!(reader.finish(&mut response).is_err());
        assert_eq!(response.text, "Half");
    }

    #[test]
    fn role_only_chunk_is_not_a_token() {
        let (mut reader, mut response) = (StreamReader::default(), Response::default());
        let chunk =
            b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n";
        reader.read(chunk, &mut response).unwrap();
        assert!(!reader.has_token);
    }
}
