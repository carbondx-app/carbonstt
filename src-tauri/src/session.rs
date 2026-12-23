//! Dictation engine: microphone to provider to staged text, one session at a time.
//!
//! Each session is a task that owns its connection; [`DictationEngine`] only sends it
//! commands. Text injection is not done here: [`DictationEngine::commit`] returns it.

use crate::audio::AudioCapture;
use crate::history::{EntryStatus, History};
use crate::provider::generic_ws::{asciify_punctuation, Connection, ConnectionPlan, SttEvent};
use crate::provider::settings::Values;
use crate::provider::ProviderManifest;
use crate::replace::Rules;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, interval_at, timeout_at, Instant};

const AUDIO_QUEUE: usize = 256;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const TAIL_SETTLE: Duration = Duration::from_millis(350);
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);
/// Shorter wait when nothing is pending and the provider sends no flush confirmation.
const IDLE_FLUSH_TIMEOUT: Duration = Duration::from_millis(1500);
/// The user is warned this long before an automatic stop.
const STOP_WARNING: Duration = Duration::from_secs(10);
const LIMIT_CHECK: Duration = Duration::from_millis(200);
const LEVEL_INTERVAL: Duration = Duration::from_millis(50);
/// Silence after a template before it is inserted, in case more is being said.
const TEMPLATE_PAUSE: Duration = Duration::from_millis(1200);
/// How often the provider is asked for a sign of life, and how long it may take to answer
/// before the user is warned and before the session ends. Shorter in tests.
const PING_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });
const SILENCE_WARNING: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 3000 });
const SILENCE_LIMIT: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 15_000 });
const INCOMPLETE: &str = "Connection problem at the end. The last words may be missing";

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum SessionState {
    Idle,
    Connecting,
    WaitingReady,
    Recording,
    Finishing,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TranscriptPayload {
    pub finals: String,
    /// Includes its own leading space where one is needed.
    pub partial: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StatusPayload {
    pub text: String,
    /// "idle" | "connecting" | "recording" | "finishing" | "error" | "notice" | "held"
    pub state: &'static str,
    /// Provider name, or the message for "error", "notice" and "held".
    pub detail: Option<String>,
    /// The problem can be fixed in Settings.
    pub open_settings: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    Text(TranscriptPayload),
    Status(StatusPayload),
    /// Microphone peak in percent.
    Level(u8),
    /// Seconds until an automatic stop, or `None` when it is no longer due.
    StoppingIn(Option<u64>),
    /// Whether the provider answers, while recording. Sent when it changes.
    Connected(bool),
    /// Only a template was said, in the session with this id.
    TemplateReady(u64),
    /// Counts of a committed dictation.
    Committed {
        provider: String,
        words: u64,
        seconds: f64,
    },
}

pub type UiSink = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// Staged, not yet committed text.
#[derive(Debug, Default)]
pub struct Staged {
    finals: Vec<String>,
    partial: String,
    /// The provider streams tokens that carry their own spacing.
    fragments: bool,
    /// Applied to what is shown and returned; the text above stays as heard.
    rules: Arc<Rules>,
}

fn needs_space(before: &str, after: &str) -> bool {
    !before.is_empty()
        && !before.ends_with(char::is_whitespace)
        && after
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace() && !".,;:!?)".contains(c))
}

impl Staged {
    pub fn apply(&mut self, event: &SttEvent) {
        match event {
            SttEvent::Partial(t) => self.partial = asciify_punctuation(t),
            SttEvent::Final(t) => {
                let t = asciify_punctuation(t).trim().to_string();
                if !t.is_empty() {
                    self.finals.push(t);
                }
                self.partial.clear();
            }
            SttEvent::FinalFragment(t) => {
                self.fragments = true;
                let t = asciify_punctuation(t);
                match self.finals.last_mut() {
                    Some(last) => last.push_str(&t),
                    None => self.finals.push(t),
                }
                self.partial.clear();
            }
            SttEvent::FinalReplace(t) => {
                self.finals = vec![asciify_punctuation(t).trim().to_string()];
                self.partial.clear();
            }
            _ => {}
        }
    }

    /// As heard, without replacements.
    fn raw(&self) -> TranscriptPayload {
        let mut finals = String::new();
        for segment in &self.finals {
            if needs_space(&finals, segment) {
                finals.push(' ');
            }
            finals.push_str(segment);
        }
        let finals = finals.trim_start().to_string();
        let mut partial = self.partial.clone();
        if finals.is_empty() {
            partial = partial.trim_start().to_string();
        } else if !self.fragments && needs_space(&finals, &partial) {
            partial.insert(0, ' ');
        }
        TranscriptPayload { finals, partial }
    }

    pub fn payload(&self) -> TranscriptPayload {
        let TranscriptPayload {
            finals,
            mut partial,
        } = self.raw();
        let finals = self.rules.apply(&finals).text;
        if finals.ends_with('\n') {
            partial = partial.trim_start().to_string();
        }
        TranscriptPayload { finals, partial }
    }

    fn raw_text(&self) -> String {
        let p = self.raw();
        format!("{}{}", p.finals, p.partial).trim().to_string()
    }

    /// Everything said, including a partial the provider never finalized. A line break at the
    /// end was asked for, so it stays.
    pub fn text(&self) -> String {
        self.rules.apply(&self.raw_text()).text
    }

    fn template_is_due(&self, when: CommitTemplates) -> bool {
        let applied = self.rules.apply(&self.raw_text());
        match when {
            CommitTemplates::Never => false,
            CommitTemplates::Alone => applied.only_template,
            CommitTemplates::Last => applied.ends_with_template,
        }
    }
}

pub trait Microphone: Send {
    /// Release the device; remaining audio still arrives on the channel, which then closes.
    fn stop(&self);
}

impl Microphone for AudioCapture {
    fn stop(&self) {
        AudioCapture::stop(self);
    }
}

pub struct SessionConfig {
    pub manifest: ProviderManifest,
    /// Effective provider settings, secrets included.
    pub values: Values,
    pub terms: Vec<String>,
    pub device_name: String,
    pub hostapi: String,
    pub limits: Limits,
    pub rules: Arc<Rules>,
    pub commit_templates: CommitTemplates,
}

/// When to report a template, so that the dictation is inserted by itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CommitTemplates {
    Never,
    /// Nothing else was said.
    Alone,
    /// It was said last, whatever came before.
    Last,
}

