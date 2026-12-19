//! Channel lifecycle and per-channel worker modelling for OpenCapture Stream
//! (LV-SVC-02).
//!
//! Each channel owns three worker slots mirroring the per-channel process model:
//! `program`, `encode`, and `preview`. The in-memory [`ChannelManager`] is
//! transport-agnostic; HTTP routes in [`crate::http`] call the same methods.
//!
//! Lifecycle (all other transitions are illegal):
//!
//! ```text
//! Waiting --start--> Queued --spawn--> Recording --stop--> Pending --complete--> Complete
//!    \                  \                  \                  \
//!     +------------------+------------------+------------------+--fail--> Failed
//! ```
//!
//! Worker flags through the normal lifecycle:
//!
//! | State      | program | encode | preview |
//! |------------|---------|--------|---------|
//! | Waiting    | false   | false  | false   |
//! | Queued     | false   | false  | false   | (transient inside `start`)
//! | Recording  | true    | true   | true    |
//! | Pending    | false   | true   | false   | (encode drains the output)
//! | Complete   | false   | false  | false   |
//! | Failed     | false   | false  | false   |

use std::fmt;

use serde_json::{json, Map, Value};

/// Channel lifecycle state. String form is PascalCase (`Waiting`, `Recording`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelState {
    Waiting,
    Queued,
    Recording,
    Pending,
    Complete,
    Failed,
}

impl ChannelState {
    pub const ALL: [ChannelState; 6] = [
        ChannelState::Waiting,
        ChannelState::Queued,
        ChannelState::Recording,
        ChannelState::Pending,
        ChannelState::Complete,
        ChannelState::Failed,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ChannelState::Waiting => "Waiting",
            ChannelState::Queued => "Queued",
            ChannelState::Recording => "Recording",
            ChannelState::Pending => "Pending",
            ChannelState::Complete => "Complete",
            ChannelState::Failed => "Failed",
        }
    }

    /// Case-insensitive parser for states exchanged over configuration or APIs.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "waiting" => Some(ChannelState::Waiting),
            "queued" => Some(ChannelState::Queued),
            "recording" => Some(ChannelState::Recording),
            "pending" => Some(ChannelState::Pending),
            "complete" => Some(ChannelState::Complete),
            "failed" => Some(ChannelState::Failed),
            _ => None,
        }
    }

    /// Legal next states:
    /// - `Waiting -> Queued | Failed`
    /// - `Queued -> Recording | Failed`
    /// - `Recording -> Pending | Failed`
    /// - `Pending -> Complete | Failed`
    /// - `Complete` and `Failed` are terminal.
    pub fn allowed_transitions(&self) -> &'static [ChannelState] {
        match self {
            ChannelState::Waiting => &[ChannelState::Queued, ChannelState::Failed],
            ChannelState::Queued => &[ChannelState::Recording, ChannelState::Failed],
            ChannelState::Recording => &[ChannelState::Pending, ChannelState::Failed],
            ChannelState::Pending => &[ChannelState::Complete, ChannelState::Failed],
            ChannelState::Complete | ChannelState::Failed => &[],
        }
    }

    pub fn can_transition_to(&self, next: ChannelState) -> bool {
        self.allowed_transitions().contains(&next)
    }

    pub fn is_terminal(&self) -> bool {
        self.allowed_transitions().is_empty()
    }

    /// Apply a legal transition, or leave the state unchanged and return an error.
    pub fn transition(&mut self, next: ChannelState) -> Result<(), ChannelError> {
        if self.can_transition_to(next) {
            *self = next;
            Ok(())
        } else {
            Err(ChannelError::IllegalTransition {
                from: *self,
                to: next,
            })
        }
    }
}

impl fmt::Display for ChannelState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelError {
    NotFound(u32),
    InvalidInput(String),
    IllegalTransition {
        from: ChannelState,
        to: ChannelState,
    },
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChannelError::NotFound(id) => write!(f, "channel {id} not found"),
            ChannelError::InvalidInput(message) => f.write_str(message),
            ChannelError::IllegalTransition { from, to } => {
                write!(f, "illegal channel transition: {from} -> {to}")
            }
        }
    }
}

impl std::error::Error for ChannelError {}

