use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use reqwest::{Client, Url, redirect, retry};
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::{Semaphore, mpsc};
use tokio::time::{sleep, timeout};

use crate::requests::{self, ExpectedCall, Request};
use crate::response::{Response, StreamReader, as_text};

const KEY_VARIABLE: &str = "GATE_API_KEY";
/// Local servers often use a word such as "token" as the key, which answers may contain. Shorter
/// keys are removed only from errors.
const SAFE_TO_REMOVE: usize = 12;
/// Version 2 added `expect_tools` and version 3 `group`. Older programs would skip them without
/// saying so.
pub const RECORDING_VERSION: u32 = 3;

/// The API key is read from the GATE_API_KEY environment variable.
#[derive(clap::Args)]
pub struct Args {
    /// Server address, such as http://localhost:8000
    #[arg(long)]
    url: String,
    /// Request file, one JSON object per line
    #[arg(long)]
    requests: PathBuf,
    /// Where to save the recording; must not exist yet
    #[arg(long)]
    out: PathBuf,
    /// Most requests in flight at once
    #[arg(long, default_value = "8")]
    concurrency: NonZeroUsize,
    /// Seconds to wait for each full response
    #[arg(long, default_value = "120")]
    timeout: NonZeroU64,
    /// Name for this setup, saved in the recording
    #[arg(long)]
    label: Option<String>,
}

#[derive(Serialize)]
struct Header<'a> {
    /// Format version.
    gate_recording: u32,
    requests_sha256: &'a str,
    /// Fewer responses than this means the recording was interrupted.
    request_count: usize,
    label: Option<&'a str>,
}

/// Holds the request too, because `compare` reads nothing but recordings.
#[derive(Serialize)]
struct Line<'a> {
    id: &'a str,
    body: &'a RawValue,
    group: Option<&'a str>,
    expect: Option<&'a str>,
    expect_tools: Option<&'a [ExpectedCall]>,
    /// How long after `at_ms` the request was sent.
    late_ms: Option<u64>,
    #[serde(flatten)]
    response: &'a Response,
}

struct Sender {
    client: Client,
    url: Url,
    key: Option<String>,
    timeout: Duration,
}

pub async fn run(args: Args) -> Result<(), String> {
    let url = endpoint(&args.url)?;
    let key = std::env::var(KEY_VARIABLE).ok().filter(|k| !k.is_empty());
    if key.as_ref().is_some_and(|k| k.len() < SAFE_TO_REMOVE) {
        eprintln!(
            "note: {KEY_VARIABLE} has fewer than {SAFE_TO_REMOVE} characters, so it will be saved if a normal reply repeats it"
        );
    }
    let sender = Arc::new(Sender {
        client: client(key.as_deref())?,
        url,
        key,
        timeout: Duration::from_secs(args.timeout.get()),
    });
    let file = requests::load(&args.requests)?;
    let total = file.requests.len();

    let show = args.out.display();
    let mut out = File::create_new(&args.out).map_err(|e| format!("cannot create {show}: {e}"))?;
    let header = Header {
        gate_recording: RECORDING_VERSION,
        requests_sha256: &file.sha256,
        request_count: total,
        label: args.label.as_deref(),
    };
    write_line(&mut out, &header).map_err(|e| format!("cannot write {show}: {e}"))?;

    let limit = args.concurrency.get().min(total);
    let (results, mut finished) = mpsc::channel(limit);
    let sending = tokio::spawn(send_all(sender, file.requests, limit, results));
    let (mut saved, mut failed) = (0, 0);
    while let Some((request, late_ms, response)) = finished.recv().await {
        let (request, response): (Request, Response) = (request, response);
        let line = Line {
            id: &request.id,
            body: &request.body,
            group: request.group.as_deref(),
            expect: request.expect.as_deref(),
            expect_tools: request.expect_tools.as_deref(),
            late_ms,
            response: &response,
        };
        // Returning drops `finished`, which stops any further sending.
        write_line(&mut out, &line).map_err(|e| format!("cannot write {show}: {e}"))?;
        saved += 1;
        failed += usize::from(response.error.is_some());
    }
    sending.await.map_err(|e| format!("sending stopped: {e}"))?;
    if saved != total {
        return Err(format!("only {saved} of {total} responses were saved"));
    }
    eprintln!("Saved {total} responses to {show} ({failed} failed)");
    Ok(())
}

fn write_line(out: &mut File, value: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    out.write_all(&line)
}

