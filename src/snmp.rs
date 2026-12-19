//! SNMP agent configuration and a configurable, clean-room placeholder OID map
//! (LV-SNMP-01).
//!
//! No third-party MIB object numbers are embedded here. The default OID map uses
//! the IANA documentation enterprise number (32473) purely as a placeholder; an
//! operator supplies the deployment's assigned enterprise base and object map.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{json, Map, Value};

/// Documentation enterprise subtree (IANA enterprise number 32473), used only as
/// a replaceable placeholder until the deployment's own PEN is assigned.
pub const PLACEHOLDER_ENTERPRISE_BASE: &str = "1.3.6.1.4.1.32473.1";
/// Default UDP bind address of the SNMP agent (specimen agent port 163 on
/// loopback unless configured otherwise). Port 0 is accepted for tests and
/// selects an ephemeral port.
pub const DEFAULT_AGENT_BIND: &str = "127.0.0.1:163";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnmpConfigError {
    EmptyCommunity,
    InvalidCommunity(String),
    InvalidTrapDestination(String),
    InvalidBind(String),
    InvalidOid(String),
    InvalidOidKey(String),
    NotAnObject,
    MissingField(&'static str),
    InvalidFieldType(&'static str),
}

impl fmt::Display for SnmpConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnmpConfigError::EmptyCommunity => {
                f.write_str("snmp.community must not be empty when the agent is enabled")
            }
            SnmpConfigError::InvalidCommunity(community) => write!(
                f,
                "snmp.community must not contain whitespace or control characters (got '{community}')"
            ),
            SnmpConfigError::InvalidTrapDestination(destination) => write!(
                f,
                "snmp.trap_destination must be empty or host:port with port 1..=65535 (got '{destination}')"
            ),
            SnmpConfigError::InvalidBind(bind) => write!(
                f,
                "snmp.bind must be an IP socket address ip:port (got '{bind}')"
            ),
            SnmpConfigError::InvalidOid(oid) => write!(f, "invalid SNMP OID: {oid}"),
            SnmpConfigError::InvalidOidKey(key) => {
                write!(f, "invalid SNMP OID object name: '{key}'")
            }
            SnmpConfigError::NotAnObject => f.write_str("SNMP config must be a JSON object"),
            SnmpConfigError::MissingField(field) => {
                write!(f, "SNMP field '{field}' is required")
            }
            SnmpConfigError::InvalidFieldType(field) => {
                write!(f, "SNMP field '{field}' has an invalid type")
            }
        }
    }
}

impl std::error::Error for SnmpConfigError {}

/// SNMP agent settings. An empty `trap_destination` means no trap receiver is
/// configured; traps remain optional even when the agent answers queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnmpAgentConfig {
    pub enabled: bool,
    pub community: String,
    pub trap_destination: String,
    /// UDP bind address (`ip:port`, port 0 = ephemeral) for the SNMPv2c agent.
    pub bind: String,
}

impl Default for SnmpAgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            community: "opencapture".into(),
            trap_destination: String::new(),
            bind: DEFAULT_AGENT_BIND.into(),
        }
    }
}

impl SnmpAgentConfig {
    pub fn validate(&self) -> Result<(), SnmpConfigError> {
        if self.community.trim().is_empty() {
            if self.enabled {
                return Err(SnmpConfigError::EmptyCommunity);
            }
        } else if self
            .community
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SnmpConfigError::InvalidCommunity(self.community.clone()));
        }
        validate_bind(&self.bind)?;
        validate_trap_destination(&self.trap_destination)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "community": self.community,
            "trap_destination": self.trap_destination,
            "bind": self.bind,
        })
    }

    /// Parse the JSON shape without validating it; call [`Self::validate`] afterwards.
    pub fn from_json(value: &Value) -> Result<Self, SnmpConfigError> {
        let obj = value.as_object().ok_or(SnmpConfigError::NotAnObject)?;
        let enabled = match obj.get("enabled") {
            Some(Value::Bool(enabled)) => *enabled,
            Some(_) => return Err(SnmpConfigError::InvalidFieldType("enabled")),
            None => return Err(SnmpConfigError::MissingField("enabled")),
        };
        let community = required_string(obj, "community")?.to_string();
        let trap_destination = required_string(obj, "trap_destination")?.to_string();
        // `bind` is optional on load so state files/configs written before the
        // agent existed keep loading and get the default bind address.
        let bind = match obj.get("bind") {
            None | Some(Value::Null) => DEFAULT_AGENT_BIND.to_string(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => return Err(SnmpConfigError::InvalidFieldType("bind")),
        };
        Ok(Self {
            enabled,
            community,
            trap_destination,
            bind,
        })
    }
}