/// The per-channel workers modelled by the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkerKind {
    Program,
    Encode,
    Preview,
}

impl WorkerKind {
    pub const ALL: [WorkerKind; 3] = [WorkerKind::Program, WorkerKind::Encode, WorkerKind::Preview];

    pub fn as_str(&self) -> &'static str {
        match self {
            WorkerKind::Program => "program",
            WorkerKind::Encode => "encode",
            WorkerKind::Preview => "preview",
        }
    }
}

/// Running flags for the three per-channel workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Workers {
    pub program: bool,
    pub encode: bool,
    pub preview: bool,
}

impl Workers {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn is_running(&self, kind: WorkerKind) -> bool {
        match kind {
            WorkerKind::Program => self.program,
            WorkerKind::Encode => self.encode,
            WorkerKind::Preview => self.preview,
        }
    }

    /// Model spawning one worker.
    pub fn spawn(&mut self, kind: WorkerKind) {
        match kind {
            WorkerKind::Program => self.program = true,
            WorkerKind::Encode => self.encode = true,
            WorkerKind::Preview => self.preview = true,
        }
    }

    /// Model one worker exiting.
    pub fn exit(&mut self, kind: WorkerKind) {
        match kind {
            WorkerKind::Program => self.program = false,
            WorkerKind::Encode => self.encode = false,
            WorkerKind::Preview => self.preview = false,
        }
    }

    pub fn exit_all(&mut self) {
        *self = Self::none();
    }

    pub fn active_count(&self) -> usize {
        self.program as usize + self.encode as usize + self.preview as usize
    }

    pub fn any(&self) -> bool {
        self.program || self.encode || self.preview
    }

    pub fn all(&self) -> bool {
        self.program && self.encode && self.preview
    }

    pub fn to_json(&self) -> Value {
        json!({
            "program": self.program,
            "encode": self.encode,
            "preview": self.preview,
        })
    }
}

/// Optional descriptive metadata attached to a channel. All fields are
/// accepted by `POST /api/channels` and updated through `PUT /api/channels/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelDetails {
    pub description: String,
    pub program: String,
    pub video_stream: String,
    pub audio_stream: String,
    pub captioning: bool,
    pub package: String,
    pub outputs: String,
}

/// Partial update for an existing channel; `None` leaves the field unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelUpdate {
    pub name: Option<String>,
    pub source: Option<String>,
    pub description: Option<String>,
    pub program: Option<String>,
    pub video_stream: Option<String>,
    pub audio_stream: Option<String>,
    pub captioning: Option<bool>,
    pub package: Option<String>,
    pub outputs: Option<String>,
}

/// One configured channel and its current lifecycle/worker state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub source: String,
    pub state: ChannelState,
    pub workers: Workers,
    pub description: String,
    pub program: String,
    pub video_stream: String,
    pub audio_stream: String,
    pub captioning: bool,
    pub package: String,
    pub outputs: String,
}

impl Channel {
    /// Construct a fresh channel in `Waiting` with all workers stopped and
    /// empty optional metadata.
    pub fn new(id: u32, name: impl Into<String>, source: impl Into<String>) -> Self {
        Self::with_details(id, name, source, ChannelDetails::default())
    }

