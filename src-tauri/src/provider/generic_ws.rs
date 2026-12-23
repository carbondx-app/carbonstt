//! Manifest-driven WebSocket client shared by every speech-to-text provider.

use super::settings::Values;
use super::{
    IncomingEventRule, IncomingProtocol, ProviderManifest, QueryParamSpec, TemplateContext,
};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::{timeout, Instant};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READY_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a connection test listens for a rejection from providers with no ready event.
const TEST_LISTEN: Duration = Duration::from_millis(1500);

/// Normalized speech-to-text events emitted by the generic WebSocket driver.
#[derive(Debug, Clone, PartialEq)]
pub enum SttEvent {
    Ready,
    Partial(String),
    /// A complete segment.
    Final(String),
    /// Finalized tokens to append exactly as received.
    FinalFragment(String),
    /// The whole transcript so far; replaces earlier finals.
    FinalReplace(String),
    FlushComplete,
    Status(String),
    Error(String),
}

/// Replace typographic punctuation (curly quotes, em/en dashes, ellipsis, NBSP)
/// with clean ASCII equivalents so plain text fields stay clean.
pub fn asciify_punctuation(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => out.push('-'),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{2039}' | '\u{203A}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{00AB}' | '\u{00BB}' => out.push('"'),
            '\u{2026}' => out.push_str("..."),
            '\u{00A0}' | '\u{2002}' | '\u{2003}' | '\u{2007}' | '\u{2008}' | '\u{2009}' | '\u{200A}' | '\u{202F}' => out.push(' '),
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{00AD}' => {}
            '\u{2022}' | '\u{00B7}' => out.push('*'),
            '\u{2044}' => out.push('/'),
            _ => out.push(ch),
        }
    }
    out
}

/* ------------------------------- Connection plan ------------------------------- */