/// When a forgotten dictation stops by itself. `None` never does.
#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    /// Counts from the last change in the transcript: background noise does not extend it.
    pub without_text: Option<Duration>,
    pub total: Option<Duration>,
}

/// Opens a microphone for `(sample_rate, chunk_ms, sink)`. Blocking.
type MicOpener = Box<
    dyn FnOnce(u32, u32, mpsc::Sender<Vec<u8>>) -> Result<Box<dyn Microphone>, String> + Send,
>;

enum Control {
    Commit {
        wait_for_final: bool,
        reply: oneshot::Sender<String>,
    },
    Abort,
}

struct Shared {
    /// Id of the session allowed to talk to the UI; bumped when one is started or aborted.
    generation: u64,
    state: SessionState,
    control: Option<mpsc::UnboundedSender<Control>>,
    /// Text of the running session, so that ending it from outside does not lose it.
    staged: String,
    provider: String,
    /// Text of an ended session that was not inserted. Only the user inserts it.
    held: Option<String>,
}

pub struct DictationEngine {
    sink: UiSink,
    history: Arc<History>,
    shared: Arc<Mutex<Shared>>,
}

fn held_status(message: String, open_settings: bool) -> UiEvent {
    UiEvent::Status(StatusPayload {
        text: "not inserted".into(),
        state: "held",
        detail: Some(message),
        open_settings,
    })
}

fn message_status(state: &'static str, message: String, open_settings: bool) -> UiEvent {
    UiEvent::Status(StatusPayload {
        text: if state == "error" { "error" } else { "stopped" }.into(),
        state,
        detail: Some(message),
        open_settings,
    })
}

fn idle_status() -> UiEvent {
    UiEvent::Status(StatusPayload {
        text: "idle".into(),
        state: "idle",
        detail: Some("Ready".into()),
        open_settings: false,
    })
}

impl DictationEngine {
    pub fn new(sink: UiSink, history: Arc<History>) -> Self {
        Self {
            sink,
            history,
            shared: Arc::new(Mutex::new(Shared {
                generation: 0,
                state: SessionState::Idle,
                control: None,
                staged: String::new(),
                provider: String::new(),
                held: None,
            })),
        }
    }

    pub fn state(&self) -> SessionState {
        self.shared.lock().unwrap().state
    }

    /// Changes whenever a session starts or is discarded.
    pub fn generation(&self) -> u64 {
        self.shared.lock().unwrap().generation
    }

    /// Running, or holding text the user has yet to insert or dismiss.
    pub fn is_active(&self) -> bool {
        let shared = self.shared.lock().unwrap();
        shared.state != SessionState::Idle || shared.held.is_some()
    }

    /// Returns at once; progress and failures arrive through the UI events.
    pub fn start(&self, config: SessionConfig) -> Result<(), String> {
        let (device, hostapi) = (config.device_name.clone(), config.hostapi.clone());
        let opener: MicOpener = Box::new(move |rate, chunk_ms, tx| {
            let capture = AudioCapture::start(&device, &hostapi, rate, chunk_ms, tx)?;
            Ok(Box::new(capture))
        });
        self.start_with(config, opener)
    }

    fn start_with(&self, config: SessionConfig, opener: MicOpener) -> Result<(), String> {
        let (control, control_rx) = mpsc::unbounded_channel();
        let generation = {
            let mut shared = self.shared.lock().unwrap();
            if shared.state != SessionState::Idle {
                return Err("Dictation is already running".into());
            }
            shared.generation += 1;
            shared.state = SessionState::Connecting;
            shared.control = Some(control);
            shared.staged.clear();
            shared.provider = config.manifest.display_name.clone();
            // Never joined to the new dictation: it may belong somewhere else.
            shared.held = None;
            shared.generation
        };
        let session = Session {
            ui: Ui {
                sink: self.sink.clone(),
                shared: self.shared.clone(),
                generation,
                provider: config.manifest.display_name.clone(),
            },
            staged: Staged {
                rules: config.rules.clone(),
                ..Staged::default()
            },
            history: self.history.clone(),
            commit_templates: config.commit_templates,
            recorded: Duration::ZERO,
            incomplete: false,
        };
        tauri::async_runtime::spawn(session.run(config, opener, control_rx));
        Ok(())
    }

    /// Finalize and end the session. `None` if there was nothing to commit.
    pub async fn commit(&self, wait_for_final: bool) -> Option<String> {
        let (reply, response) = oneshot::channel();
        self.shared
            .lock()
            .unwrap()
            .control
            .as_ref()?
            .send(Control::Commit {
                wait_for_final,
                reply,
            })
            .ok()?;
        response.await.ok().filter(|text| !text.is_empty())
    }