    /// Construct a fresh channel with optional descriptive metadata.
    pub fn with_details(
        id: u32,
        name: impl Into<String>,
        source: impl Into<String>,
        details: ChannelDetails,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            source: source.into(),
            state: ChannelState::Waiting,
            workers: Workers::none(),
            description: details.description,
            program: details.program,
            video_stream: details.video_stream,
            audio_stream: details.audio_stream,
            captioning: details.captioning,
            package: details.package,
            outputs: details.outputs,
        }
    }

    /// Start a `Waiting` channel: `Waiting -> Queued -> Recording`.
    ///
    /// While `Queued` the program, encode and preview workers are spawned, then
    /// the channel enters `Recording`. Starting any non-`Waiting` channel fails
    /// with an illegal-transition error and changes nothing.
    pub fn start(&mut self) -> Result<(), ChannelError> {
        self.state.transition(ChannelState::Queued)?;
        for kind in WorkerKind::ALL {
            self.workers.spawn(kind);
        }
        if let Err(err) = self.state.transition(ChannelState::Recording) {
            // Defensive rollback; the state table makes this branch unreachable.
            self.workers.exit_all();
            return Err(err);
        }
        Ok(())
    }

    /// Stop a `Recording` channel: `Recording -> Pending`.
    ///
    /// The program and preview workers exit; the encode worker stays alive to
    /// drain and finalize the pending output.
    pub fn stop(&mut self) -> Result<(), ChannelError> {
        self.state.transition(ChannelState::Pending)?;
        self.workers.exit(WorkerKind::Program);
        self.workers.exit(WorkerKind::Preview);
        Ok(())
    }

    /// Finalize a `Pending` channel: `Pending -> Complete`.
    ///
    /// Completion exits the draining encode worker and leaves no worker running.
    pub fn complete(&mut self) -> Result<(), ChannelError> {
        self.state.transition(ChannelState::Complete)?;
        self.workers.exit(WorkerKind::Encode);
        self.workers.exit_all();
        Ok(())
    }

    /// Fail any non-terminal channel: `* -> Failed`, with every worker exited.
    ///
    /// Terminal channels (`Complete`, `Failed`) reject this as an illegal
    /// transition. The transient `Queued` state can also fail if a caller drives
    /// the state machine directly.
    pub fn fail(&mut self) -> Result<(), ChannelError> {
        self.state.transition(ChannelState::Failed)?;
        self.workers.exit_all();
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "source": self.source,
            "state": self.state.as_str(),
            "workers": self.workers.to_json(),
            "description": self.description,
            "program": self.program,
            "video_stream": self.video_stream,
            "audio_stream": self.audio_stream,
            "captioning": self.captioning,
            "package": self.package,
            "outputs": self.outputs,
        })
    }

    /// Restore a channel from the JSON shape produced by [`Self::to_json`].
    ///
    /// Unknown fields are ignored; known fields with missing/invalid values are
    /// rejected with a descriptive error. Used by state-file loading.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "channel must be a JSON object".to_string())?;
        let id = match obj.get("id") {
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| "channel.id must be a positive integer".to_string())?,
            None => return Err("channel.id is required".into()),
        };
        let name = required_string(obj, "name", "channel")?;
        let source = required_string(obj, "source", "channel")?;
        if name.trim().is_empty() {
            return Err("channel.name must not be empty".into());
        }
        if source.trim().is_empty() {
            return Err("channel.source must not be empty".into());
        }
        let state = match obj.get("state") {
            Some(Value::String(text)) => ChannelState::parse(text)
                .ok_or_else(|| format!("channel.state is not recognized: '{text}'"))?,
            Some(_) => return Err("channel.state must be a string".into()),
            None => return Err("channel.state is required".into()),
        };
        let workers = match obj.get("workers") {
            None | Some(Value::Null) => Workers::none(),
            Some(Value::Object(workers)) => Workers {
                program: optional_bool(workers, "program", "channel.workers")?,
                encode: optional_bool(workers, "encode", "channel.workers")?,
                preview: optional_bool(workers, "preview", "channel.workers")?,
            },
            Some(_) => return Err("channel.workers must be a JSON object".into()),
        };
        Ok(Self {
            id,
            name: name.trim().to_string(),
            source: source.trim().to_string(),
            state,
            workers,
            description: optional_string(obj, "description", "channel")?,
            program: optional_string(obj, "program", "channel")?,
            video_stream: optional_string(obj, "video_stream", "channel")?,
            audio_stream: optional_string(obj, "audio_stream", "channel")?,
            captioning: optional_bool(obj, "captioning", "channel")?,
            package: optional_string(obj, "package", "channel")?,
            outputs: optional_string(obj, "outputs", "channel")?,
        })
    }
}

fn required_string(obj: &Map<String, Value>, key: &str, context: &str) -> Result<String, String> {
    match obj.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{context}.{key} must be a string")),
        None => Err(format!("{context}.{key} is required")),
    }
}

fn optional_string(obj: &Map<String, Value>, key: &str, context: &str) -> Result<String, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{context}.{key} must be a string")),
    }
}

fn optional_bool(obj: &Map<String, Value>, key: &str, context: &str) -> Result<bool, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(format!("{context}.{key} must be a boolean")),
    }
}