#[derive(Debug, Clone)]
pub struct ConnectionPlan {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub preflight_url: Option<String>,
    pub on_open: Vec<String>,
    pub needs_ready: bool,
    pub confirms_flush: bool,
    pub flush_reply_optional: bool,
    pub keepalive: Option<(Duration, String)>,
    flush: Option<String>,
    terminate: Option<String>,
    /// `None` sends raw binary frames.
    audio_template: Option<String>,
    incoming: IncomingProtocol,
    context: TemplateContext,
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_string(),
        Value::Array(items) => items.iter().map(value_text).collect::<Vec<_>>().join(","),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn build_context(values: &Values, terms: &[String]) -> TemplateContext {
    let mut ctx = TemplateContext::default();
    for (key, value) in values {
        ctx.set_text(key, value_text(value));
    }
    let languages: Vec<String> = match values
        .get("languages")
        .or_else(|| values.get("language"))
        .or_else(|| values.get("language_code"))
    {
        Some(Value::Array(a)) => a.iter().map(value_text).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    ctx.set_json("languages_json_array", Value::from(languages.clone()).to_string());
    ctx.set_text("languages_csv", languages.join(","));
    ctx.set_json("vocabulary_json_array", Value::from(terms.to_vec()).to_string());
    ctx.set_text("vocabulary_csv", terms.join(","));
    ctx.set_text("uuid", uuid::Uuid::new_v4().to_string());
    let host = values
        .get("endpoint")
        .and_then(Value::as_str)
        .and_then(|e| url::Url::parse(e).ok())
        .and_then(|u| u.host_str().map(str::to_string));
    ctx.set_text("endpoint_host", host.unwrap_or_default());
    ctx
}

fn query_value(spec: &QueryParamSpec, values: &Values, ctx: &TemplateContext) -> Option<String> {
    if let Some(flag) = &spec.when_bool {
        if values.get(flag).and_then(Value::as_bool) != Some(true) {
            return None;
        }
    }
    if let Some(rule) = &spec.when_field_in {
        let current = values.get(&rule.field).map(value_text).unwrap_or_default();
        if !rule.values.contains(&current) {
            return None;
        }
    }
    let mut text = ctx.render(&spec.value);
    if spec.omit_if_empty && (text.is_empty() || text == "[]") {
        return None;
    }
    if let Some(max) = spec.max_len {
        text = text.chars().take(max).collect();
    }
    Some(text)
}

impl ConnectionPlan {
    /// `values` holds the effective settings, secrets included.
    pub fn build(
        manifest: &ProviderManifest,
        values: &Values,
        terms: &[String],
    ) -> Result<Self, String> {
        for field in manifest.fields.iter().filter(|f| f.required) {
            if values.get(&field.key).map(value_text).unwrap_or_default().is_empty() {
                return Err(format!("{}: {} is required", manifest.display_name, field.label));
            }
        }
        let vocabulary = &manifest.vocabulary;
        let terms: Vec<String> = terms
            .iter()
            .filter(|_| vocabulary.supported)
            .map(|t| t.replace(|c| vocabulary.strip_chars.contains(c), "").trim().to_string())
            .filter(|t| !t.is_empty())
            .take(vocabulary.max_terms)
            .collect();
        let ctx = build_context(values, &terms);
        let conn = &manifest.connection;
        let out = &manifest.protocol.outgoing;

        let mut url = url::Url::parse(&ctx.render(&conn.url))
            .map_err(|e| format!("Invalid provider URL: {e}"))?;
        let mut params: Vec<_> = conn.query_params.iter().collect();
        params.sort_by_key(|(name, _)| name.as_str());
        for (name, spec) in params {
            let Some(value) = query_value(spec, values, &ctx) else {
                continue;
            };
            if spec.repeat {
                let items: Vec<String> = serde_json::from_str(&value)
                    .map_err(|e| format!("{name} is not a JSON list: {e}"))?;
                for item in items {
                    url.query_pairs_mut().append_pair(name, &item);
                }
            } else {
                url.query_pairs_mut().append_pair(name, &value);
            }
        }

        let mut on_open: Vec<String> = out.on_open.iter().map(|t| ctx.render_json(t)).collect();
        if !terms.is_empty() {
            on_open.extend(out.on_open_if_vocab.iter().map(|t| ctx.render_json(t)));
        }

        let audio_template = match manifest.audio.transport.as_str() {
            "binary" => None,
            "json_base64" => Some(
                manifest
                    .audio
                    .audio_frame_template
                    .clone()
                    .ok_or("Manifest is missing audio_frame_template")?,
            ),
            other => return Err(format!("Unknown audio transport: {other}")),
        };
        if !["json_events", "soniox_tokens", "gemini_bidi"]
            .contains(&manifest.protocol.incoming.mode.as_str())
        {
            return Err(format!("Unknown incoming mode: {}", manifest.protocol.incoming.mode));
        }

        Ok(Self {
            url: url.into(),
            headers: conn
                .headers
                .iter()
                .map(|(k, v)| (k.clone(), ctx.render(v)))
                .collect(),
            preflight_url: conn.preflight_url.as_ref().map(|u| ctx.render(u)),
            on_open,
            needs_ready: conn.needs_ready,
            // Soniox always answers `finalize` with a `<fin>` token.
            confirms_flush: conn.confirms_flush
                || manifest.protocol.incoming.mode == "soniox_tokens",
            flush_reply_optional: conn.flush_reply_optional,
            keepalive: conn
                .keepalive_interval_secs
                .filter(|&s| s > 0)
                .zip(conn.keepalive_frame.as_ref())
                .map(|(secs, frame)| (Duration::from_secs(secs), ctx.render_json(frame))),
            flush: out.flush.clone(),
            terminate: out.terminate.clone(),
            audio_template,
            incoming: manifest.protocol.incoming.clone(),
            context: ctx,
        })
    }

    pub fn audio_message(&self, pcm: Vec<u8>) -> Message {
        match &self.audio_template {
            None => Message::binary(pcm),
            Some(template) => {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&pcm);
                // Plain replace: the frame is sent ~20 times a second.
                Message::text(template.replace("{{audio_b64}}", &b64))
            }
        }
    }
}

/* ------------------------------- Incoming parsers ------------------------------- */

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| match v {
        Value::Array(items) => items.get(key.parse::<usize>().ok()?),
        _ => v.get(key),
    })
}

