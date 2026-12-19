//! S3-compatible push/deploy output configuration and validation (LV-OUT-01).
//!
//! Validation is pure and side-effect free: this module performs no network I/O
//! and does not depend on any cloud SDK.

use std::fmt;

use serde_json::{json, Map, Value};

/// Delivery mode for an S3-compatible output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Push,
    Deploy,
}

impl OutputMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            OutputMode::Push => "push",
            OutputMode::Deploy => "deploy",
        }
    }

    /// Parse the exact config values `push` or `deploy`.
    pub fn parse(value: &str) -> Result<Self, OutputConfigError> {
        match value {
            "push" => Ok(OutputMode::Push),
            "deploy" => Ok(OutputMode::Deploy),
            other => Err(OutputConfigError::InvalidMode(other.to_string())),
        }
    }
}

impl fmt::Display for OutputMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputConfigError {
    NotAnObject,
    MissingField(&'static str),
    InvalidFieldType(&'static str),
    InvalidMode(String),
    InvalidEndpoint(String),
    EmptyBucket,
    EmptyAccessKey,
    EmptySecretKey,
    EmptyRegion,
    InvalidRegion(String),
}

impl fmt::Display for OutputConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutputConfigError::NotAnObject => f.write_str("outputs config must be a JSON object"),
            OutputConfigError::MissingField(field) => {
                write!(f, "outputs.{field} is required")
            }
            OutputConfigError::InvalidFieldType(field) => {
                write!(f, "outputs.{field} must be a string")
            }
            OutputConfigError::InvalidMode(value) => write!(
                f,
                "outputs.mode must be 'push' or 'deploy' (got '{value}')"
            ),
            OutputConfigError::InvalidEndpoint(endpoint) => write!(
                f,
                "outputs.endpoint must start with http:// or https:// and include a host (got '{endpoint}')"
            ),
            OutputConfigError::EmptyBucket => f.write_str("outputs.bucket must not be empty"),
            OutputConfigError::EmptyAccessKey => {
                f.write_str("outputs.access_key must not be empty")
            }
            OutputConfigError::EmptySecretKey => {
                f.write_str("outputs.secret_key must not be empty")
            }
            OutputConfigError::EmptyRegion => f.write_str("outputs.region must not be empty"),
            OutputConfigError::InvalidRegion(region) => write!(
                f,
                "outputs.region must contain only ASCII letters, digits, '-' or '_' (got '{region}')"
            ),
        }
    }
}

impl std::error::Error for OutputConfigError {}

/// Configuration for one S3-compatible push/deploy destination.
///
/// The default is a disabled-for-production local placeholder that passes
/// validation so `gen-config` always emits a structurally usable document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3OutputConfig {
    pub endpoint: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub mode: OutputMode,
    /// AWS region used for SigV4 signing. Defaults to `us-east-1`; older JSON
    /// documents that omit `region` load with the default.
    pub region: String,
}

/// Default AWS region for SigV4 signing of S3-compatible push requests.
pub const DEFAULT_REGION: &str = "us-east-1";

impl Default for S3OutputConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:9000".into(),
            bucket: "opencapture-stream".into(),
            access_key: "opencapture".into(),
            secret_key: "change-me-before-use".into(),
            mode: OutputMode::Push,
            region: DEFAULT_REGION.into(),
        }
    }
}