/// In-memory channel collection providing `create`, `list`, `start`, `stop`,
/// `complete`, `fail` and a worker snapshot for the HTTP API.
#[derive(Debug, Clone, Default)]
pub struct ChannelManager {
    channels: Vec<Channel>,
    next_id: u32,
}

impl ChannelManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// List all channels in creation order.
    pub fn list(&self) -> &[Channel] {
        &self.channels
    }

    pub fn get(&self, id: u32) -> Option<&Channel> {
        self.channels.iter().find(|channel| channel.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Result<&mut Channel, ChannelError> {
        self.channels
            .iter_mut()
            .find(|channel| channel.id == id)
            .ok_or(ChannelError::NotFound(id))
    }

    /// Create a channel in `Waiting` with no workers. IDs start at 1 and names
    /// and sources are trimmed and required to be non-empty.
    pub fn create(&mut self, name: &str, source: &str) -> Result<u32, ChannelError> {
        self.create_with_details(name, source, ChannelDetails::default())
    }

    /// Create a channel with optional descriptive metadata.
    pub fn create_with_details(
        &mut self,
        name: &str,
        source: &str,
        details: ChannelDetails,
    ) -> Result<u32, ChannelError> {
        let name = name.trim();
        let source = source.trim();
        if name.is_empty() {
            return Err(ChannelError::InvalidInput(
                "channel name must not be empty".into(),
            ));
        }
        if source.is_empty() {
            return Err(ChannelError::InvalidInput(
                "channel source must not be empty".into(),
            ));
        }
        let id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| ChannelError::InvalidInput("channel id space is exhausted".into()))?;
        self.next_id = id;
        self.channels
            .push(Channel::with_details(id, name, source, details));
        Ok(id)
    }

    /// Apply a partial update to a channel's configuration. Missing ids yield
    /// `NotFound`; blank names/sources yield `InvalidInput` and change nothing.
    pub fn update(&mut self, id: u32, update: ChannelUpdate) -> Result<(), ChannelError> {
        // Validate before mutating so a rejected update leaves the channel untouched.
        let name = match update.name {
            Some(name) => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return Err(ChannelError::InvalidInput(
                        "channel name must not be empty".into(),
                    ));
                }
                Some(trimmed.to_string())
            }
            None => None,
        };
        let source = match update.source {
            Some(source) => {
                let trimmed = source.trim();
                if trimmed.is_empty() {
                    return Err(ChannelError::InvalidInput(
                        "channel source must not be empty".into(),
                    ));
                }
                Some(trimmed.to_string())
            }
            None => None,
        };
        let channel = self.get_mut(id)?;
        if let Some(name) = name {
            channel.name = name;
        }
        if let Some(source) = source {
            channel.source = source;
        }
        if let Some(description) = update.description {
            channel.description = description.trim().to_string();
        }
        if let Some(program) = update.program {
            channel.program = program.trim().to_string();
        }
        if let Some(video_stream) = update.video_stream {
            channel.video_stream = video_stream.trim().to_string();
        }
        if let Some(audio_stream) = update.audio_stream {
            channel.audio_stream = audio_stream.trim().to_string();
        }
        if let Some(captioning) = update.captioning {
            channel.captioning = captioning;
        }
        if let Some(package) = update.package {
            channel.package = package.trim().to_string();
        }
        if let Some(outputs) = update.outputs {
            channel.outputs = outputs.trim().to_string();
        }
        Ok(())
    }

    /// Remove a channel by id and return it.
    pub fn remove(&mut self, id: u32) -> Result<Channel, ChannelError> {
        let pos = self
            .channels
            .iter()
            .position(|c| c.id == id)
            .ok_or(ChannelError::NotFound(id))?;
        Ok(self.channels.remove(pos))
    }

    pub fn start(&mut self, id: u32) -> Result<(), ChannelError> {
        self.get_mut(id)?.start()
    }

    pub fn stop(&mut self, id: u32) -> Result<(), ChannelError> {
        self.get_mut(id)?.stop()
    }

    pub fn complete(&mut self, id: u32) -> Result<(), ChannelError> {
        self.get_mut(id)?.complete()
    }

    pub fn fail(&mut self, id: u32) -> Result<(), ChannelError> {
        self.get_mut(id)?.fail()
    }

    /// Persistable snapshot of the manager: `{"next_id": N, "items": [channel...]}`.
    /// `next_id` is the last allocated id (0 before the first channel).
    pub fn snapshot_json(&self) -> Value {
        let items: Vec<Value> = self.channels.iter().map(Channel::to_json).collect();
        json!({
            "next_id": self.next_id,
            "items": items,
        })
    }

    /// Restore a manager from the shape produced by [`Self::snapshot_json`].
    /// Unknown fields are ignored; ids must be positive and unique.
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "channels must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("channels.items must be an array".into()),
            None => return Err("channels.items is required".into()),
        };
        let mut channels: Vec<Channel> = Vec::with_capacity(items.len());
        let mut max_id: u32 = 0;
        for (index, item) in items.iter().enumerate() {
            let channel = Channel::from_json(item)
                .map_err(|err| format!("channels.items[{index}]: {err}"))?;
            if channels.iter().any(|existing| existing.id == channel.id) {
                return Err(format!(
                    "channels.items[{index}]: duplicate channel id {}",
                    channel.id
                ));
            }
            max_id = max_id.max(channel.id);
            channels.push(channel);
        }
        let declared = match obj.get("next_id") {
            None | Some(Value::Null) => max_id,
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| "channels.next_id must be a non-negative integer".to_string())?,
        };
        Ok(Self {
            channels,
            next_id: declared.max(max_id),
        })
    }

    /// Worker snapshot for `GET /api/workers`: one row per channel and worker
    /// kind, plus running and total counts.
    pub fn workers_json(&self) -> Value {
        let mut rows = Vec::new();
        for channel in &self.channels {
            for kind in WorkerKind::ALL {
                rows.push(json!({
                    "channel_id": channel.id,
                    "channel_name": channel.name,
                    "kind": kind.as_str(),
                    "running": channel.workers.is_running(kind),
                }));
            }
        }
        let active: usize = self
            .channels
            .iter()
            .map(|channel| channel.workers.active_count())
            .sum();
        let total = rows.len();
        json!({
            "workers": rows,
            "active": active,
            "total": total,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legal(from: ChannelState, to: ChannelState) -> bool {
        use ChannelState::*;
        matches!(
            (from, to),
            (Waiting, Queued | Failed)
                | (Queued, Recording | Failed)
                | (Recording, Pending | Failed)
                | (Pending, Complete | Failed)
        )
    }

    #[test]
    fn state_strings_parsing_and_terminal_flags() {
        assert_eq!(ChannelState::Waiting.as_str(), "Waiting");
        assert_eq!(ChannelState::Queued.as_str(), "Queued");
        assert_eq!(ChannelState::Recording.as_str(), "Recording");
        assert_eq!(ChannelState::Pending.as_str(), "Pending");
        assert_eq!(ChannelState::Complete.as_str(), "Complete");
        assert_eq!(ChannelState::Failed.as_str(), "Failed");
        assert_eq!(ChannelState::Recording.to_string(), "Recording");

        for state in ChannelState::ALL {
            assert_eq!(ChannelState::parse(state.as_str()), Some(state));
            assert_eq!(
                ChannelState::parse(&state.as_str().to_ascii_lowercase()),
                Some(state)
            );
        }
        assert_eq!(
            ChannelState::parse("  complete "),
            Some(ChannelState::Complete)
        );
        assert_eq!(ChannelState::parse("bogus"), None);
        assert_eq!(ChannelState::parse(""), None);

        assert!(ChannelState::Complete.is_terminal());
        assert!(ChannelState::Failed.is_terminal());
        for state in [
            ChannelState::Waiting,
            ChannelState::Queued,
            ChannelState::Recording,
            ChannelState::Pending,
        ] {
            assert!(!state.is_terminal());
        }
        assert!(ChannelState::Complete.allowed_transitions().is_empty());
        assert!(ChannelState::Failed.allowed_transitions().is_empty());
    }

    #[test]
    fn transition_matrix_matches_documented_legal_transitions() {
        for from in ChannelState::ALL {
            for to in ChannelState::ALL {
                let expected = legal(from, to);
                assert_eq!(
                    from.can_transition_to(to),
                    expected,
                    "can_transition_to {from} -> {to}"
                );
                assert_eq!(
                    from.allowed_transitions().contains(&to),
                    expected,
                    "allowed_transitions {from} -> {to}"
                );

                let mut state = from;
                let result = state.transition(to);
                if expected {
                    assert!(result.is_ok(), "{from} -> {to} should succeed");
                    assert_eq!(state, to);
                } else {
                    assert_eq!(
                        result,
                        Err(ChannelError::IllegalTransition { from, to }),
                        "{from} -> {to} should be rejected"
                    );
                    assert_eq!(state, from, "failed transition must not change state");
                }
            }
        }
    }

    #[test]
    fn worker_spawn_and_exit_flags() {
        let mut workers = Workers::none();
        assert_eq!(workers.active_count(), 0);
        assert!(!workers.any());
        assert!(!workers.all());
        for kind in WorkerKind::ALL {
            assert!(!workers.is_running(kind));
        }

        assert_eq!(WorkerKind::Program.as_str(), "program");
        assert_eq!(WorkerKind::Encode.as_str(), "encode");
        assert_eq!(WorkerKind::Preview.as_str(), "preview");

        workers.spawn(WorkerKind::Program);
        assert!(workers.program);
        assert_eq!(workers.active_count(), 1);
        assert!(workers.any());
        assert!(!workers.all());

        workers.spawn(WorkerKind::Encode);
        workers.spawn(WorkerKind::Preview);
        assert_eq!(
            workers,
            Workers {
                program: true,
                encode: true,
                preview: true
            }
        );
        assert!(workers.all());
        assert_eq!(workers.active_count(), 3);
        for kind in WorkerKind::ALL {
            assert!(workers.is_running(kind));
        }

        workers.exit(WorkerKind::Program);
        assert!(!workers.program);
        assert!(workers.encode && workers.preview);
        assert_eq!(workers.active_count(), 2);
        assert!(workers.any());
        assert!(!workers.all());

        workers.exit(WorkerKind::Encode);
        assert_eq!(workers.active_count(), 1);
        assert!(workers.preview);

        workers.exit(WorkerKind::Preview);
        assert_eq!(workers, Workers::none());
        assert_eq!(workers.active_count(), 0);
        assert!(!workers.any());

        // Spawns are idempotent boolean flags; exit_all clears everything.
        workers.spawn(WorkerKind::Program);
        workers.spawn(WorkerKind::Program);
        assert_eq!(workers.active_count(), 1);
        workers.spawn(WorkerKind::Encode);
        workers.spawn(WorkerKind::Preview);
        workers.exit_all();
        assert_eq!(workers, Workers::none());
    }

    #[test]
    fn channel_lifecycle_spawns_and_exits_workers() {
        let mut channel = Channel::new(1, "Studio A", "sdi://1");
        assert_eq!(channel.id, 1);
        assert_eq!(channel.name, "Studio A");
        assert_eq!(channel.source, "sdi://1");
        assert_eq!(channel.state, ChannelState::Waiting);
        assert_eq!(channel.workers, Workers::none());

        // Illegal actions in Waiting do not change state or workers.
        assert_eq!(
            channel.stop(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Waiting,
                to: ChannelState::Pending
            })
        );
        assert_eq!(
            channel.complete(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Waiting,
                to: ChannelState::Complete
            })
        );
        assert_eq!(channel.state, ChannelState::Waiting);
        assert_eq!(channel.workers, Workers::none());

        // start: Waiting -> Queued (spawn workers) -> Recording.
        channel.start().unwrap();
        assert_eq!(channel.state, ChannelState::Recording);
        assert_eq!(
            channel.workers,
            Workers {
                program: true,
                encode: true,
                preview: true
            }
        );
        assert!(channel.workers.all());

        // Double start / direct complete from Recording are rejected.
        assert_eq!(
            channel.start(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Recording,
                to: ChannelState::Queued
            })
        );
        assert_eq!(
            channel.complete(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Recording,
                to: ChannelState::Complete
            })
        );
        assert_eq!(channel.state, ChannelState::Recording);
        assert!(channel.workers.all());

        // stop: Recording -> Pending; program and preview exit, encode drains.
        channel.stop().unwrap();
        assert_eq!(channel.state, ChannelState::Pending);
        assert_eq!(
            channel.workers,
            Workers {
                program: false,
                encode: true,
                preview: false
            }
        );
        assert_eq!(
            channel.stop(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Pending,
                to: ChannelState::Pending
            })
        );
        assert_eq!(channel.state, ChannelState::Pending);
        assert_eq!(channel.workers.active_count(), 1);

        // complete: Pending -> Complete; encode exits, no workers remain.
        channel.complete().unwrap();
        assert_eq!(channel.state, ChannelState::Complete);
        assert_eq!(channel.workers, Workers::none());
        assert!(channel.state.is_terminal());

        // Terminal channel rejects everything.
        assert_eq!(
            channel.start(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Complete,
                to: ChannelState::Queued
            })
        );
        assert_eq!(
            channel.stop(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Complete,
                to: ChannelState::Pending
            })
        );
        assert_eq!(
            channel.complete(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Complete,
                to: ChannelState::Complete
            })
        );
        assert_eq!(
            channel.fail(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Complete,
                to: ChannelState::Failed
            })
        );
        assert_eq!(channel.state, ChannelState::Complete);
        assert_eq!(channel.workers, Workers::none());
    }

    #[test]
    fn fail_exits_all_workers_and_is_terminal() {
        // Failing a Recording channel exits every worker.
        let mut channel = Channel::new(1, "Studio A", "sdi://1");
        channel.start().unwrap();
        assert!(channel.workers.all());
        channel.fail().unwrap();
        assert_eq!(channel.state, ChannelState::Failed);
        assert_eq!(channel.workers, Workers::none());
        assert_eq!(
            channel.fail(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Failed,
                to: ChannelState::Failed
            })
        );
        assert_eq!(
            channel.start(),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Failed,
                to: ChannelState::Queued
            })
        );

        // Failing while Pending also clears the draining encode worker.
        let mut pending = Channel::new(2, "Studio B", "sdi://2");
        pending.start().unwrap();
        pending.stop().unwrap();
        assert!(pending.workers.encode);
        pending.fail().unwrap();
        assert_eq!(pending.state, ChannelState::Failed);
        assert_eq!(pending.workers, Workers::none());

        // Waiting -> Failed is legal and keeps workers idle.
        let mut waiting = Channel::new(3, "Studio C", "sdi://3");
        waiting.fail().unwrap();
        assert_eq!(waiting.state, ChannelState::Failed);
        assert_eq!(waiting.workers, Workers::none());

        // The transient Queued state may fail too.
        let mut state = ChannelState::Queued;
        state.transition(ChannelState::Failed).unwrap();
        assert_eq!(state, ChannelState::Failed);
    }

    #[test]
    fn channel_json_shape() {
        let mut channel = Channel::new(7, "Studio A", "sdi://1");
        let value = channel.to_json();
        assert_eq!(value["id"], 7);
        assert_eq!(value["name"], "Studio A");
        assert_eq!(value["source"], "sdi://1");
        assert_eq!(value["state"], "Waiting");
        assert_eq!(value["workers"]["program"], false);
        assert_eq!(value["workers"]["encode"], false);
        assert_eq!(value["workers"]["preview"], false);

        channel.start().unwrap();
        let value = channel.to_json();
        assert_eq!(value["state"], "Recording");
        assert_eq!(value["workers"]["program"], true);
        assert_eq!(value["workers"]["encode"], true);
        assert_eq!(value["workers"]["preview"], true);
    }

    #[test]
    fn manager_create_list_and_lifecycle() {
        let mut manager = ChannelManager::new();
        assert!(manager.list().is_empty());
        assert_eq!(manager.start(1), Err(ChannelError::NotFound(1)));
        assert_eq!(manager.stop(1), Err(ChannelError::NotFound(1)));
        assert_eq!(manager.complete(1), Err(ChannelError::NotFound(1)));
        assert_eq!(manager.fail(1), Err(ChannelError::NotFound(1)));

        assert!(matches!(
            manager.create("  ", "sdi://1"),
            Err(ChannelError::InvalidInput(_))
        ));
        assert!(matches!(
            manager.create("Studio A", "\t"),
            Err(ChannelError::InvalidInput(_))
        ));
        assert!(manager.list().is_empty());

        let id1 = manager.create(" Studio A ", " sdi://1 ").unwrap();
        let id2 = manager
            .create("Studio B", "rtmp://example.test/live")
            .unwrap();
        assert_eq!((id1, id2), (1, 2));

        let list = manager.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Studio A");
        assert_eq!(list[0].source, "sdi://1");
        assert_eq!(list[0].state, ChannelState::Waiting);
        assert_eq!(list[1].id, 2);
        assert_eq!(list[1].state, ChannelState::Waiting);
        assert!(manager.get(99).is_none());

        // Operations on channel 1 do not affect channel 2.
        manager.start(id1).unwrap();
        assert_eq!(manager.get(id1).unwrap().state, ChannelState::Recording);
        assert!(manager.get(id1).unwrap().workers.all());
        assert_eq!(manager.get(id2).unwrap().state, ChannelState::Waiting);
        assert_eq!(manager.get(id2).unwrap().workers, Workers::none());

        manager.stop(id1).unwrap();
        assert_eq!(manager.get(id1).unwrap().state, ChannelState::Pending);
        assert_eq!(
            manager.get(id1).unwrap().workers,
            Workers {
                program: false,
                encode: true,
                preview: false
            }
        );
        manager.complete(id1).unwrap();
        assert_eq!(manager.get(id1).unwrap().state, ChannelState::Complete);
        assert_eq!(manager.get(id1).unwrap().workers, Workers::none());

        // Illegal manager operation leaves the channel untouched.
        assert_eq!(
            manager.stop(id2),
            Err(ChannelError::IllegalTransition {
                from: ChannelState::Waiting,
                to: ChannelState::Pending
            })
        );
        assert_eq!(manager.get(id2).unwrap().state, ChannelState::Waiting);
        assert_eq!(manager.start(999), Err(ChannelError::NotFound(999)));
    }

    #[test]
    fn workers_json_reports_three_rows_per_channel() {
        let mut manager = ChannelManager::new();
        let empty = manager.workers_json();
        assert_eq!(empty["workers"].as_array().unwrap().len(), 0);
        assert_eq!(empty["active"], 0);
        assert_eq!(empty["total"], 0);

        let id1 = manager.create("Studio A", "sdi://1").unwrap();
        let id2 = manager.create("Studio B", "sdi://2").unwrap();
        manager.start(id1).unwrap();

        let value = manager.workers_json();
        let rows = value["workers"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        assert_eq!(value["active"], 3);
        assert_eq!(value["total"], 6);

        assert_eq!(rows[0]["channel_id"], 1);
        assert_eq!(rows[0]["channel_name"], "Studio A");
        assert_eq!(rows[0]["kind"], "program");
        assert_eq!(rows[0]["running"], true);
        assert_eq!(rows[1]["kind"], "encode");
        assert_eq!(rows[1]["running"], true);
        assert_eq!(rows[2]["kind"], "preview");
        assert_eq!(rows[2]["running"], true);
        assert_eq!(rows[3]["channel_id"], 2);
        assert_eq!(rows[3]["channel_name"], "Studio B");
        assert_eq!(rows[3]["kind"], "program");
        assert_eq!(rows[3]["running"], false);
        assert_eq!(rows[4]["kind"], "encode");
        assert_eq!(rows[4]["running"], false);
        assert_eq!(rows[5]["kind"], "preview");
        assert_eq!(rows[5]["running"], false);

        manager.stop(id1).unwrap();
        let value = manager.workers_json();
        let rows = value["workers"].as_array().unwrap();
        assert_eq!(value["active"], 1);
        assert_eq!(value["total"], 6);
        assert_eq!(rows[0]["running"], false);
        assert_eq!(rows[1]["running"], true);
        assert_eq!(rows[2]["running"], false);
        assert_eq!(rows[3]["running"], false);
        assert_eq!(rows[4]["running"], false);
        assert_eq!(rows[5]["running"], false);

        // Starting channel 2 adds three more running workers.
        manager.start(id2).unwrap();
        let value = manager.workers_json();
        assert_eq!(value["active"], 4);
        assert_eq!(value["total"], 6);
    }
}
