//! Minimal own SNMPv2c agent over UDP (std-only BER + socket loops).
//!
//! * Decodes GetRequest (0xA0) / GetNextRequest (0xA1), matches the configured
//!   community, and answers with a Response (0xA2).
//! * Objects come from the deployment's configured [`OidMap`] (object name ->
//!   base OID beneath the configured enterprise base). Every configured object
//!   is exposed as a scalar instance `<oid>.0` with an OCTET STRING value; GET
//!   accepts both the base OID and the `.0` instance suffix, GETNEXT walks the
//!   scalar instances in numeric OID order and reports `endOfMibView` past the
//!   last one.
//! * Values without an explicit override are derived from live AppState
//!   (product name/version, service state, channel count and channel state).
//! * The UDP serve loop runs on a background thread tracked by
//!   [`AgentRuntime`] and can be started/stopped through the HTTP API; the
//!   `serve` loop starts it automatically when `snmp.enabled` is true.

use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};

use crate::identity;
use crate::snmp::{OidMap, SnmpAgentConfig};

pub const SNMP_VERSION_2C: i64 = 1;
pub const TAG_INTEGER: u8 = 0x02;
pub const TAG_OCTET_STRING: u8 = 0x04;
pub const TAG_NULL: u8 = 0x05;
pub const TAG_OID: u8 = 0x06;
pub const TAG_SEQUENCE: u8 = 0x30;
pub const TAG_IPADDRESS: u8 = 0x40;
pub const TAG_COUNTER32: u8 = 0x41;
pub const TAG_GAUGE32: u8 = 0x42;
pub const TAG_TIMETICKS: u8 = 0x43;
pub const TAG_NO_SUCH_OBJECT: u8 = 0x80;
pub const TAG_NO_SUCH_INSTANCE: u8 = 0x81;
pub const TAG_END_OF_MIB_VIEW: u8 = 0x82;
pub const PDU_GET_REQUEST: u8 = 0xA0;
pub const PDU_GET_NEXT_REQUEST: u8 = 0xA1;
pub const PDU_RESPONSE: u8 = 0xA2;

/// Socket read timeout of the agent loop so it notices stop requests quickly.
pub const AGENT_READ_TIMEOUT: Duration = Duration::from_millis(150);

/* ------------------------------------------------------------------------- */
/* BER encoding / decoding                                                   */
/* ------------------------------------------------------------------------- */

pub fn encode_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        return vec![len as u8];
    }
    let mut bytes = Vec::new();
    let mut n = len;
    while n > 0 {
        bytes.push((n & 0xFF) as u8);
        n >>= 8;
    }
    bytes.reverse();
    let mut out = Vec::with_capacity(1 + bytes.len());
    out.push(0x80 | bytes.len() as u8);
    out.extend(bytes);
    out
}

pub fn encode_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + content.len());
    out.push(tag);
    out.extend(encode_length(content.len()));
    out.extend_from_slice(content);
    out
}

/// Parse one TLV; returns `(tag, content, rest)`.
pub fn parse_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), String> {
    if input.len() < 2 {
        return Err("truncated TLV".into());
    }
    let tag = input[0];
    let first = input[1];
    let (len, header) = if first & 0x80 == 0 {
        (first as usize, 2usize)
    } else {
        let n = (first & 0x7F) as usize;
        if n == 0 {
            return Err("indefinite length is not supported".into());
        }
        if n > 4 || input.len() < 2 + n {
            return Err("truncated length".into());
        }
        let mut len = 0usize;
        for &b in &input[2..2 + n] {
            len = (len << 8) | b as usize;
        }
        (len, 2 + n)
    };
    if input.len() < header + len {
        return Err("truncated content".into());
    }
    Ok((tag, &input[header..header + len], &input[header + len..]))
}

pub fn encode_integer(value: i64) -> Vec<u8> {
    let mut bytes = value.to_be_bytes().to_vec();
    while bytes.len() > 1 {
        let first = bytes[0];
        let second = bytes[1];
        if (first == 0x00 && second & 0x80 == 0) || (first == 0xFF && second & 0x80 != 0) {
            bytes.remove(0);
        } else {
            break;
        }
    }
    encode_tlv(TAG_INTEGER, &bytes)
}

pub fn decode_integer(content: &[u8]) -> Result<i64, String> {
    if content.is_empty() || content.len() > 8 {
        return Err("INTEGER content must be 1..=8 bytes".into());
    }
    let mut value: i64 = if content[0] & 0x80 != 0 { -1 } else { 0 };
    for &b in content {
        value = (value << 8) | b as i64;
    }
    Ok(value)
}

/// Minimal big-endian unsigned value with a leading 0x00 when the high bit is set.
pub fn encode_unsigned_bytes(value: u64) -> Vec<u8> {
    let mut bytes = value.to_be_bytes().to_vec();
    while bytes.len() > 1 && bytes[0] == 0 {
        bytes.remove(0);
    }
    if bytes[0] & 0x80 != 0 {
        bytes.insert(0, 0);
    }
    bytes
}

pub fn encode_unsigned(tag: u8, value: u64) -> Vec<u8> {
    encode_tlv(tag, &encode_unsigned_bytes(value))
}

pub fn decode_unsigned(content: &[u8]) -> Result<u64, String> {
    if content.is_empty() || content.len() > 9 {
        return Err("unsigned INTEGER content must be 1..=9 bytes".into());
    }
    if content[0] & 0x80 != 0 {
        return Err("unsigned value is negative".into());
    }
    let mut value: u64 = 0;
    for &b in content {
        value = value
            .checked_shl(8)
            .ok_or_else(|| "unsigned value overflow".to_string())?
            | b as u64;
    }
    Ok(value)
}