    /// Show text that could not be inserted until the user inserts or dismisses it.
    /// `false` if a new dictation is already running; the text is then only in History.
    pub fn hold(&self, text: String, message: String) -> bool {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.state != SessionState::Idle {
                return false;
            }
            shared.held = Some(text.clone());
        }
        (self.sink)(UiEvent::Text(TranscriptPayload {
            finals: text,
            partial: String::new(),
        }));
        (self.sink)(held_status(message, false));
        true
    }

    /// Take the held text to insert it.
    pub fn take_held(&self) -> Option<String> {
        let text = self.shared.lock().unwrap().held.take()?;
        self.show_idle();
        Some(text)
    }

    /// Report a problem outside a session, keeping any held text available.
    pub fn report(&self, message: String, open_settings: bool) {
        let held = self.shared.lock().unwrap().held.is_some();
        (self.sink)(if held {
            held_status(message, open_settings)
        } else {
            message_status("error", message, open_settings)
        });
    }

    /// Show a message for two seconds, unless something more important is on screen.
    pub async fn notice(&self, message: String) {
        if self.is_active() {
            return;
        }
        let generation = self.generation();
        (self.sink)(message_status("notice", message, false));
        tokio::time::sleep(Duration::from_secs(2)).await;
        if self.generation() == generation && !self.is_active() {
            self.show_idle();
        }
    }

    /// End the session or dismiss held text. What was said goes to History as discarded.
    pub fn discard(&self) {
        self.abort(EntryStatus::Discarded);
        self.show_idle();
    }

    /// Close the microphone and socket at once, so nothing keeps being billed.
    pub fn stop(&self) {
        self.abort(EntryStatus::NotInserted);
        (self.sink)(idle_status());
    }

    fn abort(&self, status: EntryStatus) {
        let (staged, provider) = {
            let mut shared = self.shared.lock().unwrap();
            shared.generation += 1;
            shared.state = SessionState::Idle;
            // Already in History since it was held.
            shared.held = None;
            if let Some(control) = shared.control.take() {
                let _ = control.send(Control::Abort);
            }
            (std::mem::take(&mut shared.staged), shared.provider.clone())
        };
        // Saved here, not by the session's task, which would not get to it when quitting.
        self.history.add(&provider, &staged, status);
    }

    fn show_idle(&self) {
        (self.sink)(UiEvent::Text(Staged::default().payload()));
        (self.sink)(idle_status());
    }
}

/// A session's view of the engine; silent once the session has been superseded.
#[derive(Clone)]
struct Ui {
    sink: UiSink,
    shared: Arc<Mutex<Shared>>,
    generation: u64,
    provider: String,
}

impl Ui {
    fn set_state(&self, state: SessionState) -> bool {
        let mut shared = self.shared.lock().unwrap();
        if shared.generation != self.generation {
            return false;
        }
        shared.state = state;
        if state == SessionState::Idle {
            shared.control = None;
        }
        true
    }

    fn status(&self, state: SessionState, text: &str) {
        let (label, css) = match state {
            SessionState::Idle => ("idle", "idle"),
            SessionState::Connecting => ("connecting", "connecting"),
            SessionState::WaitingReady => ("waiting for provider", "connecting"),
            SessionState::Recording => ("recording", "recording"),
            SessionState::Finishing => ("finishing", "finishing"),
        };
        if self.set_state(state) {
            (self.sink)(UiEvent::Status(StatusPayload {
                text: if text.is_empty() { label } else { text }.into(),
                state: css,
                detail: Some(self.provider.clone()),
                open_settings: false,
            }));
        }
    }

    /// End the session. `false` if it was aborted, which has then saved the text already.
    /// `held` is text for the user to insert.
    fn close(&self, held: Option<&str>) -> bool {
        let mut shared = self.shared.lock().unwrap();
        if shared.generation != self.generation {
            return false;
        }
        shared.state = SessionState::Idle;
        shared.control = None;
        shared.staged.clear();
        shared.held = held.map(str::to_string);
        true
    }

    fn message(&self, state: &'static str, message: String, open_settings: bool) {
        if self.close(None) {
            (self.sink)(message_status(state, message, open_settings));
        }
    }

    fn text(&self, staged: &Staged) {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.generation != self.generation {
                return;
            }
            shared.staged = staged.text();
        }
        (self.sink)(UiEvent::Text(staged.payload()));
    }

    fn send(&self, event: UiEvent) {
        if self.shared.lock().unwrap().generation == self.generation {
            (self.sink)(event);
        }
    }
}

enum End {
    Commit {
        wait_for_final: bool,
        reply: oneshot::Sender<String>,
    },
    Abort,
    Failed(String),
    /// A limit was reached; the message says which.
    Limit(String),
}

impl From<Option<Control>> for End {
    fn from(control: Option<Control>) -> Self {
        match control {
            Some(Control::Commit {
                wait_for_final,
                reply,
            }) => End::Commit {
                wait_for_final,
                reply,
            },
            Some(Control::Abort) | None => End::Abort,
        }
    }
}

struct Session {
    ui: Ui,
    staged: Staged,
    history: Arc<History>,
    commit_templates: CommitTemplates,
    recorded: Duration,
    /// The connection failed before the last words were confirmed.
    incomplete: bool,
}

