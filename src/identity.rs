//! Product, service, install and specification identity for OpenCapture Stream.
//!
//! Values mirror the OpenCapture suite manifest entry for bundle id `stream`.
//! Own branding only; the shared persistence role is an OpenCapture service.

use serde_json::{json, Value};

pub const PRODUCT_ID: &str = "stream";
pub const PRODUCT_NAME: &str = "OpenCapture Stream";
pub const SERVICE_NAME: &str = "OpenCapture Stream Service";
pub const EXE_NAME: &str = "ocstream.exe";
pub const INSTALL_DIR: &str = "Stream Server";
pub const SPEC_REF: &str = "cleanroom-spec/50-livestream-3.1.7-spec.md";
pub const REQUIREMENT_PREFIX: &str = "LV-";
/// Shared persistence service role installed by the OpenCapture suite.
pub const PERSISTENCE_SERVICE: &str = "OpenCapture Persistence Service";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Machine-readable product descriptor used by the CLI, config and HTTP API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductInfo {
    pub id: &'static str,
    pub display_name: &'static str,
    pub service_name: &'static str,
    pub exe_name: &'static str,
    pub install_dir: &'static str,
    pub spec_ref: &'static str,
    pub requirement_prefix: &'static str,
    pub persistence_service: &'static str,
    pub version: &'static str,
}

impl ProductInfo {
    /// Check internal consistency of the product descriptor.
    pub fn validate(&self) -> Result<(), String> {
        let fields = [
            ("id", self.id),
            ("display_name", self.display_name),
            ("service_name", self.service_name),
            ("exe_name", self.exe_name),
            ("install_dir", self.install_dir),
            ("spec_ref", self.spec_ref),
            ("requirement_prefix", self.requirement_prefix),
            ("persistence_service", self.persistence_service),
            ("version", self.version),
        ];
        for (name, value) in fields {
            if value.trim().is_empty() {
                return Err(format!("identity field '{name}' must not be empty"));
            }
        }
        if !self.display_name.starts_with("OpenCapture ") {
            return Err("display_name must use OpenCapture branding".into());
        }
        if !self.service_name.starts_with("OpenCapture ") {
            return Err("service_name must use OpenCapture branding".into());
        }
        if self.service_name == self.persistence_service {
            return Err("product service must be distinct from the shared persistence role".into());
        }
        if !self.spec_ref.starts_with("cleanroom-spec/") {
            return Err("spec_ref must point at cleanroom-spec/".into());
        }
        if !self.requirement_prefix.ends_with('-') {
            return Err("requirement_prefix must end with '-'".into());
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "display_name": self.display_name,
            "service_name": self.service_name,
            "exe_name": self.exe_name,
            "install_dir": self.install_dir,
            "spec_ref": self.spec_ref,
            "requirement_prefix": self.requirement_prefix,
            "persistence_service": self.persistence_service,
            "version": self.version,
        })
    }
}

/// Canonical product descriptor for OpenCapture Stream.
pub static PRODUCT_INFO: ProductInfo = ProductInfo {
    id: PRODUCT_ID,
    display_name: PRODUCT_NAME,
    service_name: SERVICE_NAME,
    exe_name: EXE_NAME,
    install_dir: INSTALL_DIR,
    spec_ref: SPEC_REF,
    requirement_prefix: REQUIREMENT_PREFIX,
    persistence_service: PERSISTENCE_SERVICE,
    version: VERSION,
};

/// Borrow the canonical product descriptor.
pub fn info() -> &'static ProductInfo {
    &PRODUCT_INFO
}

/// Human-readable version line (LV-ID-01): own product and own crate version only.
pub fn version_string() -> String {
    format!("{} {}", PRODUCT_INFO.display_name, PRODUCT_INFO.version)
}

pub fn version_json() -> Value {
    json!({
        "id": PRODUCT_ID,
        "name": PRODUCT_NAME,
        "version": VERSION,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_identity_uses_own_branding_and_manifest_values() {
        let p = info();
        assert!(p.validate().is_ok());
        assert_eq!(p.id, "stream");
        assert_eq!(p.display_name, "OpenCapture Stream");
        assert_eq!(p.service_name, "OpenCapture Stream Service");
        assert_eq!(p.exe_name, "ocstream.exe");
        assert_eq!(p.install_dir, "Stream Server");
        assert_eq!(p.requirement_prefix, "LV-");
        assert_eq!(p.spec_ref, "cleanroom-spec/50-livestream-3.1.7-spec.md");
        assert_eq!(p.persistence_service, "OpenCapture Persistence Service");
        assert_eq!(p.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(PERSISTENCE_SERVICE, "OpenCapture Persistence Service");
        // Suite invariant: the product service name is never the shared persistence role.
        assert_ne!(p.service_name, p.persistence_service);
        assert!(p.display_name.starts_with("OpenCapture "));
        assert!(p.exe_name.ends_with(".exe"));
    }

    #[test]
    fn version_output_reports_own_version_only() {
        let line = version_string();
        assert_eq!(
            line,
            format!("OpenCapture Stream {}", env!("CARGO_PKG_VERSION"))
        );
        assert!(line.starts_with("OpenCapture Stream "));
        let v = version_json();
        assert_eq!(v["id"], "stream");
        assert_eq!(v["name"], "OpenCapture Stream");
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn identity_json_and_validation_failures() {
        let v = info().to_json();
        assert_eq!(v["display_name"], "OpenCapture Stream");
        assert_eq!(v["install_dir"], "Stream Server");
        assert_eq!(v["persistence_service"], "OpenCapture Persistence Service");

        let mut bad = *info();
        bad.display_name = "Other Product";
        assert!(bad.validate().is_err());

        let mut bad_service = *info();
        bad_service.service_name = PERSISTENCE_SERVICE;
        assert!(bad_service.validate().is_err());

        let mut empty = *info();
        empty.install_dir = " ";
        assert!(empty.validate().is_err());
    }
}