fn text_at(value: &Value, paths: [Option<&String>; 2]) -> Option<String> {
    paths
        .into_iter()
        .flatten()
        .filter_map(|p| lookup(value, p))
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
        .find(|s| !s.is_empty() && s != "null")
}

fn condition_holds(rule: &IncomingEventRule, msg: &Value) -> bool {
    let Some(path) = &rule.condition_path else {
        return true;
    };
    match lookup(msg, path).and_then(Value::as_bool) {
        Some(actual) => Some(actual) == rule.condition_equals,
        None => rule.condition_missing_as_true && rule.condition_equals == Some(true),
    }
}

pub struct Parser {
    rules: IncomingProtocol,
    /// Gemini SMART mode repeats the whole transcript in every final.
    cumulative: bool,
    /// Unfinished `append_delta` items, oldest first.
    deltas: Vec<(String, String)>,
}

impl Parser {
    pub fn new(plan: &ConnectionPlan) -> Self {
        let cumulative = plan.on_open.iter().any(|frame| {
            serde_json::from_str::<Value>(frame).is_ok_and(|v| {
                lookup(&v, "setup.inputAudioTranscription.mode").and_then(Value::as_str)
                    == Some("SMART")
            })
        });
        Self {
            rules: plan.incoming.clone(),
            cumulative,
            deltas: Vec::new(),
        }
    }

    pub fn parse(&mut self, raw: &[u8]) -> Vec<SttEvent> {
        let Ok(msg) = serde_json::from_slice::<Value>(raw) else {
            return Vec::new();
        };
        if let Some(path) = &self.rules.error_path {
            if let Some(err) = text_at(&msg, [Some(path), None]) {
                return vec![SttEvent::Error(err)];
            }
        }
        match self.rules.mode.as_str() {
            "soniox_tokens" => parse_soniox(&msg),
            "gemini_bidi" => self.parse_gemini(&msg),
            _ => self.parse_json_event(&msg),
        }
    }

    fn parse_gemini(&self, msg: &Value) -> Vec<SttEvent> {
        let mut events = Vec::new();
        if msg.get("setupComplete").is_some() {
            events.push(SttEvent::Ready);
        }
        let text = |path| lookup(msg, path).and_then(Value::as_str).map(str::to_string);
        if let Some(t) = text("serverContent.inputTranscription.text") {
            events.push(if self.cumulative {
                SttEvent::FinalReplace(t)
            } else {
                SttEvent::Final(t)
            });
        }
        if let Some(t) = text("serverContent.interimInputTranscription.text") {
            events.push(SttEvent::Partial(t));
        }
        events
    }

    fn parse_json_event(&mut self, msg: &Value) -> Vec<SttEvent> {
        let Some(kind) = self
            .rules
            .event_type_path
            .as_ref()
            .and_then(|p| lookup(msg, p))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let Some((name, rule)) = ["error", "ready", "partial", "final", "flush_complete", "status"]
            .into_iter()
            .filter_map(|n| self.rules.events.get(n).map(|r| (n, r)))
            .find(|(_, r)| r.match_value == kind && condition_holds(r, msg))
        else {
            return Vec::new();
        };
        let text = text_at(msg, [rule.text_path.as_ref(), rule.fallback_text_path.as_ref()])
            .unwrap_or_default();
        let append = self.rules.partial_mode.as_deref() == Some("append_delta");
        let item = msg.get("item_id").and_then(Value::as_str).unwrap_or_default();
        match name {
            "ready" => vec![SttEvent::Ready],
            "flush_complete" => vec![SttEvent::FlushComplete],
            "partial" if append => {
                match self.deltas.iter_mut().find(|(id, _)| id == item) {
                    Some((_, so_far)) => so_far.push_str(&text),
                    None => self.deltas.push((item.to_string(), text)),
                }
                vec![SttEvent::Partial(self.pending_deltas())]
            }
            "partial" => vec![SttEvent::Partial(text)],
            "final" if append => {
                self.deltas.retain(|(id, _)| id != item);
                let mut events = vec![SttEvent::Final(text)];
                if !self.deltas.is_empty() {
                    events.push(SttEvent::Partial(self.pending_deltas()));
                }
                events
            }
            "final" => {
                let flushed = self
                    .rules
                    .flush_complete_path
                    .as_ref()
                    .and_then(|p| lookup(msg, p))
                    .and_then(Value::as_bool);
                let mut events = vec![SttEvent::Final(text)];
                if flushed == Some(true) {
                    events.push(SttEvent::FlushComplete);
                }
                events
            }
            "status" => {
                let status = rule.static_text.clone().unwrap_or_else(|| {
                    format!(
                        "{}{text}{}",
                        rule.prefix.as_deref().unwrap_or_default(),
                        rule.suffix.as_deref().unwrap_or_default()
                    )
                });
                vec![SttEvent::Status(status)]
            }
            _ => {
                let message = text_at(
                    msg,
                    [rule.message_path.as_ref(), rule.fallback_message_path.as_ref()],
                );
                vec![SttEvent::Error(message.unwrap_or_else(|| msg.to_string()))]
            }
        }
    }