impl Session {
    async fn run(
        mut self,
        config: SessionConfig,
        opener: MicOpener,
        mut control: mpsc::UnboundedReceiver<Control>,
    ) {
        self.ui.text(&self.staged);
        self.ui.status(SessionState::Connecting, "");

        let plan = match ConnectionPlan::build(&config.manifest, &config.values, &config.terms) {
            Ok(plan) => plan,
            Err(err) => return self.ui.message("error", err, true),
        };

        // The microphone opens first so speech during the handshake is not lost.
        let (audio_tx, mut audio) = mpsc::channel(AUDIO_QUEUE);
        let (rate, chunk_ms) = (
            config.manifest.audio.sample_rate,
            config.manifest.audio.chunk_ms,
        );
        let opened =
            tauri::async_runtime::spawn_blocking(move || opener(rate, chunk_ms, audio_tx)).await;
        let mic = match opened {
            Ok(Ok(mic)) => mic,
            Ok(Err(err)) => return self.ui.message("error", err, false),
            Err(err) => return self.ui.message("error", err.to_string(), false),
        };

        let waiting = self.ui.clone();
        let open = Connection::open(plan, move || waiting.status(SessionState::WaitingReady, ""));
        tokio::pin!(open);
        let mut early_commit = None;
        let mut conn = loop {
            tokio::select! {
                result = &mut open => match result {
                    Ok(conn) => break conn,
                    Err(err) => return self.ui.message("error", err, false),
                },
                message = control.recv() => match End::from(message) {
                    commit @ End::Commit { .. } => early_commit = Some(commit),
                    _ => return mic.stop(),
                },
            }
        };

        let end = match early_commit {
            Some(end) => end,
            None => {
                self.ui.status(SessionState::Recording, "");
                let started = Instant::now();
                let end = self
                    .record(&mut conn, &mut audio, &mut control, config.limits)
                    .await;
                self.recorded = started.elapsed();
                end
            }
        };

        match end {
            End::Commit {
                wait_for_final,
                reply,
            } => {
                self.ui.status(SessionState::Finishing, "");
                mic.stop();
                let finished = self
                    .finish(&mut conn, &mut audio, &mut control, wait_for_final)
                    .await;
                conn.close().await;
                if !finished {
                    return;
                }
                let text = self.staged.text();
                if !self.ui.close(None) {
                    return;
                }
                self.history
                    .add(&self.ui.provider, &text, EntryStatus::Inserted);
                if !text.trim().is_empty() {
                    self.ui.send(UiEvent::Committed {
                        provider: self.ui.provider.clone(),
                        words: text.split_whitespace().count() as u64,
                        seconds: self.recorded.as_secs_f64(),
                    });
                }
                self.ui.text(&Staged::default());
                if self.incomplete {
                    self.ui.message("error", INCOMPLETE.into(), false);
                } else {
                    self.ui.status(SessionState::Idle, "");
                }
                let _ = reply.send(text);
            }
            End::Abort => {
                mic.stop();
                conn.close().await;
            }
            End::Failed(err) => {
                mic.stop();
                self.hold("error", err);
            }
            End::Limit(message) => {
                self.ui.status(SessionState::Finishing, "");
                mic.stop();
                let finished = self.finish(&mut conn, &mut audio, &mut control, true).await;
                conn.close().await;
                if finished {
                    let message = if self.incomplete {
                        format!("{message}. {INCOMPLETE}")
                    } else {
                        message
                    };
                    self.hold("notice", message);
                }
            }
        }
    }

    /// End the session without inserting: the focused window may no longer be the right one.
    fn hold(&self, state_if_empty: &'static str, message: String) {
        let text = self.staged.text();
        if text.is_empty() {
            return self.ui.message(state_if_empty, message, false);
        }
        if self.ui.close(Some(&text)) {
            self.history
                .add(&self.ui.provider, &text, EntryStatus::NotInserted);
            self.ui.send(UiEvent::Text(self.staged.payload()));
            self.ui.send(held_status(message, false));
        }
    }

    /// Apply provider events; returns the first provider error.
    fn take(&mut self, events: Vec<SttEvent>) -> Option<String> {
        for event in events {
            match event {
                SttEvent::Error(err) => return Some(err),
                SttEvent::Status(text) if self.ui.shared.lock().unwrap().state
                    == SessionState::Recording =>
                {
                    self.ui.status(SessionState::Recording, &text)
                }
                event => {
                    self.staged.apply(&event);
                    self.ui.text(&self.staged);
                }
            }
        }
        None
    }

    async fn record(
        &mut self,
        conn: &mut Connection,
        audio: &mut mpsc::Receiver<Vec<u8>>,
        control: &mut mpsc::UnboundedReceiver<Control>,
        limits: Limits,
    ) -> End {
        let keepalive = conn.plan.keepalive.clone();
        let period = keepalive.as_ref().map_or(Duration::from_secs(3600), |k| k.0);
        let mut ticker = interval_at(Instant::now() + period, period);
        let mut limit_check = interval(LIMIT_CHECK);
        let mut ping = interval(PING_INTERVAL);
        let mut connected = true;
        let started = Instant::now();
        let mut last_change = started;
        let mut heard = self.staged.text();
        let mut warned = None;
        let mut template_sent = false;
        let (mut level, mut next_level) = (0, started);
        loop {
            let sent = tokio::select! {
                message = control.recv() => return message.into(),
                _ = ping.tick() => conn.ping().await,
                _ = limit_check.tick() => {
                    let silence = conn.silent_for();
                    if silence >= SILENCE_LIMIT {
                        return End::Failed("Connection lost: the provider stopped answering".into());
                    }
                    if connected != (silence < SILENCE_WARNING) {
                        connected = !connected;
                        self.ui.send(UiEvent::Connected(connected));
                    }
                    let text = self.staged.text();
                    if text != heard {
                        heard = text;
                        last_change = Instant::now();
                        template_sent = false;
                    }
                    if !template_sent
                        && last_change.elapsed() >= TEMPLATE_PAUSE
                        && self.staged.template_is_due(self.commit_templates)
                    {
                        template_sent = true;
                        self.ui.send(UiEvent::TemplateReady(self.ui.generation));
                    }
                    let left = |limit: Option<Duration>, since: Instant| {
                        limit.map_or(Duration::MAX, |l| l.saturating_sub(since.elapsed()))
                    };
                    let silent = left(limits.without_text, last_change);
                    let total = left(limits.total, started);
                    if total.is_zero() {
                        return End::Limit("Stopped: maximum dictation length reached".into());
                    }
                    if silent.is_zero() {
                        return End::Limit("Stopped: no new text for a while".into());
                    }
                    let left = silent.min(total);
                    let warning = (left <= STOP_WARNING).then(|| left.as_secs() + 1);
                    if warning != warned {
                        warned = warning;
                        self.ui.send(UiEvent::StoppingIn(warning));
                    }
                    Ok(())
                }
                chunk = audio.recv() => match chunk {
                    Some(chunk) => {
                        level = level.max(pcm16_peak(&chunk));
                        if Instant::now() >= next_level {
                            self.ui.send(UiEvent::Level(level));
                            level = 0;
                            next_level = Instant::now() + LEVEL_INTERVAL;
                        }
                        conn.send_audio(chunk).await
                    }
                    None => return End::Failed("Microphone stopped unexpectedly".into()),
                },
                events = conn.next_events() => match events {
                    Ok(events) => self.take(events).map_or(Ok(()), Err),
                    Err(err) => Err(err),
                },
                _ = ticker.tick(), if keepalive.is_some() => {
                    let frame = keepalive.as_ref().map(|k| k.1.clone()).unwrap_or_default();
                    conn.send(tokio_tungstenite::tungstenite::Message::text(frame)).await
                }
            };
            if let Err(err) = sent {
                return End::Failed(err);
            }
        }
    }