fn endpoint(address: &str) -> Result<Url, String> {
    let mut url = Url::parse(address).map_err(|e| format!("bad --url: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("--url must start with http:// or https://".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("put the key in {KEY_VARIABLE}, not in --url"));
    }
    // OpenAI clients are configured with the /v1 included, so accept that too.
    let base = url.path().trim_end_matches('/');
    let path = format!(
        "{}/v1/chat/completions",
        base.strip_suffix("/v1").unwrap_or(base)
    );
    url.set_path(&path);
    Ok(url)
}

fn client(key: Option<&str>) -> Result<Client, String> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(key) = key {
        let mut value = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| format!("{KEY_VARIABLE} has characters a header cannot hold"))?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }
    Client::builder()
        .default_headers(headers)
        // Requests go to the given server only, exactly once.
        .no_proxy()
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .build()
        .map_err(|e| format!("cannot set up HTTP: {e}"))
}

async fn send_all(
    sender: Arc<Sender>,
    mut requests: Vec<Request>,
    limit: usize,
    results: mpsc::Sender<(Request, Option<u64>, Response)>,
) {
    let timed = requests.iter().filter(|r| r.at_ms.is_some()).count();
    if timed > 0 && timed < requests.len() {
        eprintln!("note: ignoring at_ms because some requests do not have it");
    }
    let timed = timed == requests.len();
    if timed {
        requests.sort_by_key(|r| r.at_ms);
    }
    let first = requests[0].at_ms.unwrap_or(0);
    let slots = Arc::new(Semaphore::new(limit));
    let start = Instant::now();
    for request in requests {
        let due = request
            .at_ms
            .filter(|_| timed)
            .map(|at| Duration::from_millis(at - first));
        if let Some(due) = due {
            sleep(due.saturating_sub(start.elapsed())).await;
        }
        let slot = slots.clone().acquire_owned().await;
        if results.is_closed() {
            return;
        }
        let late_ms = due.map(|due| millis(start.elapsed().saturating_sub(due)));
        let (sender, results) = (sender.clone(), results.clone());
        tokio::spawn(async move {
            let response = sender.send(&request).await;
            drop(slot);
            let _ = results.send((request, late_ms, response)).await;
        });
    }
}

impl Sender {
    async fn send(&self, request: &Request) -> Response {
        let mut response = Response::default();
        let start = Instant::now();
        // On a timeout, whatever had already arrived stays in `response`.
        let result = timeout(self.timeout, self.fetch(request, start, &mut response))
            .await
            .unwrap_or_else(|_| Err(format!("timed out after {} s", self.timeout.as_secs())));
        response.total_ms = millis(start.elapsed());
        response.error = result.err();
        self.remove_key(&mut response);
        // Shortened last, because a cut through the key would hide it from the line above.
        response.error = response.error.map(|e| e.chars().take(2000).collect());
        response
    }

    /// Servers may quote the key back.
    fn remove_key(&self, response: &mut Response) {
        let Some(key) = &self.key else { return };
        let clean = |text: &mut String| *text = text.replace(key, "[redacted]");
        response.error.iter_mut().for_each(clean);
        if key.len() >= SAFE_TO_REMOVE {
            clean(&mut response.text);
            response.finish_reason.iter_mut().for_each(clean);
            for call in &mut response.tool_calls {
                clean(&mut call.id);
                clean(&mut call.name);
                clean(&mut call.arguments);
            }
        }
    }

    async fn fetch(
        &self,
        request: &Request,
        start: Instant,
        response: &mut Response,
    ) -> Result<(), String> {
        let mut reply = self
            .client
            .post(self.url.clone())
            .body(request.body.get().to_owned())
            .send()
            .await
            .map_err(describe)?;
        let status = reply.status();
        response.status = Some(status.as_u16());
        if !status.is_success() {
            let body = reply.bytes().await.map_err(describe)?;
            return Err(format!("HTTP {}: {}", status.as_u16(), as_text(&body)));
        }
        if !request.is_streaming() {
            return response.read_plain(&reply.bytes().await.map_err(describe)?);
        }
        let mut reader = StreamReader::default();
        while let Some(piece) = reply.chunk().await.map_err(describe)? {
            let done = reader.read(&piece, response)?;
            if reader.has_token && response.ttft_ms.is_none() {
                response.ttft_ms = Some(millis(start.elapsed()));
            }
            if done {
                break;
            }
        }
        reader.finish(response)
    }
}

/// reqwest's own message leaves out the cause, such as "connection refused".
fn describe(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        message += &format!(": {inner}");
        cause = inner.source();
    }
    message
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis() as u64
}