    fn pending_deltas(&self) -> String {
        let parts: Vec<&str> = self.deltas.iter().map(|(_, t)| t.trim()).collect();
        parts.join(" ")
    }
}

fn parse_soniox(msg: &Value) -> Vec<SttEvent> {
    let mut finals = String::new();
    let mut partial = String::new();
    let mut flushed = false;
    let tokens = msg.get("tokens").and_then(Value::as_array);
    for token in tokens.into_iter().flatten() {
        let text = token.get("text").and_then(Value::as_str).unwrap_or_default();
        match text {
            "<fin>" => flushed = true,
            "<end>" => {}
            _ if token.get("is_final").and_then(Value::as_bool) == Some(true) => {
                finals.push_str(text)
            }
            _ => partial.push_str(text),
        }
    }
    let mut events = Vec::new();
    if !finals.is_empty() {
        events.push(SttEvent::FinalFragment(finals));
    }
    if tokens.is_some() {
        events.push(SttEvent::Partial(partial));
    }
    if flushed || msg.get("finished").and_then(Value::as_bool) == Some(true) {
        events.push(SttEvent::FlushComplete);
    }
    events
}

/* ---------------------------------- Connection ---------------------------------- */

pub struct Connection {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    parser: Parser,
    pub plan: ConnectionPlan,
    /// Events that arrived while waiting for the provider to become ready.
    early: Vec<SttEvent>,
    /// Oldest ping since the provider was last heard from.
    ping_sent: Option<Instant>,
    /// The provider has answered a ping, so a missing answer means something.
    answers_pings: bool,
}