fn validate_bind(bind: &str) -> Result<(), SnmpConfigError> {
    let trimmed = bind.trim();
    if trimmed.is_empty() || trimmed != bind {
        return Err(SnmpConfigError::InvalidBind(bind.to_string()));
    }
    trimmed
        .parse::<std::net::SocketAddr>()
        .map(|_| ())
        .map_err(|_| SnmpConfigError::InvalidBind(bind.to_string()))
}

fn required_string<'a>(
    obj: &'a Map<String, Value>,
    field: &'static str,
) -> Result<&'a str, SnmpConfigError> {
    match obj.get(field) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(SnmpConfigError::InvalidFieldType(field)),
        None => Err(SnmpConfigError::MissingField(field)),
    }
}

fn validate_trap_destination(destination: &str) -> Result<(), SnmpConfigError> {
    if destination.is_empty() {
        return Ok(());
    }
    let invalid = || SnmpConfigError::InvalidTrapDestination(destination.to_string());
    if destination
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid());
    }

    let port = if let Some(rest) = destination.strip_prefix('[') {
        // Bracketed IPv6 literal: [addr]:port
        let Some((host, port)) = rest.split_once("]:") else {
            return Err(invalid());
        };
        if host.is_empty()
            || !host
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return Err(invalid());
        }
        port
    } else {
        // Hostname or IPv4 literal: host:port (unbracketed IPv6 is rejected).
        let Some((host, port)) = destination.rsplit_once(':') else {
            return Err(invalid());
        };
        if host.is_empty()
            || host.contains(':')
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return Err(invalid());
        }
        port
    };

    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let port: u32 = port.parse().map_err(|_| invalid())?;
    if !(1..=65535).contains(&port) {
        return Err(invalid());
    }
    Ok(())
}

/// Configurable object-name -> OID map. Every object OID must be a valid numeric
/// OID beneath `enterprise_base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidMap {
    pub enterprise_base: String,
    pub objects: BTreeMap<String, String>,
}

impl Default for OidMap {
    fn default() -> Self {
        Self::placeholder()
    }
}

impl OidMap {
    /// Build the clean-room placeholder map used in generated configs.
    pub fn placeholder() -> Self {
        let base = PLACEHOLDER_ENTERPRISE_BASE;
        let suffixes = [
            ("product_name", "1.1"),
            ("product_version", "1.2"),
            ("service_state", "2.1"),
            ("channel_count", "2.2"),
            ("channel_state", "3.1"),
            ("channel_state_trap", "4.0.1"),
        ];
        let mut objects = BTreeMap::new();
        for (name, suffix) in suffixes {
            objects.insert(name.to_string(), format!("{base}.{suffix}"));
        }
        Self {
            enterprise_base: base.to_string(),
            objects,
        }
    }

    /// Validate the enterprise base, object names and object OIDs.
    ///
    /// The base must sit below the enterprise branch `1.3.6.1.4.1.` and each
    /// object must be a syntactically valid OID strictly beneath that base.
    pub fn validate(&self) -> Result<(), SnmpConfigError> {
        const ENTERPRISE_PREFIX: &str = "1.3.6.1.4.1.";
        if !self.enterprise_base.starts_with(ENTERPRISE_PREFIX)
            || !is_valid_oid(&self.enterprise_base)
        {
            return Err(SnmpConfigError::InvalidOid(self.enterprise_base.clone()));
        }
        let base_prefix = format!("{}.", self.enterprise_base);
        for (name, oid) in &self.objects {
            if name.trim().is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(SnmpConfigError::InvalidOidKey(name.clone()));
            }
            if !is_valid_oid(oid) || !oid.starts_with(&base_prefix) {
                return Err(SnmpConfigError::InvalidOid(format!("{name} -> {oid}")));
            }
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.objects.get(name).map(String::as_str)
    }