impl S3OutputConfig {
    /// Validate the endpoint, bucket, credentials, region and mode without any
    /// network access.
    pub fn validate(&self) -> Result<(), OutputConfigError> {
        if !is_valid_endpoint(&self.endpoint) {
            return Err(OutputConfigError::InvalidEndpoint(self.endpoint.clone()));
        }
        if self.bucket.trim().is_empty() {
            return Err(OutputConfigError::EmptyBucket);
        }
        if self.access_key.trim().is_empty() {
            return Err(OutputConfigError::EmptyAccessKey);
        }
        if self.secret_key.trim().is_empty() {
            return Err(OutputConfigError::EmptySecretKey);
        }
        if self.region.trim().is_empty() {
            return Err(OutputConfigError::EmptyRegion);
        }
        if !self
            .region
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(OutputConfigError::InvalidRegion(self.region.clone()));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "endpoint": self.endpoint,
            "bucket": self.bucket,
            "access_key": self.access_key,
            "secret_key": self.secret_key,
            "mode": self.mode.as_str(),
            "region": self.region,
        })
    }

    /// Parse the JSON shape without validating it; call [`Self::validate`] afterwards.
    /// A missing/null `region` defaults to `us-east-1` so pre-region documents load.
    pub fn from_json(value: &Value) -> Result<Self, OutputConfigError> {
        let obj = value.as_object().ok_or(OutputConfigError::NotAnObject)?;
        let endpoint = required_string(obj, "endpoint")?.to_string();
        let bucket = required_string(obj, "bucket")?.to_string();
        let access_key = required_string(obj, "access_key")?.to_string();
        let secret_key = required_string(obj, "secret_key")?.to_string();
        let mode = OutputMode::parse(required_string(obj, "mode")?)?;
        let region = match obj.get("region") {
            None | Some(Value::Null) => DEFAULT_REGION.to_string(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => return Err(OutputConfigError::InvalidFieldType("region")),
        };
        Ok(Self {
            endpoint,
            bucket,
            access_key,
            secret_key,
            mode,
            region,
        })
    }
}

fn required_string<'a>(
    obj: &'a Map<String, Value>,
    field: &'static str,
) -> Result<&'a str, OutputConfigError> {
    match obj.get(field) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(OutputConfigError::InvalidFieldType(field)),
        None => Err(OutputConfigError::MissingField(field)),
    }
}