    /// Drain audio, flush and collect the last text. `false` if the user cancelled.
    async fn finish(
        &mut self,
        conn: &mut Connection,
        audio: &mut mpsc::Receiver<Vec<u8>>,
        control: &mut mpsc::UnboundedReceiver<Control>,
        wait_for_final: bool,
    ) -> bool {
        let deadline = Instant::now() + DRAIN_TIMEOUT;
        while let Ok(Some(chunk)) = timeout_at(deadline, audio.recv()).await {
            if let Err(err) = conn.send_audio(chunk).await {
                tracing::warn!("{err}");
                self.incomplete = true;
                return true;
            }
        }

        if let Err(err) = conn.ping().await {
            tracing::warn!("{err}");
            self.incomplete = true;
            return true;
        }
        let settled = self
            .listen(conn, control, Instant::now() + TAIL_SETTLE, |_| false)
            .await;
        if settled != Listen::TimedOut {
            return settled != Listen::Cancelled;
        }
        if let Err(err) = conn.flush().await {
            tracing::warn!("{err}");
            self.incomplete = true;
            return true;
        }
        if !wait_for_final {
            self.incomplete = conn.silent_for() >= SILENCE_WARNING;
            return true;
        }

        let confirms = conn.plan.confirms_flush;
        let pending = !self.staged.partial.trim().is_empty() || self.staged.finals.is_empty();
        let wait = if (confirms && !conn.plan.flush_reply_optional) || pending {
            FLUSH_TIMEOUT
        } else {
            IDLE_FLUSH_TIMEOUT
        };
        let done = move |event: &SttEvent| match event {
            SttEvent::FlushComplete => true,
            SttEvent::Final(_) | SttEvent::FinalReplace(_) => !confirms,
            _ => false,
        };
        let ended = self.listen(conn, control, Instant::now() + wait, done).await;
        if ended == Listen::TimedOut && !conn.silent_for().is_zero() {
            self.incomplete = true;
        }
        ended != Listen::Cancelled
    }

    async fn listen(
        &mut self,
        conn: &mut Connection,
        control: &mut mpsc::UnboundedReceiver<Control>,
        deadline: Instant,
        done: impl Fn(&SttEvent) -> bool,
    ) -> Listen {
        loop {
            tokio::select! {
                message = control.recv() => {
                    // A second commit while finishing is ignored.
                    if matches!(End::from(message), End::Abort) {
                        return Listen::Cancelled;
                    }
                }
                events = timeout_at(deadline, conn.next_events()) => {
                    let Ok(events) = events else { return Listen::TimedOut };
                    let failure = match events {
                        Ok(events) => {
                            let finished = events.iter().any(&done);
                            let error = self.take(events);
                            if finished && error.is_none() {
                                return Listen::Done;
                            }
                            error
                        }
                        Err(err) => Some(err),
                    };
                    // Too late to abandon the dictation: commit what we have.
                    if let Some(err) = failure {
                        tracing::warn!("While finishing: {err}");
                        self.incomplete = true;
                        return Listen::Done;
                    }
                }
            }
        }
    }
}

/// Peak of little-endian 16-bit samples, in percent of full scale.
fn pcm16_peak(chunk: &[u8]) -> u8 {
    let peak = chunk
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
        .max()
        .unwrap_or(0);
    (u32::from(peak) * 100 / 32768) as u8
}

#[derive(PartialEq)]
enum Listen {
    Done,
    TimedOut,
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{load_manifests, settings};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use crate::history::HistoryMode;
    use std::path::{Path, PathBuf};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;

    struct FakeMic(Mutex<Option<mpsc::Sender<Vec<u8>>>>, Arc<Mutex<bool>>);
    impl Microphone for FakeMic {
        fn stop(&self) {
            self.0.lock().unwrap().take();
            *self.1.lock().unwrap() = true;
        }
    }

    /// Yields two chunks, then stays open until stopped.
    fn fake_mic(stopped: Arc<Mutex<bool>>) -> MicOpener {
        Box::new(move |_, _, tx| {
            tx.try_send(vec![1; 4]).unwrap();
            tx.try_send(vec![2; 4]).unwrap();
            Ok(Box::new(FakeMic(Mutex::new(Some(tx)), stopped)))
        })
    }

    struct Harness {
        engine: DictationEngine,
        events: Arc<Mutex<Vec<UiEvent>>>,
        mic_stopped: Arc<Mutex<bool>>,
        data_dir: PathBuf,
        history: Arc<History>,
    }

    impl Harness {
        fn start(id: &str, url: &str) -> Self {
            Self::start_limited(id, url, Limits::default(), HistoryMode::Keep)
        }