    /// Insert or replace one object mapping. Call [`Self::validate`] before use.
    pub fn insert(&mut self, name: &str, oid: &str) {
        self.objects.insert(name.to_string(), oid.to_string());
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enterprise_base": self.enterprise_base,
            "objects": self.objects,
        })
    }

    /// Parse the JSON shape without validating it; call [`Self::validate`] afterwards.
    pub fn from_json(value: &Value) -> Result<Self, SnmpConfigError> {
        let obj = value.as_object().ok_or(SnmpConfigError::NotAnObject)?;
        let enterprise_base = required_string(obj, "enterprise_base")?.to_string();
        let raw_objects = match obj.get("objects") {
            Some(Value::Object(objects)) => objects,
            Some(_) => return Err(SnmpConfigError::InvalidFieldType("objects")),
            None => return Err(SnmpConfigError::MissingField("objects")),
        };
        let mut objects = BTreeMap::new();
        for (name, oid) in raw_objects {
            match oid {
                Value::String(oid) => {
                    objects.insert(name.clone(), oid.clone());
                }
                _ => return Err(SnmpConfigError::InvalidFieldType("objects value")),
            }
        }
        Ok(Self {
            enterprise_base,
            objects,
        })
    }
}

/// Numeric dotted OID with at least two arcs, no leading zeros on multi-digit arcs.
pub fn is_valid_oid(oid: &str) -> bool {
    if oid.is_empty() {
        return false;
    }
    let mut arcs = 0usize;
    for part in oid.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        if part.len() > 1 && part.starts_with('0') {
            return false;
        }
        if part.parse::<u32>().is_err() {
            return false;
        }
        arcs += 1;
    }
    arcs >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_config_validation_rules() {
        let mut cfg = SnmpAgentConfig::default();
        assert!(cfg.validate().is_ok());

        cfg.enabled = true;
        cfg.community = "public".into();
        assert!(cfg.validate().is_ok());

        cfg.community = "   ".into();
        assert_eq!(cfg.validate(), Err(SnmpConfigError::EmptyCommunity));

        let mut disabled_empty = SnmpAgentConfig {
            enabled: false,
            community: String::new(),
            trap_destination: String::new(),
            bind: DEFAULT_AGENT_BIND.into(),
        };
        assert!(disabled_empty.validate().is_ok());
        disabled_empty.community = "bad community".into();
        assert!(matches!(
            disabled_empty.validate(),
            Err(SnmpConfigError::InvalidCommunity(_))
        ));
        disabled_empty.community = "ok\n".into();
        assert!(matches!(
            disabled_empty.validate(),
            Err(SnmpConfigError::InvalidCommunity(_))
        ));
    }

    #[test]
    fn trap_destination_accepts_host_port_and_rejects_malformed_values() {
        let valid = [
            "127.0.0.1:162",
            "trap.example.test:1162",
            "trap-collector:162",
            "[::1]:162",
            "[2001:db8::1]:162",
        ];
        for destination in valid {
            let cfg = SnmpAgentConfig {
                enabled: true,
                community: "opencapture".into(),
                trap_destination: destination.into(),
                bind: DEFAULT_AGENT_BIND.into(),
            };
            assert!(
                cfg.validate().is_ok(),
                "trap destination {destination} should be accepted"
            );
        }

        let invalid = [
            "127.0.0.1",
            ":162",
            "host:",
            "host:0",
            "host:65536",
            "host:999999999999999999999",
            "host:abc",
            "host:+162",
            "host:162 ",
            "::1:162",
            "[::1]162",
            "[]:162",
            "bad_host:162",
            "http://127.0.0.1:162",
        ];
        for destination in invalid {
            let cfg = SnmpAgentConfig {
                enabled: false,
                community: "opencapture".into(),
                trap_destination: destination.into(),
                bind: DEFAULT_AGENT_BIND.into(),
            };
            assert_eq!(
                cfg.validate(),
                Err(SnmpConfigError::InvalidTrapDestination(destination.into())),
                "trap destination {destination:?} should be rejected"
            );
        }
    }

    #[test]
    fn agent_config_json_round_trip_and_errors() {
        let cfg = SnmpAgentConfig {
            enabled: true,
            community: "noc-view".into(),
            trap_destination: "127.0.0.1:162".into(),
            bind: "127.0.0.1:1163".into(),
        };
        let value = cfg.to_json();
        assert_eq!(value["enabled"], true);
        assert_eq!(value["community"], "noc-view");
        assert_eq!(value["trap_destination"], "127.0.0.1:162");
        assert_eq!(value["bind"], "127.0.0.1:1163");
        let parsed = SnmpAgentConfig::from_json(&value).unwrap();
        assert_eq!(parsed, cfg);
        assert!(parsed.validate().is_ok());

        assert!(matches!(
            SnmpAgentConfig::from_json(&json!([])),
            Err(SnmpConfigError::NotAnObject)
        ));
        assert_eq!(
            SnmpAgentConfig::from_json(&json!({})),
            Err(SnmpConfigError::MissingField("enabled"))
        );

        let mut wrong_bool = value.clone();
        wrong_bool["enabled"] = json!("yes");
        assert_eq!(
            SnmpAgentConfig::from_json(&wrong_bool),
            Err(SnmpConfigError::InvalidFieldType("enabled"))
        );

        let mut wrong_string = value.clone();
        wrong_string["community"] = json!(123);
        assert_eq!(
            SnmpAgentConfig::from_json(&wrong_string),
            Err(SnmpConfigError::InvalidFieldType("community"))
        );

        let mut missing = value;
        missing.as_object_mut().unwrap().remove("trap_destination");
        assert_eq!(
            SnmpAgentConfig::from_json(&missing),
            Err(SnmpConfigError::MissingField("trap_destination"))
        );
    }

    #[test]
    fn placeholder_oid_map_is_own_valid_and_configurable() {
        let map = OidMap::placeholder();
        assert_eq!(map, OidMap::default());
        assert!(map.validate().is_ok());
        assert_eq!(map.enterprise_base, PLACEHOLDER_ENTERPRISE_BASE);
        assert_eq!(map.objects.len(), 6);
        assert_eq!(map.get("product_name"), Some("1.3.6.1.4.1.32473.1.1.1"));
        assert_eq!(
            map.get("channel_state_trap"),
            Some("1.3.6.1.4.1.32473.1.4.0.1")
        );
        assert!(map.get("missing").is_none());

        let base_prefix = format!("{}.", map.enterprise_base);
        for oid in map.objects.values() {
            assert!(oid.starts_with(&base_prefix));
            assert!(is_valid_oid(oid));
        }

        // JSON round trip.
        let value = map.to_json();
        assert_eq!(value["enterprise_base"], PLACEHOLDER_ENTERPRISE_BASE);
        assert_eq!(OidMap::from_json(&value).unwrap(), map);

        // Configurable enterprise base and object map.
        let custom_base = "1.3.6.1.4.1.32473.99";
        let mut custom = OidMap {
            enterprise_base: custom_base.into(),
            objects: BTreeMap::new(),
        };
        custom.insert("site_latency_ms", &format!("{custom_base}.4.1"));
        custom.insert("site_state_trap", &format!("{custom_base}.5.0.1"));
        assert!(custom.validate().is_ok());
        assert_eq!(
            custom.get("site_latency_ms"),
            Some("1.3.6.1.4.1.32473.99.4.1")
        );
    }

    #[test]
    fn oid_map_validation_rejects_bad_bases_keys_and_objects() {
        for bad_base in [
            "",
            "1.3.6.1.2.1",
            "1.3.6.1.4.1",
            "1.3.6.1.4.1.",
            "1.3.6.1.4.1.032473.1",
            "1.3.6.1.4.1.32473.x",
            " 1.3.6.1.4.1.32473.1",
        ] {
            let map = OidMap {
                enterprise_base: bad_base.into(),
                objects: BTreeMap::new(),
            };
            assert!(
                matches!(map.validate(), Err(SnmpConfigError::InvalidOid(_))),
                "base {bad_base:?} should be rejected"
            );
        }

        let base = OidMap::placeholder().enterprise_base;

        let mut bad_key = OidMap::placeholder();
        bad_key.insert("bad key", &format!("{base}.9.9"));
        assert!(matches!(
            bad_key.validate(),
            Err(SnmpConfigError::InvalidOidKey(_))
        ));

        let mut empty_key = OidMap::placeholder();
        empty_key.insert(" ", &format!("{base}.9.9"));
        assert!(matches!(
            empty_key.validate(),
            Err(SnmpConfigError::InvalidOidKey(_))
        ));

        let mut outside_base = OidMap::placeholder();
        outside_base.insert("foreign", "1.3.6.1.2.1.1.1");
        assert!(matches!(
            outside_base.validate(),
            Err(SnmpConfigError::InvalidOid(_))
        ));

        let mut sibling_base = OidMap::placeholder();
        sibling_base.insert("sibling", "1.3.6.1.4.1.32473.2.1.1");
        assert!(matches!(
            sibling_base.validate(),
            Err(SnmpConfigError::InvalidOid(_))
        ));

        let mut malformed = OidMap::placeholder();
        malformed.insert("broken", &format!("{base}.1.x"));
        assert!(matches!(
            malformed.validate(),
            Err(SnmpConfigError::InvalidOid(_))
        ));

        let mut equal_to_base = OidMap::placeholder();
        equal_to_base.insert("root", &base);
        assert!(matches!(
            equal_to_base.validate(),
            Err(SnmpConfigError::InvalidOid(_))
        ));
    }

    #[test]
    fn oid_map_json_errors() {
        assert!(matches!(
            OidMap::from_json(&json!([])),
            Err(SnmpConfigError::NotAnObject)
        ));
        assert_eq!(
            OidMap::from_json(&json!({"objects": {}})),
            Err(SnmpConfigError::MissingField("enterprise_base"))
        );
        assert_eq!(
            OidMap::from_json(&json!({"enterprise_base": "x"})),
            Err(SnmpConfigError::MissingField("objects"))
        );
        assert_eq!(
            OidMap::from_json(&json!({"enterprise_base": 1, "objects": {}})),
            Err(SnmpConfigError::InvalidFieldType("enterprise_base"))
        );
        assert_eq!(
            OidMap::from_json(&json!({"enterprise_base": "x", "objects": []})),
            Err(SnmpConfigError::InvalidFieldType("objects"))
        );
        assert_eq!(
            OidMap::from_json(&json!({"enterprise_base": "x", "objects": {"a": 1}})),
            Err(SnmpConfigError::InvalidFieldType("objects value"))
        );

        // Structural parse succeeds for a syntactically bad OID; validate rejects it.
        let parsed = OidMap::from_json(&json!({
            "enterprise_base": "1.3.6.1.4.1.32473.1",
            "objects": {"bad": "not-an-oid"}
        }))
        .unwrap();
        assert!(matches!(
            parsed.validate(),
            Err(SnmpConfigError::InvalidOid(_))
        ));
    }

    #[test]
    fn numeric_oid_syntax() {
        for ok in ["1.2", "1.3.6.1.4.1.32473.1", "1.3.6.1.4.1.32473.1.1.1"] {
            assert!(is_valid_oid(ok), "{ok} should be a valid OID");
        }
        for bad in [
            "",
            "1",
            "1..2",
            ".1.2",
            "1.2.",
            "1.a.2",
            "1.02.3",
            "1.-2.3",
            " 1.2.3",
            "1.2.3 ",
            "1.4294967296.3",
        ] {
            assert!(!is_valid_oid(bad), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn agent_bind_is_validated_and_optional_in_json() {
        let cfg = SnmpAgentConfig::default();
        assert_eq!(cfg.bind, DEFAULT_AGENT_BIND);
        assert!(cfg.validate().is_ok());
        for good in ["127.0.0.1:0", "127.0.0.1:1163", "[::1]:1163", "0.0.0.0:163"] {
            let mut c = SnmpAgentConfig::default();
            c.bind = good.into();
            assert!(c.validate().is_ok(), "{good} should be accepted");
        }
        for bad in ["", "127.0.0.1", "localhost:163", "127.0.0.1:99999", " 127.0.0.1:163", "http://x:1"] {
            let mut c = SnmpAgentConfig::default();
            c.bind = bad.into();
            assert!(
                matches!(c.validate(), Err(SnmpConfigError::InvalidBind(_))),
                "{bad:?} should be rejected"
            );
        }
        // Configs without `bind` load with the default bind address.
        let legacy = json!({"enabled": false, "community": "opencapture", "trap_destination": ""});
        let parsed = SnmpAgentConfig::from_json(&legacy).unwrap();
        assert_eq!(parsed.bind, DEFAULT_AGENT_BIND);
        // Wrong type is rejected.
        let mut wrong = legacy.clone();
        wrong["bind"] = json!(163);
        assert_eq!(
            SnmpAgentConfig::from_json(&wrong),
            Err(SnmpConfigError::InvalidFieldType("bind"))
        );
    }
}