async fn preflight(url: &str, headers: &[(String, String)]) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client.get(url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    // `without_url`: query strings can carry credentials.
    let response = request
        .send()
        .await
        .map_err(|e| format!("Preflight failed: {}", e.without_url()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let body: String = response.text().await.unwrap_or_default().chars().take(200).collect();
    Err(format!("Preflight rejected ({status}) {body}"))
}

impl Connection {
    /// Preflight, open the socket, send the opening frames and wait for ready if required.
    pub async fn open(plan: ConnectionPlan, on_waiting: impl FnOnce()) -> Result<Self, String> {
        if let Some(url) = &plan.preflight_url {
            preflight(url, &plan.headers).await?;
        }
        let mut request = plan
            .url
            .as_str()
            .into_client_request()
            .map_err(|e| format!("Invalid request: {e}"))?;
        for (name, value) in &plan.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| format!("Invalid header name: {name}"))?;
            let value = HeaderValue::from_str(value)
                .map_err(|_| format!("Invalid characters in the {name} header"))?;
            request.headers_mut().insert(name, value);
        }
        let (ws, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request))
            .await
            .map_err(|_| "Connection timed out".to_string())?
            .map_err(|e| format!("Connection failed: {e}"))?;

        let mut conn = Self {
            ws,
            parser: Parser::new(&plan),
            early: Vec::new(),
            ping_sent: None,
            answers_pings: false,
            plan,
        };
        for frame in conn.plan.on_open.clone() {
            conn.send(Message::text(frame)).await?;
        }
        if conn.plan.needs_ready {
            on_waiting();
            conn.wait_ready().await?;
        }
        Ok(conn)
    }

    async fn wait_ready(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let events = tokio::time::timeout_at(deadline, self.read_events())
                .await
                .map_err(|_| "Provider did not become ready within 5s".to_string())??;
            let mut ready = false;
            for event in events {
                match event {
                    SttEvent::Ready => ready = true,
                    SttEvent::Error(err) => return Err(err),
                    other => self.early.push(other),
                }
            }
            if ready {
                return Ok(());
            }
        }
    }

    async fn read_events(&mut self) -> Result<Vec<SttEvent>, String> {
        let message = self.ws.next().await;
        if let Some(Ok(message)) = &message {
            self.ping_sent = None;
            self.answers_pings |= message.is_pong();
        }
        match message {
            Some(Ok(Message::Text(text))) => Ok(self.parser.parse(text.as_bytes())),
            // Gemini sends its JSON in binary frames.
            Some(Ok(Message::Binary(data))) => Ok(self.parser.parse(&data)),
            Some(Ok(Message::Close(frame))) => Err(frame.map_or_else(
                || "Provider closed the connection".to_string(),
                |f| format!("Provider closed the connection ({}) {}", f.code, f.reason),
            )),
            Some(Ok(_)) => Ok(Vec::new()),
            Some(Err(e)) => Err(format!("Connection lost: {e}")),
            None => Err("Provider closed the connection".into()),
        }
    }

    /// Next batch of events (possibly empty). Cancel safe.
    pub async fn next_events(&mut self) -> Result<Vec<SttEvent>, String> {
        if !self.early.is_empty() {
            return Ok(std::mem::take(&mut self.early));
        }
        self.read_events().await
    }

    pub async fn send(&mut self, message: Message) -> Result<(), String> {
        timeout(SEND_TIMEOUT, self.ws.send(message))
            .await
            .map_err(|_| "Sending to the provider timed out".to_string())?
            .map_err(|e| format!("Send failed: {e}"))
    }

    /// Ask for a sign of life. A dead network is otherwise noticed only much later, because
    /// sending keeps succeeding until the system's buffers are full.
    pub async fn ping(&mut self) -> Result<(), String> {
        self.ping_sent.get_or_insert_with(Instant::now);
        self.send(Message::Ping(Default::default())).await
    }

    /// How long the provider has left a ping unanswered. Zero if it is not known to answer them.
    pub fn silent_for(&self) -> Duration {
        self.ping_sent
            .filter(|_| self.answers_pings)
            .map_or(Duration::ZERO, |sent| sent.elapsed())
    }

    pub async fn send_audio(&mut self, pcm: Vec<u8>) -> Result<(), String> {
        let message = self.plan.audio_message(pcm);
        self.send(message).await
    }

    pub async fn flush(&mut self) -> Result<(), String> {
        let Some(template) = &self.plan.flush else {
            return Ok(());
        };
        let frame = self.plan.context.render_json(template);
        self.send(Message::text(frame)).await
    }

    /// Send the terminate frame (an empty one is meaningful to Soniox) and close.
    pub async fn close(mut self) {
        if let Some(template) = &self.plan.terminate {
            let frame = self.plan.context.render_json(template);
            let _ = self.send(Message::text(frame)).await;
        }
        let _ = timeout(CLOSE_TIMEOUT, self.ws.close(None)).await;
    }
}