        fn start_limited(id: &str, url: &str, limits: Limits, mode: HistoryMode) -> Self {
            let events = Arc::new(Mutex::new(Vec::new()));
            let log = events.clone();
            let data_dir = std::env::temp_dir().join(format!("carbonstt-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&data_dir).unwrap();
            let history = Arc::new(History::new(data_dir.clone(), mode));
            let engine = DictationEngine::new(
                Arc::new(move |e| log.lock().unwrap().push(e)),
                history.clone(),
            );
            let mic_stopped = Arc::new(Mutex::new(false));
            let config = Self::session_config(id, url, limits);
            engine.start_with(config, fake_mic(mic_stopped.clone())).unwrap();
            Self {
                engine,
                events,
                mic_stopped,
                data_dir,
                history,
            }
        }

        fn session_config(id: &str, url: &str, limits: Limits) -> SessionConfig {
            let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../providers"));
            let mut manifest = load_manifests(&[dir])
                .into_iter()
                .find(|m| m.id == id)
                .unwrap();
            manifest.connection.url = url.to_string();
            let mut values = settings::effective_values(&manifest, None);
            values.insert("api_key".into(), json!("k"));
            SessionConfig {
                manifest,
                values,
                terms: vec![],
                device_name: String::new(),
                hostapi: String::new(),
                limits,
                rules: Arc::new(
                    Rules::build(&[("t".into(), "[liver]\nLiver text.".into())], "template").0,
                ),
                commit_templates: CommitTemplates::Alone,
            }
        }

        async fn until(&self, what: impl Fn(&[UiEvent]) -> bool) {
            // Longer than FLUSH_TIMEOUT, for servers that never confirm.
            let deadline = Instant::now() + FLUSH_TIMEOUT * 3;
            while Instant::now() < deadline {
                if what(&self.events.lock().unwrap()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("timed out: {:?}", self.events.lock().unwrap());
        }

        fn history(&self) -> Vec<String> {
            self.history.list().into_iter().map(|e| e.text).collect()
        }

        fn newest_status(&self) -> EntryStatus {
            self.history.list()[0].status
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.data_dir);
        }
    }

    fn has_text(finals: &'static str) -> impl Fn(&[UiEvent]) -> bool {
        move |events| {
            events
                .iter()
                .any(|e| matches!(e, UiEvent::Text(t) if t.finals == finals))
        }
    }

    /// Serve one client: `reply` maps each received message to the messages to send back.
    async fn server(
        reply: impl Fn(&Message) -> Vec<Value> + Send + 'static,
    ) -> (String, tokio::task::JoinHandle<Vec<Message>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut seen = Vec::new();
            while let Some(Ok(message)) = ws.next().await {
                if message.is_close() {
                    break;
                }
                if message.is_ping() {
                    continue;
                }
                for out in reply(&message) {
                    ws.send(Message::text(out.to_string())).await.unwrap();
                }
                seen.push(message);
            }
            seen
        });
        (url, task)
    }

    fn soniox_reply(message: &Message) -> Vec<Value> {
        let token = |text: &str, done: bool| json!({"text": text, "is_final": done});
        match message {
            Message::Binary(b) if b[0] == 1 => {
                vec![json!({"tokens": [token("Liver", true), token(" is", false)]})]
            }
            Message::Text(t) if t.contains("finalize") => vec![json!({"tokens": [
                token(" is \u{201C}normal\u{201D}.", true), token("<fin>", true)
            ]})],
            _ => vec![],
        }
    }

    #[tokio::test]
    async fn commit_flushes_and_returns_clean_text() {
        let (url, server) = server(soniox_reply).await;
        let h = Harness::start("soniox", &url);
        h.until(has_text("Liver")).await;
        assert_eq!(h.engine.state(), SessionState::Recording);

        let text = h.engine.commit(true).await;
        assert_eq!(text.as_deref(), Some("Liver is \"normal\"."));
        assert!(!is_state("error")(&h.events.lock().unwrap()));
        assert_eq!(h.history(), ["Liver is \"normal\"."]);
        assert_eq!(h.engine.state(), SessionState::Idle);
        assert!(*h.mic_stopped.lock().unwrap());

        let seen = server.await.unwrap();
        assert!(seen[0].to_text().unwrap().contains("\"model\""));
        assert!(seen[1].is_binary() && seen[2].is_binary());
        assert!(seen[3].to_text().unwrap().contains("finalize"));
        // Soniox ends the stream with an empty text frame.
        assert_eq!(seen[4], Message::text(""));
    }

    #[tokio::test]
    async fn a_template_alone_is_reported_once_and_committed_as_its_text() {
        let (url, _server) = server(|message| match message {
            Message::Binary(b) if b[0] == 1 => {
                vec![json!({"tokens": [{"text": "Template liver", "is_final": true}]})]
            }
            _ => vec![],
        })
        .await;
        let h = Harness::start("soniox", &url);
        h.until(has_text("Liver text.")).await;
        let ready = |events: &[UiEvent]| {
            events.iter().filter(|e| matches!(e, UiEvent::TemplateReady(_))).count()
        };
        h.until(|events| ready(events) == 1).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(ready(&h.events.lock().unwrap()), 1);
        assert!(h.events.lock().unwrap().contains(&UiEvent::TemplateReady(h.engine.generation())));
        assert_eq!(h.engine.commit(false).await.as_deref(), Some("Liver text."));
        assert_eq!(h.history(), ["Liver text."]);
        let counted = |e: &UiEvent| matches!(e, UiEvent::Committed { words: 2, seconds, .. } if *seconds > 1.0);
        assert!(h.events.lock().unwrap().iter().any(counted));
    }

    #[test]
    fn text_before_a_template_only_commits_when_asked_to() {
        let (rules, _) = Rules::build(&[("t".into(), "[liver]\nLiver text.".into())], "template");
        let mut staged = Staged {
            rules: Arc::new(rules),
            ..Staged::default()
        };
        staged.apply(&SttEvent::Final("CT abdomen. Template liver.".into()));
        assert!(!staged.template_is_due(CommitTemplates::Never));
        assert!(!staged.template_is_due(CommitTemplates::Alone));
        assert!(staged.template_is_due(CommitTemplates::Last));
        // Still speaking.
        staged.apply(&SttEvent::Partial("The".into()));
        assert!(!staged.template_is_due(CommitTemplates::Last));
    }

