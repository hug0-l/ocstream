//! OpenCapture Stream — clean-room live streaming channel service.
//!
//! This crate is the standalone product library for OpenCapture suite bundle id
//! `stream`. It provides:
//!
//! - product, service, install and specification identity ([`identity`]);
//! - the channel/worker state machine, real worker child-process management
//!   and in-memory manager ([`channel`], [`worker`]);
//! - the output package model, store and materialization ([`packages`]);
//! - S3-compatible push/deploy output configuration validation ([`outputs`]),
//!   SigV4 signing ([`sigv4`]) and the HTTP push state machine/client ([`s3push`]);
//! - SNMP agent configuration and a configurable placeholder OID map ([`snmp`]);
//! - a std-only HTTP/1.1 JSON server and routing table ([`http`]) plus the
//!   WebSocket command protocol ([`protocol`], [`ws`]);
//! - the embedded Web GUI assets ([`ui`]).

pub mod channel;
pub mod cred_store;
pub mod etcd_v3;
pub mod gzip;
pub mod http;
pub mod identity;
pub mod live_domain;
pub mod live_segmenter;
#[cfg(windows)]
pub mod named_pipe;
pub mod outputs;
pub mod packages;
pub mod preview;
pub mod protocol;
pub mod push_policy;
pub mod rtmp;
pub mod s3push;
pub mod sigv4;
pub mod snmp;
pub mod store;
pub mod ui;
pub mod worker;
pub mod ws;
pub mod ws_commands;

pub use channel::{
    Channel, ChannelDetails, ChannelError, ChannelManager, ChannelState, WorkerKind, Workers,
};
pub use http::{route, route_http, serve, AppState, HttpResponse, ResponseBody};
pub use identity::{ProductInfo, PRODUCT_INFO};
pub use outputs::{OutputConfigError, OutputMode, S3OutputConfig, DEFAULT_REGION};
pub use packages::{Package, PackageError, PackageStore, PackageType, PackageUpdate};
pub use snmp::{OidMap, SnmpAgentConfig, SnmpConfigError};
pub use store::{
    AssetInfo, Program, ProgramStore, ScheduledChannel, Source, SourceStore, StoreError,
};
