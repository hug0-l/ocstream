//! OpenCapture Stream — clean-room live streaming channel service.
//!
//! This crate is the standalone product library for OpenCapture suite bundle id
//! `stream`. It provides:
//!
//! - product, service, install and specification identity ([`identity`]);
//! - the channel/worker state machine, real worker child-process management
//!   and in-memory manager ([`channel`], [`worker`]);
//! - the output package model, store and materialization ([`packages`]);
//! - the encoder/stream model, presets and validation ([`encoders`]);
//! - S3-compatible push/deploy output configuration validation ([`outputs`]),
//!   SigV4 signing ([`sigv4`]) and the HTTP push state machine/client ([`s3push`]);
//! - SNMP agent configuration, a configurable placeholder OID map ([`snmp`])
//!   and a real SNMPv2c UDP agent ([`snmp_agent`]);
//! - per-channel ffmpeg HLS live media pipelines ([`media_pipeline`]) and the
//!   preview fMP4 replay/polling helpers ([`preview`]);
//! - the user store, PBKDF2 password hashing and REST token auth rules
//!   ([`users`]);
//! - the push queue scheduler wiring [`push_policy`] and gzip manifests into
//!   directory drains ([`push_daemon`]);
//! - a std-only HTTP/1.1 JSON server and routing table ([`http`]) plus the
//!   WebSocket command protocol ([`protocol`], [`ws`]);
//! - the embedded Web GUI assets ([`ui`]).

pub mod captions;
pub mod channel;
pub mod cred_store;
pub mod encoders;
pub mod etcd_v3;
pub mod gzip;
pub mod http;
pub mod hwaccel;
pub mod identity;
pub mod live_domain;
pub mod live_publish;
pub mod live_segmenter;
pub mod media_pipeline;
#[cfg(windows)]
pub mod named_pipe;
pub mod outputs;
pub mod packages;
pub mod preview;
pub mod protocol;
pub mod qr;
pub mod push_daemon;
pub mod push_policy;
pub mod rtmp;
pub mod s3push;
pub mod sigv4;
pub mod snmp;
pub mod snmp_agent;
pub mod store;
pub mod ui;
pub mod users;
pub mod webhooks;
pub mod worker;
pub mod ws;
pub mod ws_commands;

pub use channel::{
    Channel, ChannelDetails, ChannelError, ChannelManager, ChannelState, WorkerKind, Workers,
};
pub use encoders::{Encoder, EncoderError, EncoderStore, EncoderStream};
pub use http::{route, route_http, serve, AppState, HttpResponse, ResponseBody};
pub use identity::{ProductInfo, PRODUCT_INFO};
pub use outputs::{OutputConfigError, OutputMode, S3OutputConfig, DEFAULT_REGION};
pub use packages::{Package, PackageError, PackageStore, PackageType, PackageUpdate};
pub use snmp::{OidMap, SnmpAgentConfig, SnmpConfigError};
pub use snmp_agent::AgentRuntime;
pub use store::{
    AssetInfo, Program, ProgramStore, ScheduledChannel, Source, SourceStore, StoreError,
};
pub use users::{
    AuthSettings, Session, SessionLookup, SessionStore, TokenAuth, User, UserError, UserStore,
    UNAUTHORIZED_BODY,
};