/// Connect and hang up again, reporting any rejection.
pub async fn test_connection(plan: ConnectionPlan) -> Result<(), String> {
    let mut conn = Connection::open(plan, || {}).await?;
    if !conn.plan.needs_ready {
        let deadline = Instant::now() + TEST_LISTEN;
        while let Ok(events) = tokio::time::timeout_at(deadline, conn.next_events()).await {
            for event in events? {
                if let SttEvent::Error(err) = event {
                    return Err(err);
                }
            }
        }
    }
    conn.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{load_manifests, settings};
    use serde_json::json;
    use std::path::Path;

    fn manifest(id: &str) -> ProviderManifest {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../providers"));
        load_manifests(&[dir]).into_iter().find(|m| m.id == id).unwrap()
    }

    fn plan(id: &str, overrides: Value, terms: &[&str]) -> ConnectionPlan {
        let m = manifest(id);
        let mut values = settings::effective_values(&m, None);
        values.insert("api_key".into(), json!("key123"));
        for (k, v) in overrides.as_object().unwrap() {
            values.insert(k.clone(), v.clone());
        }
        let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
        ConnectionPlan::build(&m, &values, &terms).unwrap()
    }

    fn feed(parser: &mut Parser, msg: Value) -> Vec<SttEvent> {
        parser.parse(msg.to_string().as_bytes())
    }

    fn params(plan: &ConnectionPlan) -> std::collections::HashMap<String, String> {
        url::Url::parse(&plan.url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect()
    }

    #[test]
    fn every_shipped_manifest_renders_valid_json_frames() {
        for id in [
            "assemblyai",
            "deepgram",
            "elevenlabs_scribe",
            "gemini_live",
            "omi",
            "openai_realtime",
            "reson8",
            "soniox",
            "speechmatics",
        ] {
            let p = plan(id, json!({}), &["a \"quoted\" term"]);
            let frames = p.on_open.iter().chain(p.flush.iter().map(|_| &p.url));
            for frame in frames.take(p.on_open.len()) {
                serde_json::from_str::<Value>(frame).unwrap_or_else(|e| panic!("{id}: {e}"));
                assert!(!frame.contains("{{"), "{id}");
            }
            let flush = p.context.render_json(p.flush.as_ref().unwrap());
            serde_json::from_str::<Value>(&flush).unwrap();
            assert!(!p.url.contains("%7B%7B"), "{id}");
        }
    }

    #[test]
    fn frames_escape_text_and_drop_blank_settings() {
        let p = plan(
            "soniox",
            json!({"context_text": "line \"one\"\n{{api_key}}", "domain": "", "languages": ["lt", "en"]}),
            &[],
        );
        let frame: Value = serde_json::from_str(&p.on_open[0]).unwrap();
        assert_eq!(frame["context"]["text"], "line \"one\"\n{{api_key}}");
        assert_eq!(frame["context"]["general"], json!([]));
        assert_eq!(frame["language_hints"], json!(["lt", "en"]));
        assert_eq!(p.headers, [("Authorization".into(), "Bearer key123".into())]);

        let openai = |overrides, terms: &[&str]| {
            let p = plan("openai_realtime", overrides, terms);
            let frame: Value = serde_json::from_str(&p.on_open[0]).unwrap();
            frame["session"]["audio"]["input"].clone()
        };
        // Empty lists and singular `language` may be rejected; so may `<` and `>` in keywords.
        let input = openai(json!({}), &[]);
        assert_eq!(input["transcription"], json!({"model": "gpt-live-transcribe"}));
        assert!(input["turn_detection"].is_null());
        let input = openai(json!({"languages": ["lt", "en"]}), &["a \"b\"", "<5 mm", "<>"]);
        assert_eq!(input["transcription"]["languages"], json!(["lt", "en"]));
        assert_eq!(input["transcription"]["keywords"], json!(["a \"b\"", "5 mm"]));
    }

    #[test]
    fn reson8_uses_the_model_that_covers_most_languages() {
        let q = params(&plan("reson8", json!({"language": "lt"}), &[]));
        assert_eq!((q["model"].as_str(), q["language"].as_str()), ("rumble-2", "lt"));
        // Without a language the server detects it.
        assert!(!params(&plan("reson8", json!({"language": ""}), &[])).contains_key("language"));
    }

    #[test]
    fn query_params_follow_their_conditions() {
        let p = plan("assemblyai", json!({}), &[]);
        let q = params(&p);
        assert_eq!(q["language_codes"], "[\"en\"]");
        assert_eq!(q["mode"], "max_accuracy");
        for absent in ["domain", "prompt", "keyterms_prompt"] {
            assert!(!q.contains_key(absent), "{absent}");
        }
        let preflight = p.preflight_url.unwrap();
        assert!(preflight.starts_with("https://streaming.eu.assemblyai.com/v3/token"));

        let long = plan("assemblyai", json!({"prompt": "x".repeat(2000), "medical_mode": true}), &["ascites"]);
        let q = params(&long);
        assert_eq!(q["prompt"].len(), 1750);
        assert_eq!(q["domain"], "medical-v1");
        assert_eq!(q["keyterms_prompt"], "[\"ascites\"]");

        let mut m = manifest("assemblyai");
        m.connection.query_params.get_mut("mode").unwrap().when_field_in =
            Some(crate::provider::WhenFieldIn {
                field: "speech_model".into(),
                values: vec!["other".into()],
            });
        let mut values = settings::effective_values(&m, None);
        values.insert("api_key".into(), json!("k"));
        let p = ConnectionPlan::build(&m, &values, &[]).unwrap();
        assert!(!params(&p).contains_key("mode"));
    }

    #[test]
    fn deepgram_repeats_key_terms_and_confirms_flush_in_a_final() {
        let p = plan("deepgram", json!({"language": "lt"}), &["T2 FLAIR", "ascitas, pleuros"]);
        let url = url::Url::parse(&p.url).unwrap();
        assert_eq!(url.host_str(), Some("api.eu.deepgram.com"));
        let terms: Vec<_> = url.query_pairs().filter(|(k, _)| k == "keyterm").collect();
        assert_eq!(terms.len(), 2);
        assert_eq!(terms[0].1, "T2 FLAIR");
        let q = params(&p);
        assert_eq!((q["model"].as_str(), q["language"].as_str()), ("nova-3", "lt"));
        assert_eq!(q["mip_opt_out"], "true");
        assert!(!q.contains_key("dictation"));
        assert!(!params(&plan("deepgram", json!({}), &[])).contains_key("keyterm"));

        let mut parser = Parser::new(&p);
        let result = |text: &str, done: bool, flushed: bool| {
            json!({"type": "Results", "is_final": done, "from_finalize": flushed,
                "channel": {"alternatives": [{"transcript": text}]}})
        };
        assert_eq!(feed(&mut parser, result("a", false, false)), [SttEvent::Partial("a".into())]);
        assert_eq!(feed(&mut parser, result("a", true, false)), [SttEvent::Final("a".into())]);
        assert_eq!(
            feed(&mut parser, result("b", true, true)),
            [SttEvent::Final("b".into()), SttEvent::FlushComplete]
        );
        let ev = feed(&mut parser, json!({"type": "Error", "description": "bad"}));
        assert_eq!(ev, [SttEvent::Error("bad".into())]);
    }

    #[test]
    fn speechmatics_start_frame_and_events() {
        let start = |overrides, terms: &[&str]| {
            let p = plan("speechmatics", overrides, terms);
            serde_json::from_str::<Value>(&p.on_open[0]).unwrap()["transcription_config"].clone()
        };
        let config = start(json!({"language": "lt"}), &[]);
        assert_eq!(
            config,
            json!({"language": "lt", "model": "enhanced", "enable_partials": true})
        );
        let config = start(json!({"domain": "medical"}), &["ascites"]);
        assert_eq!(config["domain"], "medical");
        assert_eq!(config["additional_vocab"], json!(["ascites"]));

        let mut p = Parser::new(&plan("speechmatics", json!({}), &[]));
        let mut event = |msg| feed(&mut p, msg);
        assert_eq!(event(json!({"message": "RecognitionStarted"})), [SttEvent::Ready]);
        assert_eq!(event(json!({"message": "AudioAdded", "seq_no": 1})), []);
        let text = json!({"transcript": "Liver "});
        assert_eq!(
            event(json!({"message": "AddPartialTranscript", "metadata": text})),
            [SttEvent::Partial("Liver ".into())]
        );
        assert_eq!(
            event(json!({"message": "AddTranscript", "metadata": text})),
            [SttEvent::Final("Liver ".into())]
        );
        assert_eq!(event(json!({"message": "EndOfUtterance"})), [SttEvent::FlushComplete]);
        assert_eq!(
            event(json!({"message": "Error", "type": "not_authorised", "reason": "no"})),
            [SttEvent::Error("no".into())]
        );
    }

    #[test]
    fn missing_required_field_is_reported() {
        let m = manifest("soniox");
        let err = ConnectionPlan::build(&m, &settings::effective_values(&m, None), &[]);
        assert_eq!(err.unwrap_err(), "Soniox: API Key is required");
    }

    #[test]
    fn audio_is_binary_or_base64() {
        let binary = plan("soniox", json!({}), &[]).audio_message(vec![1, 2]);
        assert_eq!(binary, Message::binary(vec![1u8, 2]));
        let text = plan("openai_realtime", json!({}), &[]).audio_message(vec![1, 2]);
        let frame: Value = serde_json::from_str(text.to_text().unwrap()).unwrap();
        assert_eq!(frame["audio"], "AQI=");
    }

    #[test]
    fn json_events_replace_mode() {
        let mut p = Parser::new(&plan("reson8", json!({}), &[]));
        let ev = feed(&mut p, json!({"type":"transcript","is_final":false,"text":"a"}));
        assert_eq!(ev, [SttEvent::Partial("a".into())]);
        // A missing `is_final` counts as final for this provider.
        let ev = feed(&mut p, json!({"type":"transcript","text":"b"}));
        assert_eq!(ev, [SttEvent::Final("b".into())]);
        let ev = feed(&mut p, json!({"type":"flush_confirmation"}));
        assert_eq!(ev, [SttEvent::FlushComplete]);
        let ev = feed(&mut p, json!({"type":"error","message":"bad"}));
        assert_eq!(ev, [SttEvent::Error("bad".into())]);

        let mut a = Parser::new(&plan("assemblyai", json!({}), &[]));
        let ev = feed(&mut a, json!({"type":"Turn","end_of_turn":true,"transcript":"t"}));
        assert_eq!(ev, [SttEvent::Final("t".into())]);
        let ev = feed(&mut a, json!({"type":"Begin","configuration":{"model":"m"}}));
        assert_eq!(ev, [SttEvent::Status("recording (m)".into())]);
    }

    #[test]
    fn json_events_append_delta_keeps_items_apart() {
        let mut p = Parser::new(&plan("openai_realtime", json!({}), &[]));
        let delta = "conversation.item.input_audio_transcription.delta";
        let done = "conversation.item.input_audio_transcription.completed";
        feed(&mut p, json!({"type":delta,"item_id":"1","delta":"Hel"}));
        let ev = feed(&mut p, json!({"type":delta,"item_id":"1","delta":"lo"}));
        assert_eq!(ev, [SttEvent::Partial("Hello".into())]);
        feed(&mut p, json!({"type":delta,"item_id":"2","delta":"next"}));
        let ev = feed(&mut p, json!({"type":done,"item_id":"1","transcript":"Hello."}));
        assert_eq!(
            ev,
            [SttEvent::Final("Hello.".into()), SttEvent::Partial("next".into())]
        );
    }

    #[test]
    fn soniox_tokens_split_final_and_partial() {
        let mut p = Parser::new(&plan("soniox", json!({}), &[]));
        let ev = feed(
            &mut p,
            json!({"tokens":[
                {"text":"Liver","is_final":true},
                {"text":" is","is_final":false},
                {"text":"<fin>","is_final":true}
            ]}),
        );
        assert_eq!(
            ev,
            [
                SttEvent::FinalFragment("Liver".into()),
                SttEvent::Partial(" is".into()),
                SttEvent::FlushComplete
            ]
        );
        let ev = feed(&mut p, json!({"error_code":401,"error_message":"bad key"}));
        assert_eq!(ev, [SttEvent::Error("bad key".into())]);
    }

    #[test]
    fn gemini_smart_replaces_and_verbatim_appends() {
        let msg = json!({"serverContent":{"inputTranscription":{"text":"all of it"}}});
        let mut smart = Parser::new(&plan("gemini_live", json!({}), &[]));
        assert_eq!(feed(&mut smart, msg.clone()), [SttEvent::FinalReplace("all of it".into())]);
        assert_eq!(feed(&mut smart, json!({"setupComplete":{}})), [SttEvent::Ready]);
        let verbatim = plan("gemini_live", json!({"transcription_mode":"VERBATIM"}), &[]);
        assert_eq!(
            feed(&mut Parser::new(&verbatim), msg),
            [SttEvent::Final("all of it".into())]
        );
    }
}