pub fn encode_octet_string(bytes: &[u8]) -> Vec<u8> {
    encode_tlv(TAG_OCTET_STRING, bytes)
}

pub fn encode_null() -> Vec<u8> {
    encode_tlv(TAG_NULL, &[])
}

/// Parse dotted-decimal OID text into numeric arcs.
pub fn parse_oid(oid: &str) -> Result<Vec<u64>, String> {
    let s = oid.trim().trim_matches('.');
    if s.is_empty() {
        return Err("empty OID".into());
    }
    let mut arcs = Vec::new();
    for part in s.split('.') {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("invalid OID '{oid}'"));
        }
        let v: u64 = part
            .parse()
            .map_err(|_| format!("invalid OID arc in '{oid}'"))?;
        arcs.push(v);
    }
    if arcs.len() < 2 {
        return Err(format!("OID '{oid}' must have at least two arcs"));
    }
    if arcs[0] > 2 {
        return Err(format!("OID '{oid}' first arc must be 0..=2"));
    }
    if arcs[0] < 2 && arcs[1] >= 40 {
        return Err(format!("OID '{oid}' second arc must be < 40"));
    }
    Ok(arcs)
}

pub fn format_oid(arcs: &[u64]) -> String {
    arcs.iter()
        .map(|a| a.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn encode_subid(mut v: u64, out: &mut Vec<u8>) {
    let mut tmp = vec![(v & 0x7F) as u8];
    v >>= 7;
    while v > 0 {
        tmp.push(((v & 0x7F) as u8) | 0x80);
        v >>= 7;
    }
    tmp.reverse();
    out.extend(tmp);
}

/// Encode an OID TLV (`0x06`).
pub fn encode_oid(oid: &str) -> Result<Vec<u8>, String> {
    let arcs = parse_oid(oid)?;
    let mut content = Vec::new();
    encode_subid(arcs[0] * 40 + arcs[1], &mut content);
    for &a in &arcs[2..] {
        encode_subid(a, &mut content);
    }
    Ok(encode_tlv(TAG_OID, &content))
}

/// Decode OID content bytes (without TLV header) into dotted-decimal text.
pub fn decode_oid_bytes(content: &[u8]) -> Result<String, String> {
    if content.is_empty() {
        return Err("empty OID content".into());
    }
    let mut vals = Vec::new();
    let mut cur: u64 = 0;
    let mut in_progress = false;
    for &b in content {
        cur = cur
            .checked_shl(7)
            .ok_or_else(|| "OID arc overflow".to_string())?
            | (b & 0x7F) as u64;
        if b & 0x80 != 0 {
            in_progress = true;
        } else {
            vals.push(cur);
            cur = 0;
            in_progress = false;
        }
    }
    if in_progress {
        return Err("truncated OID subidentifier".into());
    }
    if vals.is_empty() {
        return Err("empty OID".into());
    }
    let first = vals[0];
    let (a, b) = if first < 40 {
        (0, first)
    } else if first < 80 {
        (1, first - 40)
    } else {
        (2, first - 80)
    };
    let mut arcs = vec![a, b];
    arcs.extend_from_slice(&vals[1..]);
    Ok(format_oid(&arcs))
}

/* ------------------------------------------------------------------------- */
/* Message model                                                             */
/* ------------------------------------------------------------------------- */

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VarBindValue {
    Null,
    Integer(i64),
    OctetString(Vec<u8>),
    Oid(String),
    TimeTicks(u64),
    Counter32(u64),
    Gauge32(u64),
    IpAddress(Vec<u8>),
    NoSuchObject,
    NoSuchInstance,
    EndOfMibView,
    Unknown(u8, Vec<u8>),
}

impl VarBindValue {
    pub fn as_text(&self) -> Option<String> {
        match self {
            VarBindValue::OctetString(b) => Some(String::from_utf8_lossy(b).to_string()),
            VarBindValue::Oid(o) => Some(o.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VarBind {
    pub oid: String,
    pub value: VarBindValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnmpMessage {
    pub version: i64,
    pub community: String,
    pub pdu_tag: u8,
    pub request_id: i64,
    pub error_status: i64,
    pub error_index: i64,
    pub varbinds: Vec<VarBind>,
}

fn decode_value(tag: u8, content: &[u8]) -> Result<VarBindValue, String> {
    Ok(match tag {
        TAG_NULL => VarBindValue::Null,
        TAG_INTEGER => VarBindValue::Integer(decode_integer(content)?),
        TAG_OCTET_STRING => VarBindValue::OctetString(content.to_vec()),
        TAG_OID => VarBindValue::Oid(decode_oid_bytes(content)?),
        TAG_TIMETICKS => VarBindValue::TimeTicks(decode_unsigned(content)?),
        TAG_COUNTER32 => VarBindValue::Counter32(decode_unsigned(content)?),
        TAG_GAUGE32 => VarBindValue::Gauge32(decode_unsigned(content)?),
        TAG_IPADDRESS => VarBindValue::IpAddress(content.to_vec()),
        TAG_NO_SUCH_OBJECT => VarBindValue::NoSuchObject,
        TAG_NO_SUCH_INSTANCE => VarBindValue::NoSuchInstance,
        TAG_END_OF_MIB_VIEW => VarBindValue::EndOfMibView,
        other => VarBindValue::Unknown(other, content.to_vec()),
    })
}

/// Decode a complete SNMPv2c message (GetRequest / GetNextRequest / Response).
pub fn parse_message(packet: &[u8]) -> Result<SnmpMessage, String> {
    let (tag, content, rest) = parse_tlv(packet)?;
    if tag != TAG_SEQUENCE {
        return Err("SNMP message must be a SEQUENCE".into());
    }
    if !rest.is_empty() {
        return Err("trailing bytes after SNMP message".into());
    }
    let (t, v, r) = parse_tlv(content)?;
    if t != TAG_INTEGER {
        return Err("version must be INTEGER".into());
    }
    let version = decode_integer(v)?;
    let (t, c, r) = parse_tlv(r)?;
    if t != TAG_OCTET_STRING {
        return Err("community must be OCTET STRING".into());
    }
    let community = String::from_utf8_lossy(c).to_string();
    let (pdu_tag, pdu, r) = parse_tlv(r)?;
    if !r.is_empty() {
        return Err("trailing bytes after PDU".into());
    }
    if !matches!(
        pdu_tag,
        PDU_GET_REQUEST | PDU_GET_NEXT_REQUEST | PDU_RESPONSE
    ) {
        return Err(format!("unsupported PDU tag 0x{pdu_tag:02X}"));
    }
    let (t, v, r) = parse_tlv(pdu)?;
    if t != TAG_INTEGER {
        return Err("request-id must be INTEGER".into());
    }
    let request_id = decode_integer(v)?;
    let (t, v, r) = parse_tlv(r)?;
    if t != TAG_INTEGER {
        return Err("error-status must be INTEGER".into());
    }
    let error_status = decode_integer(v)?;
    let (t, v, r) = parse_tlv(r)?;
    if t != TAG_INTEGER {
        return Err("error-index must be INTEGER".into());
    }
    let error_index = decode_integer(v)?;
    let (t, vbl, r) = parse_tlv(r)?;
    if t != TAG_SEQUENCE {
        return Err("varbind list must be SEQUENCE".into());
    }
    if !r.is_empty() {
        return Err("trailing bytes after varbind list".into());
    }
    let mut varbinds = Vec::new();
    let mut rest = vbl;
    while !rest.is_empty() {
        let (t, vb, r) = parse_tlv(rest)?;
        if t != TAG_SEQUENCE {
            return Err("varbind must be SEQUENCE".into());
        }
        let (t, oid_b, r2) = parse_tlv(vb)?;
        if t != TAG_OID {
            return Err("varbind name must be OID".into());
        }
        let oid = decode_oid_bytes(oid_b)?;
        let (vt, vv, r3) = parse_tlv(r2)?;
        if !r3.is_empty() {
            return Err("trailing bytes in varbind".into());
        }
        varbinds.push(VarBind {
            oid,
            value: decode_value(vt, vv)?,
        });
        rest = r;
    }
    Ok(SnmpMessage {
        version,
        community,
        pdu_tag,
        request_id,
        error_status,
        error_index,
        varbinds,
    })
}

/// Encode one varbind SEQUENCE from an OID and an already-encoded value TLV.
pub fn encode_varbind_raw(oid: &str, encoded_value: &[u8]) -> Result<Vec<u8>, String> {
    let oid_tlv = encode_oid(oid)?;
    let mut content = Vec::with_capacity(oid_tlv.len() + encoded_value.len());
    content.extend_from_slice(&oid_tlv);
    content.extend_from_slice(encoded_value);
    Ok(encode_tlv(TAG_SEQUENCE, &content))
}

pub fn encode_pdu(
    pdu_tag: u8,
    request_id: i64,
    error_status: i64,
    error_index: i64,
    varbinds: &[Vec<u8>],
) -> Vec<u8> {
    let vbl = encode_tlv(TAG_SEQUENCE, &varbinds.concat());
    let mut content = Vec::new();
    content.extend(encode_integer(request_id));
    content.extend(encode_integer(error_status));
    content.extend(encode_integer(error_index));
    content.extend(vbl);
    encode_tlv(pdu_tag, &content)
}

pub fn encode_message(community: &str, pdu: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(encode_integer(SNMP_VERSION_2C));
    body.extend(encode_octet_string(community.as_bytes()));
    body.extend_from_slice(pdu);
    encode_tlv(TAG_SEQUENCE, &body)
}

fn request_pdu(community: &str, request_id: i64, pdu_tag: u8, oids: &[&str]) -> Result<Vec<u8>, String> {
    let mut vbs = Vec::new();
    for oid in oids {
        vbs.push(encode_varbind_raw(oid, &encode_null())?);
    }
    let pdu = encode_pdu(pdu_tag, request_id, 0, 0, &vbs);
    Ok(encode_message(community, &pdu))
}

/// Build a GetRequest (0xA0) packet with NULL varbinds.
pub fn build_get_request(community: &str, request_id: i64, oids: &[&str]) -> Result<Vec<u8>, String> {
    request_pdu(community, request_id, PDU_GET_REQUEST, oids)
}

/// Build a GetNextRequest (0xA1) packet with NULL varbinds.
pub fn build_get_next_request(
    community: &str,
    request_id: i64,
    oids: &[&str],
) -> Result<Vec<u8>, String> {
    request_pdu(community, request_id, PDU_GET_NEXT_REQUEST, oids)
}

/// Re-encode a decoded varbind value as a BER TLV.
pub fn encode_value(value: &VarBindValue) -> Result<Vec<u8>, String> {
    Ok(match value {
        VarBindValue::Null => encode_null(),
        VarBindValue::Integer(v) => encode_integer(*v),
        VarBindValue::OctetString(b) => encode_octet_string(b),
        VarBindValue::Oid(o) => encode_oid(o)?,
        VarBindValue::TimeTicks(v) => encode_unsigned(TAG_TIMETICKS, *v),
        VarBindValue::Counter32(v) => encode_unsigned(TAG_COUNTER32, *v),
        VarBindValue::Gauge32(v) => encode_unsigned(TAG_GAUGE32, *v),
        VarBindValue::IpAddress(b) => encode_tlv(TAG_IPADDRESS, b),
        VarBindValue::NoSuchObject => encode_tlv(TAG_NO_SUCH_OBJECT, &[]),
        VarBindValue::NoSuchInstance => encode_tlv(TAG_NO_SUCH_INSTANCE, &[]),
        VarBindValue::EndOfMibView => encode_tlv(TAG_END_OF_MIB_VIEW, &[]),
        VarBindValue::Unknown(tag, b) => encode_tlv(*tag, b),
    })
}

/* ------------------------------------------------------------------------- */
/* Agent view: configured OID map + live state values                        */
/* ------------------------------------------------------------------------- */

/// Scalar instance OID for a configured base OID (`<base>.0`, unless the base
/// already ends in `.0`).
pub fn instance_oid(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('.');
    if trimmed.ends_with(".0") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.0")
    }
}

/// Readable view of the configured OID map. Each configured object name maps
/// to one scalar instance `instance_oid(base_oid)` carrying an OCTET STRING.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentView {
    pub enterprise_base: String,
    /// Object name -> configured base OID.
    pub objects: BTreeMap<String, String>,
    /// Object name -> current value text.
    pub values: BTreeMap<String, String>,
}

impl AgentView {
    /// Build an empty-valued view for `map`.
    pub fn from_oid_map(map: &OidMap) -> Self {
        let mut values = BTreeMap::new();
        for name in map.objects.keys() {
            values.insert(name.clone(), String::new());
        }
        Self {
            enterprise_base: map.enterprise_base.clone(),
            objects: map.objects.clone(),
            values,
        }
    }

    /// Build a view from `map` with values derived from live service state:
    /// `product_name`, `product_version`, `service_state`, `channel_count`,
    /// `channel_state` (first channel, or `Inactive`); other object names
    /// default to an empty string until [`Self::set`] overrides them.
    pub fn from_state(state: &crate::http::AppState, map: &OidMap) -> Self {
        let mut view = Self::from_oid_map(map);
        let channels = state.channels.list();
        let any_active = channels
            .iter()
            .any(|channel| !channel.state.is_terminal() && channel.state.as_str() != "Waiting");
        let first_state = channels
            .first()
            .map(|channel| channel.state.as_str().to_string())
            .unwrap_or_else(|| "Inactive".to_string());
        view.set("product_name", identity::PRODUCT_NAME);
        view.set("product_version", env!("CARGO_PKG_VERSION"));
        view.set("service_state", if any_active { "Active" } else { "Idle" });
        view.set("channel_count", channels.len().to_string());
        view.set("channel_state", first_state);
        view
    }

    /// Set the value of a configured object by name; returns false when the
    /// name is not present in the configured OID map.
    pub fn set(&mut self, name: &str, value: impl Into<String>) -> bool {
        if self.objects.contains_key(name) {
            self.values.insert(name.to_string(), value.into());
            true
        } else {
            false
        }
    }

    /// Sorted scalar table: `(instance OID arcs, instance OID, base OID, value)`.
    fn scalars(&self) -> Vec<(Vec<u64>, String, String, String)> {
        let mut out: Vec<(Vec<u64>, String, String, String)> = self
            .objects
            .iter()
            .filter_map(|(name, base)| {
                let inst = instance_oid(base);
                let arcs = parse_oid(&inst).ok()?;
                let value = self.values.get(name).cloned().unwrap_or_default();
                Some((arcs, inst, base.clone(), value))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Scalar instance OIDs in walk order.
    pub fn scalar_instance_oids(&self) -> Vec<String> {
        self.scalars().into_iter().map(|(_, inst, _, _)| inst).collect()
    }

    /// Value for a GET request OID: accepts the configured base OID or its
    /// `.0` scalar instance.
    pub fn value(&self, oid: &str) -> Option<&str> {
        for (name, base) in &self.objects {
            if base == oid || instance_oid(base) == oid {
                return self.values.get(name).map(String::as_str);
            }
        }
        None
    }

    pub fn scalars_json(&self) -> Value {
        let mut scalars = serde_json::Map::new();
        for (name, base) in &self.objects {
            let inst = instance_oid(base);
            let value = self.values.get(name).cloned().unwrap_or_default();
            scalars.insert(
                name.clone(),
                json!({ "oid": base, "instance": inst, "value": value }),
            );
        }
        Value::Object(scalars)
    }
}

/* ------------------------------------------------------------------------- */
/* Request processing                                                        */
/* ------------------------------------------------------------------------- */

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    Get(Vec<u8>),
    GetNext(Vec<u8>),
    BadCommunity,
    NotRequest,
    Malformed(String),
}

fn get_varbind(oid: &str, view: &AgentView) -> Result<Vec<u8>, String> {
    if let Some(value) = view.value(oid) {
        return encode_varbind_raw(oid, &encode_octet_string(value.as_bytes()));
    }
    // Known base OID asked with an unsupported instance suffix -> noSuchInstance;
    // completely unknown OID -> noSuchObject.
    let known = view.objects.values().any(|base| {
        oid == base.as_str() || oid.starts_with(&format!("{base}."))
    });
    let tag = if known {
        TAG_NO_SUCH_INSTANCE
    } else {
        TAG_NO_SUCH_OBJECT
    };
    encode_varbind_raw(oid, &encode_tlv(tag, &[]))
}

fn get_next_varbind(oid: &str, scalars: &[(Vec<u64>, String, String, String)]) -> Result<Vec<u8>, String> {
    let req_arcs = parse_oid(oid).unwrap_or_default();
    let next = scalars
        .iter()
        .find(|(arcs, _, _, _)| *arcs > req_arcs);
    match next {
        Some((_, inst, _, value)) => encode_varbind_raw(inst, &encode_octet_string(value.as_bytes())),
        None => encode_varbind_raw(oid, &encode_tlv(TAG_END_OF_MIB_VIEW, &[])),
    }
}

fn build_response(msg: &SnmpMessage, view: &AgentView, next: bool) -> Vec<u8> {
    let scalars = view.scalars();
    let mut varbinds = Vec::new();
    for vb in &msg.varbinds {
        let encoded = if next {
            get_next_varbind(&vb.oid, &scalars)
        } else {
            get_varbind(&vb.oid, view)
        };
        match encoded {
            Ok(bytes) => varbinds.push(bytes),
            Err(_) => {
                if let Ok(bytes) = encode_varbind_raw(&vb.oid, &encode_tlv(TAG_NO_SUCH_OBJECT, &[])) {
                    varbinds.push(bytes);
                }
            }
        }
    }
    let pdu = encode_pdu(PDU_RESPONSE, msg.request_id, 0, 0, &varbinds);
    encode_message(&msg.community, &pdu)
}

/// Process one received UDP datagram: decode, check version/community,
/// dispatch GET/GETNEXT and encode the Response. Anything else is ignored
/// with a reason.
pub fn process_packet(packet: &[u8], community: &str, view: &AgentView) -> RequestOutcome {
    let msg = match parse_message(packet) {
        Ok(msg) => msg,
        Err(err) => return RequestOutcome::Malformed(err),
    };
    if msg.version != SNMP_VERSION_2C {
        return RequestOutcome::Malformed(format!("unsupported SNMP version {}", msg.version));
    }
    if msg.community != community {
        return RequestOutcome::BadCommunity;
    }
    match msg.pdu_tag {
        PDU_GET_REQUEST => RequestOutcome::Get(build_response(&msg, view, false)),
        PDU_GET_NEXT_REQUEST => RequestOutcome::GetNext(build_response(&msg, view, true)),
        _ => RequestOutcome::NotRequest,
    }
}

/// Convenience wrapper returning the Response bytes for GET/GETNEXT requests.
pub fn handle_request(packet: &[u8], community: &str, view: &AgentView) -> Option<Vec<u8>> {
    match process_packet(packet, community, view) {
        RequestOutcome::Get(bytes) | RequestOutcome::GetNext(bytes) => Some(bytes),
        _ => None,
    }
}

/* ------------------------------------------------------------------------- */
/* Runtime: background UDP serve loop                                        */
/* ------------------------------------------------------------------------- */

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AgentStats {
    pub received: u64,
    pub requests: u64,
    pub get_requests: u64,
    pub getnext_requests: u64,
    pub responses: u64,
    pub dropped: u64,
    pub bad_community: u64,
    pub malformed: u64,
    pub last_peer: Option<String>,
    pub last_error: Option<String>,
}

impl AgentStats {
    pub fn to_json(&self) -> Value {
        json!({
            "received": self.received,
            "requests": self.requests,
            "get_requests": self.get_requests,
            "getnext_requests": self.getnext_requests,
            "responses": self.responses,
            "dropped": self.dropped,
            "bad_community": self.bad_community,
            "malformed": self.malformed,
            "last_peer": self.last_peer,
            "last_error": self.last_error,
        })
    }
}

/// Blocking UDP serve loop; stops when `stop` becomes true (socket read
/// timeout [`AGENT_READ_TIMEOUT`]).
pub fn serve_agent(
    socket: UdpSocket,
    community: String,
    view: Arc<Mutex<AgentView>>,
    stats: Arc<Mutex<AgentStats>>,
    stop: Arc<AtomicBool>,
) {
    let _ = socket.set_read_timeout(Some(AGENT_READ_TIMEOUT));
    let mut buf = [0u8; 65535];
    while !stop.load(Ordering::SeqCst) {
        match socket.recv_from(&mut buf) {
            Ok((n, peer)) => {
                let snapshot = match view.lock() {
                    Ok(v) => v.clone(),
                    Err(p) => p.into_inner().clone(),
                };
                let outcome = process_packet(&buf[..n], &community, &snapshot);
                let mut st = stats.lock().unwrap_or_else(|p| p.into_inner());
                st.received += 1;
                st.last_peer = Some(peer.to_string());
                match outcome {
                    RequestOutcome::Get(bytes) => {
                        let _ = socket.send_to(&bytes, peer);
                        st.requests += 1;
                        st.get_requests += 1;
                        st.responses += 1;
                    }
                    RequestOutcome::GetNext(bytes) => {
                        let _ = socket.send_to(&bytes, peer);
                        st.requests += 1;
                        st.getnext_requests += 1;
                        st.responses += 1;
                    }
                    RequestOutcome::BadCommunity => {
                        st.dropped += 1;
                        st.bad_community += 1;
                        st.last_error = Some("community mismatch".into());
                    }
                    RequestOutcome::NotRequest => {
                        st.dropped += 1;
                        st.last_error = Some("not a GetRequest/GetNextRequest".into());
                    }
                    RequestOutcome::Malformed(err) => {
                        st.dropped += 1;
                        st.malformed += 1;
                        st.last_error = Some(err);
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let mut st = stats.lock().unwrap_or_else(|p| p.into_inner());
                st.dropped += 1;
                st.last_error = Some(e.to_string());
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[derive(Debug)]
struct RuntimeInner {
    view: Arc<Mutex<AgentView>>,
    stats: Arc<Mutex<AgentStats>>,
    stop: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
    bound: Option<SocketAddr>,
    config: Option<SnmpAgentConfig>,
}

impl Default for RuntimeInner {
    fn default() -> Self {
        Self {
            view: Arc::new(Mutex::new(AgentView::default())),
            stats: Arc::new(Mutex::new(AgentStats::default())),
            stop: None,
            handle: None,
            bound: None,
            config: None,
        }
    }
}

/// Shared handle to the background SNMPv2c UDP agent. Clones (for example
/// `AppState` rollback snapshots) refer to the same running agent thread.
#[derive(Clone, Debug, Default)]
pub struct AgentRuntime {
    inner: Arc<Mutex<RuntimeInner>>,
}

impl AgentRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RuntimeInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn is_running(&self) -> bool {
        let inner = self.lock();
        inner
            .handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }

    pub fn bound(&self) -> Option<SocketAddr> {
        self.lock().bound
    }

    pub fn running_config(&self) -> Option<SnmpAgentConfig> {
        self.lock().config.clone()
    }

    /// Stop the background agent thread and wait for it to exit.
    pub fn stop(&self) {
        let (stop, handle) = {
            let mut inner = self.lock();
            let stop = inner.stop.take();
            let handle = inner.handle.take();
            inner.bound = None;
            inner.config = None;
            (stop, handle)
        };
        if let Some(stop) = stop {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    /// Start (or restart) the UDP agent using `config.bind` and
    /// `config.community`, serving `view`. Returns the bound socket address
    /// (useful with port 0 to discover the ephemeral port).
    pub fn start(&self, config: &SnmpAgentConfig, view: AgentView) -> Result<SocketAddr, String> {
        self.stop();
        config.validate().map_err(|err| err.to_string())?;
        let addr: SocketAddr = config
            .bind
            .trim()
            .parse()
            .map_err(|err| format!("invalid bind address '{}': {err}", config.bind))?;
        let socket = UdpSocket::bind(addr).map_err(|err| format!("cannot bind {addr}: {err}"))?;
        let local = socket
            .local_addr()
            .map_err(|err| format!("cannot read local address: {err}"))?;
        let view_cell = Arc::new(Mutex::new(view));
        let stats_cell = Arc::new(Mutex::new(AgentStats::default()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let community = config.community.clone();
        let loop_view = Arc::clone(&view_cell);
        let loop_stats = Arc::clone(&stats_cell);
        let loop_stop = Arc::clone(&stop_flag);
        let handle = std::thread::Builder::new()
            .name(format!("snmp-agent-{}", local.port()))
            .spawn(move || serve_agent(socket, community, loop_view, loop_stats, loop_stop))
            .map_err(|err| format!("cannot spawn agent thread: {err}"))?;
        let mut inner = self.lock();
        inner.view = view_cell;
        inner.stats = stats_cell;
        inner.stop = Some(stop_flag);
        inner.handle = Some(handle);
        inner.bound = Some(local);
        inner.config = Some(config.clone());
        Ok(local)
    }

    /// Replace the live view served by the running agent.
    pub fn update_view(&self, view: AgentView) {
        let cell = {
            let inner = self.lock();
            Arc::clone(&inner.view)
        };
        let mut guard = cell.lock().unwrap_or_else(|p| p.into_inner());
        *guard = view;
    }

    pub fn view_json(&self) -> Value {
        match self.lock().view.lock() {
            Ok(view) => view.scalars_json(),
            Err(p) => p.into_inner().scalars_json(),
        }
    }

    pub fn stats_json(&self) -> Value {
        match self.lock().stats.lock() {
            Ok(stats) => stats.to_json(),
            Err(p) => p.into_inner().to_json(),
        }
    }

    /// Full status document for `GET /api/snmp/agent`.
    pub fn status_json(&self, config: &SnmpAgentConfig, oids: &OidMap, validation_error: Option<&str>) -> Value {
        let inner = self.lock();
        let running = inner
            .handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished());
        let bound = if running {
            inner.bound.map(|addr| addr.to_string())
        } else {
            None
        };
        let stats = match inner.stats.lock() {
            Ok(stats) => stats.to_json(),
            Err(p) => p.into_inner().to_json(),
        };
        let scalars = match inner.view.lock() {
            Ok(view) => view.scalars_json(),
            Err(p) => p.into_inner().scalars_json(),
        };
        json!({
            "ok": true,
            "config": config.to_json(),
            "snmp_oids": oids.to_json(),
            "valid": validation_error.is_none(),
            "error": validation_error,
            "running": running,
            "bound": bound,
            "stats": stats,
            "scalars": scalars,
            "scalar_instances": oids.objects.values().map(|oid| instance_oid(oid)).collect::<Vec<_>>(),
        })
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        if Arc::strong_count(&self.inner) != 1 {
            return;
        }
        let (stop, handle) = {
            let Some(mutex) = Arc::get_mut(&mut self.inner) else {
                return;
            };
            let inner = mutex.get_mut().unwrap_or_else(|p| p.into_inner());
            let stop = inner.stop.take();
            let handle = inner.handle.take();
            inner.bound = None;
            inner.config = None;
            (stop, handle)
        };
        if let Some(stop) = stop {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snmp::PLACEHOLDER_ENTERPRISE_BASE;

    fn sample_view() -> (OidMap, AgentView) {
        let map = OidMap::placeholder();
        let mut view = AgentView::from_oid_map(&map);
        assert!(view.set("product_name", "OpenCapture Stream"));
        assert!(view.set("product_version", "0.1.0"));
        assert!(view.set("service_state", "Active"));
        assert!(view.set("channel_count", "2"));
        assert!(view.set("channel_state", "Recording"));
        assert!(view.set("channel_state_trap", "idle"));
        assert!(!view.set("not_configured", "x"));
        (map, view)
    }

    #[test]
    fn ber_integer_length_and_oid_roundtrip() {
        for (value, expect) in [
            (0i64, vec![0x02u8, 0x01, 0x00]),
            (127, vec![0x02, 0x01, 0x7f]),
            (128, vec![0x02, 0x02, 0x00, 0x80]),
            (256, vec![0x02, 0x02, 0x01, 0x00]),
            (-1, vec![0x02, 0x01, 0xff]),
        ] {
            assert_eq!(encode_integer(value), expect);
            let (tag, content, rest) = parse_tlv(&expect).unwrap();
            assert_eq!(tag, TAG_INTEGER);
            assert!(rest.is_empty());
            assert_eq!(decode_integer(content).unwrap(), value);
        }
        let big = vec![0u8; 300];
        let tlv = encode_tlv(TAG_OCTET_STRING, &big);
        assert_eq!(&tlv[..4], &[TAG_OCTET_STRING, 0x82, 0x01, 0x2C]);
        let (tag, content, rest) = parse_tlv(&tlv).unwrap();
        assert_eq!(tag, TAG_OCTET_STRING);
        assert_eq!(content.len(), 300);
        assert!(rest.is_empty());
        for oid in [
            "1.3.6.1.4.1.32473.1",
            "1.3.6.1.4.1.32473.1.1.1.0",
            "1.3.6.1.2.1.1.3.0",
            "0.0",
            "2.100.3",
        ] {
            let enc = encode_oid(oid).unwrap();
            let (tag, content, rest) = parse_tlv(&enc).unwrap();
            assert_eq!(tag, TAG_OID);
            assert!(rest.is_empty());
            assert_eq!(decode_oid_bytes(content).unwrap(), oid);
        }
        for bad in ["", "1", "1.40", "3.1", "1.3.x", "1..3"] {
            assert!(parse_oid(bad).is_err(), "{bad:?} must be rejected");
        }
        assert_eq!(
            encode_unsigned(TAG_TIMETICKS, 1234),
            vec![TAG_TIMETICKS, 0x02, 0x04, 0xD2]
        );
    }

    #[test]
    fn get_request_answers_from_configured_oid_map() {
        let (map, view) = sample_view();
        let name_oid = map.get("product_name").unwrap().to_string();
        let count_oid = instance_oid(map.get("channel_count").unwrap());
        let req = build_get_request("public", 42, &[&name_oid, &count_oid]).unwrap();
        let parsed_req = parse_message(&req).unwrap();
        assert_eq!(parsed_req.pdu_tag, PDU_GET_REQUEST);
        assert_eq!(parsed_req.version, 1);
        assert_eq!(parsed_req.varbinds.len(), 2);
        assert_eq!(parsed_req.varbinds[0].value, VarBindValue::Null);

        let resp = handle_request(&req, "public", &view).expect("response");
        let msg = parse_message(&resp).unwrap();
        assert_eq!(msg.version, 1);
        assert_eq!(msg.community, "public");
        assert_eq!(msg.pdu_tag, PDU_RESPONSE);
        assert_eq!(msg.request_id, 42);
        assert_eq!(msg.varbinds.len(), 2);
        assert_eq!(msg.varbinds[0].oid, name_oid);
        assert_eq!(
            msg.varbinds[0].value,
            VarBindValue::OctetString(b"OpenCapture Stream".to_vec())
        );
        assert_eq!(msg.varbinds[1].oid, count_oid);
        assert_eq!(msg.varbinds[1].value.as_text().unwrap(), "2");

        // Unknown OID -> noSuchObject; a configured OID with a bad instance suffix
        // -> noSuchInstance.
        let unknown = format!("{PLACEHOLDER_ENTERPRISE_BASE}.99.9");
        let bad_instance = format!("{name_oid}.5");
        let req_bad = build_get_request("public", 8, &[&unknown, &bad_instance]).unwrap();
        let msg_bad = parse_message(&handle_request(&req_bad, "public", &view).unwrap()).unwrap();
        assert_eq!(msg_bad.varbinds[0].value, VarBindValue::NoSuchObject);
        assert_eq!(msg_bad.varbinds[1].value, VarBindValue::NoSuchInstance);

        // Wrong community / non-request PDUs / malformed BER are ignored.
        assert!(handle_request(&req, "private", &view).is_none());
        assert_eq!(process_packet(&req, "private", &view), RequestOutcome::BadCommunity);
        assert_eq!(process_packet(&resp, "public", &view), RequestOutcome::NotRequest);
        assert!(matches!(
            process_packet(&[0x30, 0x01], "public", &view),
            RequestOutcome::Malformed(_)
        ));
    }

    #[test]
    fn getnext_walks_configured_scalars_and_ends_with_end_of_mib_view() {
        let (map, view) = sample_view();
        let mut oid = map.enterprise_base.clone();
        let mut seen: Vec<String> = Vec::new();
        for i in 0..20 {
            let req = build_get_next_request("public", 100 + i, &[&oid]).unwrap();
            let msg = parse_message(&handle_request(&req, "public", &view).unwrap()).unwrap();
            assert_eq!(msg.pdu_tag, PDU_RESPONSE);
            let vb = &msg.varbinds[0];
            if vb.value == VarBindValue::EndOfMibView {
                break;
            }
            assert_ne!(vb.oid, oid, "GETNEXT must advance");
            assert!(vb.oid.ends_with(".0"));
            seen.push(vb.oid.clone());
            oid = vb.oid.clone();
        }
        let mut expected: Vec<(Vec<u64>, String)> = map
            .objects
            .values()
            .map(|base| {
                let inst = instance_oid(base);
                (parse_oid(&inst).unwrap(), inst)
            })
            .collect();
        expected.sort();
        let expected: Vec<String> = expected.into_iter().map(|(_, inst)| inst).collect();
        assert_eq!(seen, expected);
        assert_eq!(seen.len(), map.objects.len());

        // Walking from the enterprise base lands on the first scalar.
        let first = map.get("product_name").unwrap().to_string();
        let probe = map.enterprise_base.clone();
        assert!(parse_oid(&probe).unwrap() < parse_oid(&instance_oid(&first)).unwrap());
        let req = build_get_next_request("public", 1, &[&probe]).unwrap();
        let msg = parse_message(&handle_request(&req, "public", &view).unwrap()).unwrap();
        assert_eq!(msg.varbinds[0].oid, instance_oid(&first));
        assert_eq!(msg.varbinds[0].value.as_text().unwrap(), "OpenCapture Stream");

        // Past the last scalar -> endOfMibView.
        let end = build_get_next_request("public", 9, &[seen.last().unwrap()]).unwrap();
        let msg = parse_message(&handle_request(&end, "public", &view).unwrap()).unwrap();
        assert_eq!(msg.varbinds[0].value, VarBindValue::EndOfMibView);
    }

    fn wait_for<F: FnMut() -> bool>(mut probe: F, timeout: Duration) -> bool {
        let start = std::time::Instant::now();
        loop {
            if probe() {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn udp_loopback_agent_answers_get_and_getnext_and_ignores_bad_community() {
        let (map, view) = sample_view();
        let runtime = AgentRuntime::new();
        let mut config = SnmpAgentConfig {
            enabled: true,
            community: "labpublic".into(),
            trap_destination: String::new(),
            bind: "127.0.0.1:0".into(),
        };
        assert!(config.validate().is_ok());
        let bound = runtime.start(&config, view.clone()).expect("agent binds loopback");
        assert_ne!(bound.port(), 0);
        assert!(runtime.is_running());
        assert_eq!(runtime.bound(), Some(bound));

        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let name_oid = map.get("product_name").unwrap().to_string();
        let count_oid = instance_oid(map.get("channel_count").unwrap());
        let req = build_get_request("labpublic", 77, &[&name_oid, &count_oid]).unwrap();
        client.send_to(&req, bound).unwrap();
        let mut buf = [0u8; 4096];
        let (n, from) = client.recv_from(&mut buf).expect("GET response");
        assert_eq!(from, bound);
        let msg = parse_message(&buf[..n]).unwrap();
        assert_eq!(msg.pdu_tag, PDU_RESPONSE);
        assert_eq!(msg.request_id, 77);
        assert_eq!(msg.varbinds[0].value.as_text().unwrap(), "OpenCapture Stream");
        assert_eq!(msg.varbinds[1].value.as_text().unwrap(), "2");

        // GETNEXT over UDP advances from the enterprise base to the first scalar.
        let next_req = build_get_next_request("labpublic", 78, &[&map.enterprise_base]).unwrap();
        client.send_to(&next_req, bound).unwrap();
        let (n, _) = client.recv_from(&mut buf).expect("GETNEXT response");
        let next_msg = parse_message(&buf[..n]).unwrap();
        assert_eq!(next_msg.pdu_tag, PDU_RESPONSE);
        assert_eq!(next_msg.varbinds[0].oid, instance_oid(&name_oid));
        assert_eq!(next_msg.varbinds[0].value.as_text().unwrap(), "OpenCapture Stream");

        // Wrong community gets no answer and is counted as dropped.
        let bad_req = build_get_request("wrong", 79, &[&name_oid]).unwrap();
        client.send_to(&bad_req, bound).unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(350)))
            .unwrap();
        assert!(client.recv_from(&mut buf).is_err(), "bad community must be ignored");
        assert!(wait_for(
            || runtime.stats_json()["bad_community"].as_u64() == Some(1),
            Duration::from_secs(2)
        ));
        let stats = runtime.stats_json();
        assert_eq!(stats["requests"], 2);
        assert_eq!(stats["get_requests"], 1);
        assert_eq!(stats["getnext_requests"], 1);
        assert_eq!(stats["responses"], 2);
        assert_eq!(stats["dropped"], 1);

        // Updating the view is served by the same running agent.
        let mut next_view = view;
        next_view.set("product_name", "Updated Stream");
        runtime.update_view(next_view);
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client.send_to(&req, bound).unwrap();
        let (n, _) = client.recv_from(&mut buf).unwrap();
        let msg = parse_message(&buf[..n]).unwrap();
        assert_eq!(msg.varbinds[0].value.as_text().unwrap(), "Updated Stream");

        runtime.stop();
        assert!(!runtime.is_running());
        assert_eq!(runtime.bound(), None);
        // Restart with a different community and stop again.
        config.community = "second".into();
        let bound2 = runtime.start(&config, AgentView::from_oid_map(&map)).unwrap();
        assert!(runtime.is_running());
        runtime.stop();
        assert!(!runtime.is_running());
        let _ = bound2;
    }

    #[test]
    fn view_derives_defaults_from_state() {
        let map = OidMap::placeholder();
        let mut state = crate::http::AppState::new();
        let view = AgentView::from_state(&state, &map);
        assert_eq!(view.value(map.get("product_name").unwrap()), Some("OpenCapture Stream"));
        assert_eq!(view.value(map.get("product_version").unwrap()), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(view.value(map.get("channel_count").unwrap()), Some("0"));
        assert_eq!(view.value(map.get("channel_state").unwrap()), Some("Inactive"));
        assert_eq!(view.value(map.get("service_state").unwrap()), Some("Idle"));
        assert_eq!(view.value(&instance_oid(map.get("channel_count").unwrap())), Some("0"));

        state.channels.create("News", "sdi://1").unwrap();
        let view = AgentView::from_state(&state, &map);
        assert_eq!(view.value(map.get("channel_count").unwrap()), Some("1"));
        assert_eq!(view.value(map.get("channel_state").unwrap()), Some("Waiting"));
    }

    #[test]
    fn runtime_start_rejects_invalid_bind() {
        let runtime = AgentRuntime::new();
        let config = SnmpAgentConfig {
            enabled: true,
            community: "public".into(),
            trap_destination: String::new(),
            bind: "not-an-address".into(),
        };
        let err = runtime.start(&config, AgentView::default()).unwrap_err();
        assert!(err.contains("snmp.bind"), "{err}");
        assert!(!runtime.is_running());
    }
}