    #[test]
    fn a_phrase_split_over_segments_is_replaced_once_complete() {
        let (rules, _) = Rules::build(&[("f".into(), "new line => \\n".into())], "");
        let mut staged = Staged {
            rules: Arc::new(rules),
            ..Staged::default()
        };
        staged.apply(&SttEvent::Final("One. New".into()));
        assert_eq!(staged.payload().finals, "One. New");
        staged.apply(&SttEvent::Final("line.".into()));
        assert_eq!(staged.payload().finals, "One.\n");
        staged.apply(&SttEvent::Partial("Two".into()));
        assert_eq!(staged.text(), "One.\nTwo");
    }

    #[tokio::test]
    async fn waits_for_ready_and_commit_during_handshake_keeps_audio() {
        let (url, server) = server(|message| match message {
            Message::Text(t) if t.contains("session.update") => {
                std::thread::sleep(Duration::from_millis(200));
                vec![json!({"type": "session.updated"})]
            }
            Message::Text(t) if t.contains("input_audio_buffer.commit") => vec![json!({
                "type": "conversation.item.input_audio_transcription.completed",
                "transcript": "Done."
            })],
            _ => vec![],
        })
        .await;
        let h = Harness::start("openai_realtime", &url);
        assert_eq!(h.engine.commit(true).await.as_deref(), Some("Done."));
        let seen = server.await.unwrap();
        let appends = seen
            .iter()
            .filter(|m| m.to_text().unwrap().contains("input_audio_buffer.append"))
            .count();
        assert_eq!(appends, 2);
    }

    #[tokio::test]
    async fn deepgram_commit_waits_for_the_finalized_tail() {
        let result = |text: &str, flushed: bool| {
            json!({"type": "Results", "is_final": true, "from_finalize": flushed,
                "channel": {"alternatives": [{"transcript": text}]}})
        };
        let (url, _server) = server(move |message| match message {
            Message::Binary(b) if b[0] == 1 => vec![result("Liver is", false)],
            // An ordinary final may still arrive first; it must not end the wait.
            Message::Text(t) if t.contains("Finalize") => {
                vec![result("not", false), result("enlarged.", true)]
            }
            _ => vec![],
        })
        .await;
        let h = Harness::start("deepgram", &url);
        h.until(has_text("Liver is")).await;
        let text = h.engine.commit(true).await;
        assert_eq!(text.as_deref(), Some("Liver is not enlarged."));
    }

    #[tokio::test]
    async fn speechmatics_commit_forces_the_end_of_the_utterance() {
        let (url, server) = server(|message| match message {
            Message::Text(t) if t.contains("StartRecognition") => {
                vec![json!({"message": "RecognitionStarted"})]
            }
            Message::Text(t) if t.contains("ForceEndOfUtterance") => vec![
                json!({"message": "AddTranscript", "metadata": {"transcript": "No effusion"}}),
                json!({"message": "AddTranscript", "metadata": {"transcript": ". "}}),
                json!({"message": "EndOfUtterance", "forced": true}),
            ],
            _ => vec![],
        })
        .await;
        let h = Harness::start("speechmatics", &url);
        assert_eq!(h.engine.commit(true).await.as_deref(), Some("No effusion."));
        let seen = server.await.unwrap();
        assert!(seen[0].to_text().unwrap().contains("StartRecognition"));
        assert_eq!(seen.iter().filter(|m| m.is_binary()).count(), 2);
    }

    #[tokio::test]
    async fn discard_keeps_text_in_history_only() {
        let (url, server) = server(soniox_reply).await;
        let h = Harness::start("soniox", &url);
        h.until(has_text("Liver")).await;
        h.engine.discard();
        assert_eq!(h.engine.state(), SessionState::Idle);
        server.await.unwrap();
        assert!(*h.mic_stopped.lock().unwrap());
        assert_eq!(h.history(), ["Liver is"]);
        assert_eq!(h.newest_status(), EntryStatus::Discarded);
        assert_eq!(h.history.last(), None);
        assert!(!h.engine.is_active());
        assert!(h.engine.commit(true).await.is_none());
    }

    #[tokio::test]
    async fn provider_error_ends_session_and_keeps_text() {
        let (url, _server) = server(|message| match message {
            Message::Binary(b) if b[0] == 1 => {
                vec![json!({"tokens": [{"text": "Kept", "is_final": true}]})]
            }
            Message::Binary(_) => vec![json!({"error_message": "quota"})],
            _ => vec![],
        })
        .await;
        let h = Harness::start("soniox", &url);
        h.until(|events| {
            events.iter().any(|e| {
                matches!(e, UiEvent::Status(s) if s.state == "held"
                    && s.detail.as_deref() == Some("quota"))
            })
        })
        .await;
        assert_eq!(h.history(), ["Kept"]);
        assert_eq!(h.newest_status(), EntryStatus::NotInserted);
        assert_eq!(h.engine.state(), SessionState::Idle);
        assert!(h.engine.is_active());
        assert_eq!(h.engine.take_held().as_deref(), Some("Kept"));
        assert_eq!(h.engine.take_held(), None);
        assert!(!h.engine.is_active());
    }