/// An endpoint must use lowercase `http://` or `https://`, contain a non-empty
/// authority (host, optionally with port), and contain no whitespace/control bytes.
fn is_valid_endpoint(endpoint: &str) -> bool {
    let rest = match endpoint
        .strip_prefix("http://")
        .or_else(|| endpoint.strip_prefix("https://"))
    {
        Some(rest) => rest,
        None => return false,
    };
    if rest.is_empty() || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.starts_with(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_valid_variants_pass_validation() {
        let base = S3OutputConfig::default();
        assert!(base.validate().is_ok());

        for endpoint in [
            "http://127.0.0.1:9000",
            "https://s3.example.test",
            "https://s3.example.test:9443/tenant/prefix?x=1",
            "http://[::1]:9000",
        ] {
            let mut cfg = base.clone();
            cfg.endpoint = endpoint.into();
            assert!(
                cfg.validate().is_ok(),
                "endpoint {endpoint} should be accepted"
            );
        }

        for mode in [OutputMode::Push, OutputMode::Deploy] {
            let mut cfg = base.clone();
            cfg.mode = mode;
            assert!(cfg.validate().is_ok());
            assert_eq!(OutputMode::parse(mode.as_str()).unwrap(), mode);
        }
        assert_eq!(OutputMode::Push.as_str(), "push");
        assert_eq!(OutputMode::Deploy.as_str(), "deploy");
        assert_eq!(OutputMode::Push.to_string(), "push");
    }

    #[test]
    fn endpoint_must_be_http_url_with_host() {
        let base = S3OutputConfig::default();
        for endpoint in [
            "",
            "ftp://example.test",
            "s3.example.test",
            "http://",
            "https://",
            "http:///path",
            "http://:9000",
            "http://bad host",
            "file:///tmp/output",
            "HTTP://example.test",
            "https://example.test\n",
        ] {
            let mut cfg = base.clone();
            cfg.endpoint = endpoint.into();
            assert_eq!(
                cfg.validate(),
                Err(OutputConfigError::InvalidEndpoint(endpoint.into())),
                "endpoint {endpoint:?} should be rejected"
            );
        }
    }

    #[test]
    fn bucket_and_credentials_must_not_be_blank() {
        let cfg = S3OutputConfig {
            bucket: "   ".into(),
            ..S3OutputConfig::default()
        };
        assert_eq!(cfg.validate(), Err(OutputConfigError::EmptyBucket));

        let cfg = S3OutputConfig {
            access_key: "\t".into(),
            ..S3OutputConfig::default()
        };
        assert_eq!(cfg.validate(), Err(OutputConfigError::EmptyAccessKey));

        let cfg = S3OutputConfig {
            secret_key: " ".into(),
            ..S3OutputConfig::default()
        };
        assert_eq!(cfg.validate(), Err(OutputConfigError::EmptySecretKey));
    }

    #[test]
    fn mode_parser_accepts_only_push_or_deploy() {
        for bad in ["", "Push", "push ", "deploy\n", "stream", "pull", "s3"] {
            assert!(
                matches!(
                    OutputMode::parse(bad),
                    Err(OutputConfigError::InvalidMode(_))
                ),
                "mode {bad:?} should be rejected"
            );
        }
        assert_eq!(OutputMode::parse("push").unwrap(), OutputMode::Push);
        assert_eq!(OutputMode::parse("deploy").unwrap(), OutputMode::Deploy);
    }

    #[test]
    fn json_round_trip_and_structural_errors() {
        let cfg = S3OutputConfig {
            endpoint: "https://s3.example.test".into(),
            bucket: "broadcast-output".into(),
            access_key: "access".into(),
            secret_key: "secret".into(),
            mode: OutputMode::Deploy,
            region: "eu-west-1".into(),
        };
        let value = cfg.to_json();
        assert_eq!(value["mode"], "deploy");
        assert_eq!(value["region"], "eu-west-1");
        let parsed = S3OutputConfig::from_json(&value).unwrap();
        assert_eq!(parsed, cfg);
        assert!(parsed.validate().is_ok());

        assert!(matches!(
            S3OutputConfig::from_json(&json!([])),
            Err(OutputConfigError::NotAnObject)
        ));
        assert_eq!(
            S3OutputConfig::from_json(&json!({})),
            Err(OutputConfigError::MissingField("endpoint"))
        );

        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove("mode");
        assert_eq!(
            S3OutputConfig::from_json(&missing),
            Err(OutputConfigError::MissingField("mode"))
        );

        let mut wrong_type = value.clone();
        wrong_type["endpoint"] = json!(42);
        assert_eq!(
            S3OutputConfig::from_json(&wrong_type),
            Err(OutputConfigError::InvalidFieldType("endpoint"))
        );

        let mut bad_mode = value.clone();
        bad_mode["mode"] = json!("pull");
        assert!(matches!(
            S3OutputConfig::from_json(&bad_mode),
            Err(OutputConfigError::InvalidMode(_))
        ));

        // from_json is structural only; validate catches empty required values.
        let mut empty_bucket = value;
        empty_bucket["bucket"] = json!("");
        let parsed = S3OutputConfig::from_json(&empty_bucket).unwrap();
        assert_eq!(parsed.validate(), Err(OutputConfigError::EmptyBucket));
    }

    #[test]
    fn region_defaults_to_us_east_1_and_is_validated() {
        let default = S3OutputConfig::default();
        assert_eq!(default.region, "us-east-1");
        assert_eq!(default.to_json()["region"], "us-east-1");

        // Documents written before `region` existed still load with the default.
        let mut legacy = default.to_json();
        legacy.as_object_mut().unwrap().remove("region");
        let parsed = S3OutputConfig::from_json(&legacy).unwrap();
        assert_eq!(parsed.region, "us-east-1");
        assert!(parsed.validate().is_ok());

        // Explicit regions round-trip through JSON.
        for region in ["us-west-2", "eu-central-1", "ap-southeast-2", "us-gov-west-1"] {
            let mut doc = default.to_json();
            doc["region"] = json!(region);
            let parsed = S3OutputConfig::from_json(&doc).unwrap();
            assert_eq!(parsed.region, region);
            assert!(parsed.validate().is_ok(), "region {region}");
        }

        // Wrong type, blank and hostile region values are rejected.
        let mut wrong_type = default.to_json();
        wrong_type["region"] = json!(7);
        assert_eq!(
            S3OutputConfig::from_json(&wrong_type),
            Err(OutputConfigError::InvalidFieldType("region"))
        );
        let blank = S3OutputConfig {
            region: "  ".into(),
            ..S3OutputConfig::default()
        };
        assert_eq!(blank.validate(), Err(OutputConfigError::EmptyRegion));
        for bad in ["us east 1", "us-east-1\r\nX-Injected: 1", "us/east", "us-east-1?"] {
            let cfg = S3OutputConfig {
                region: bad.into(),
                ..S3OutputConfig::default()
            };
            assert_eq!(
                cfg.validate(),
                Err(OutputConfigError::InvalidRegion(bad.into())),
                "region {bad:?}"
            );
        }
    }
}
