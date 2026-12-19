//! OpenCapture Stream — clean-room live streaming channel service.
//!
//! This crate is the standalone product library for OpenCapture suite bundle id
//! `stream`. It currently provides:
//!
//! - product, service, install and specification identity ([`identity`]);
//! - the channel/worker state machine and in-memory manager ([`channel`]);
//! - S3-compatible push/deploy output configuration validation ([`outputs`]);
//! - SNMP agent configuration and a configurable placeholder OID map ([`snmp`]);
//! - a std-only HTTP/1.1 JSON server and routing table ([`http`]);
//! - the embedded Web GUI assets ([`ui`]).

pub mod channel;
pub mod http;
pub mod identity;
pub mod outputs;
pub mod protocol;
pub mod s3push;
pub mod snmp;
pub mod store;
pub mod ui;
pub mod ws;

pub use channel::{
    Channel, ChannelDetails, ChannelError, ChannelManager, ChannelState, WorkerKind, Workers,
};
pub use http::{route, route_http, serve, AppState, HttpResponse, ResponseBody};
pub use identity::{ProductInfo, PRODUCT_INFO};
pub use outputs::{OutputConfigError, OutputMode, S3OutputConfig};
pub use snmp::{OidMap, SnmpAgentConfig, SnmpConfigError};
pub use store::{
    AssetInfo, Program, ProgramStore, ScheduledChannel, Source, SourceStore, StoreError,
};