    /// Sends one word, answers pings for a moment, then stays silent for `silence`.
    async fn stalling_server(silence: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let word = json!({"tokens": [{"text": "Kept", "is_final": true}]});
            ws.send(Message::text(word.to_string())).await.unwrap();
            let answering = async { while let Some(Ok(_)) = ws.next().await {} };
            let _ = tokio::time::timeout(Duration::from_millis(500), answering).await;
            tokio::time::sleep(silence).await;
            while let Some(Ok(_)) = ws.next().await {}
        });
        url
    }

    #[tokio::test]
    async fn a_silent_connection_warns_then_ends_and_keeps_the_text() {
        let url = stalling_server(Duration::from_secs(60)).await;
        let h = Harness::start("soniox", &url);
        h.until(|events| events.contains(&UiEvent::Connected(false))).await;
        assert_eq!(h.engine.state(), SessionState::Recording);
        h.until(is_state("held")).await;
        assert_eq!(h.engine.take_held().as_deref(), Some("Kept"));
        assert!(*h.mic_stopped.lock().unwrap());
    }

    #[tokio::test]
    async fn a_short_interruption_only_warns() {
        let url = stalling_server(Duration::from_millis(1200)).await;
        let h = Harness::start("soniox", &url);
        h.until(|events| events.contains(&UiEvent::Connected(true))).await;
        assert!(h.events.lock().unwrap().contains(&UiEvent::Connected(false)));
        assert_eq!(h.engine.state(), SessionState::Recording);
    }

    #[tokio::test]
    async fn committing_on_a_silent_connection_says_that_the_end_may_be_missing() {
        let url = stalling_server(Duration::from_secs(60)).await;
        let h = Harness::start("soniox", &url);
        h.until(|events| events.contains(&UiEvent::Connected(false))).await;
        assert_eq!(h.engine.commit(true).await.as_deref(), Some("Kept"));
        let warned = |e: &UiEvent| matches!(e, UiEvent::Status(s) if s.detail.as_deref() == Some(INCOMPLETE));
        assert!(h.events.lock().unwrap().iter().any(warned));
    }

    fn is_state(state: &'static str) -> impl Fn(&[UiEvent]) -> bool {
        move |events| {
            events
                .iter()
                .any(|e| matches!(e, UiEvent::Status(s) if s.state == state))
        }
    }

    #[tokio::test]
    async fn quitting_saves_the_running_dictation() {
        let (url, _server) = server(soniox_reply).await;
        let h = Harness::start("soniox", &url);
        h.until(has_text("Liver")).await;
        h.engine.stop();
        // At once: the process ends right after this.
        assert_eq!(h.history(), ["Liver is"]);
        assert_eq!(h.newest_status(), EntryStatus::NotInserted);
    }

    #[tokio::test]
    async fn stops_without_new_text_and_holds_the_finalized_text() {
        let (url, server) = server(soniox_reply).await;
        let limits = Limits {
            without_text: Some(Duration::from_millis(600)),
            total: None,
        };
        let h = Harness::start_limited("soniox", &url, limits, HistoryMode::Off);
        h.until(is_state("held")).await;
        assert!(h
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::StoppingIn(Some(_)))));
        assert!(*h.mic_stopped.lock().unwrap());
        server.await.unwrap();
        // Held in the overlay even though nothing goes to History.
        assert!(h.history().is_empty());
        assert_eq!(h.engine.take_held().as_deref(), Some("Liver is \"normal\"."));
    }

    #[tokio::test]
    async fn maximum_length_with_nothing_said_only_shows_a_notice() {
        let (url, _server) = server(|_| vec![]).await;
        let limits = Limits {
            without_text: None,
            total: Some(Duration::from_millis(300)),
        };
        let h = Harness::start_limited("soniox", &url, limits, HistoryMode::Keep);
        h.until(is_state("notice")).await;
        assert!(!h.engine.is_active() && h.history().is_empty());
    }

    #[tokio::test]
    async fn new_text_postpones_the_stop() {
        let limits = Limits {
            without_text: Some(Duration::from_millis(700)),
            total: None,
        };
        // Only for its engine.
        let h = Harness::start("soniox", "ws://127.0.0.1:9");
        h.engine.discard();
        let (tx_out, tx_in) = std::sync::mpsc::channel();
        let stopped = Arc::new(Mutex::new(false));
        let flag = stopped.clone();
        // Every chunk brings one more word.
        let (url, _server) = server(|message| match message {
            Message::Binary(_) => vec![json!({"tokens": [{"text": " word", "is_final": true}]})],
            _ => vec![],
        })
        .await;
        let config = Harness::session_config("soniox", &url, limits);
        h.engine
            .start_with(
                config,
                Box::new(move |_, _, tx| {
                    tx_out.send(tx.clone()).unwrap();
                    Ok(Box::new(FakeMic(Mutex::new(Some(tx)), flag)))
                }),
            )
            .unwrap();
        let feed = tokio::task::spawn_blocking(move || tx_in.recv().unwrap())
            .await
            .unwrap();
        for _ in 0..6 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            feed.try_send(vec![0; 4]).unwrap();
            assert_ne!(h.engine.state(), SessionState::Idle);
        }
        drop(feed);
        h.until(is_state("held")).await;
    }

    #[tokio::test]
    async fn a_new_dictation_never_contains_held_text() {
        let (url, _server) = server(soniox_reply).await;
        let h = Harness::start("soniox", &url);
        h.engine.discard();
        assert!(h.engine.hold("Other text".into(), "Paste failed".into()));
        assert!(h.engine.is_active());
        let (url, _second) = server(soniox_reply).await;
        let config = Harness::session_config("soniox", &url, Limits::default());
        h.engine
            .start_with(config, fake_mic(h.mic_stopped.clone()))
            .unwrap();
        assert!(!h.engine.hold("x".into(), "y".into()));
        h.until(has_text("Liver")).await;
        assert_eq!(
            h.engine.commit(true).await.as_deref(),
            Some("Liver is \"normal\".")
        );
        assert_eq!(h.engine.take_held(), None);
    }

    #[test]
    fn peak_of_pcm16() {
        assert_eq!(pcm16_peak(&[]), 0);
        assert_eq!(pcm16_peak(&[0, 0, 0, 0x40]), 50);
        assert_eq!(pcm16_peak(&[0, 0x80]), 100);
    }

    #[test]
    fn staged_text_spacing() {
        let mut s = Staged::default();
        s.apply(&SttEvent::Final("First.".into()));
        s.apply(&SttEvent::Partial("second".into()));
        assert_eq!(s.payload().partial, " second");
        s.apply(&SttEvent::Final("Second".into()));
        s.apply(&SttEvent::Final(", third".into()));
        assert_eq!(s.text(), "First. Second, third");

        let mut tokens = Staged::default();
        tokens.apply(&SttEvent::FinalFragment("Radi".into()));
        tokens.apply(&SttEvent::Partial("ology".into()));
        assert_eq!(tokens.text(), "Radiology");
    }
}
