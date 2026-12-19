//! User store, recovered password hashing and REST API token permissions.
//!
//! The REST token check mirrors the studied workflow: an optional setting
//! (`require_api_token`, or env `OCSTREAM_REQUIRE_API_TOKEN=1`) makes every
//! `/api` request carry a `token` header whose value is the GUID of a stored
//! user holding the `ApiAccess` permission. Missing, malformed, unknown or
//! unprivileged tokens get HTTP 401 with the exact body
//! [`UNAUTHORIZED_BODY`].
//!
//! Passwords are stored as `base64(salt24) + ":" + base64(PBKDF2-HMAC-SHA1(
//! password, salt, 1000 iterations, 20 bytes))`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Exact plain-text body of a denied REST request.
pub const UNAUTHORIZED_BODY: &str =
    "Unauthorized. To get authorization, see <host>:18000/Help";
/// Environment variable forcing REST token auth on when set to 1/true/yes/on.
pub const REQUIRE_API_TOKEN_ENV: &str = "OCSTREAM_REQUIRE_API_TOKEN";
/// Permission required on the token user for REST access.
pub const PERMISSION_API_ACCESS: &str = "ApiAccess";
pub const ROLE_ADMINISTRATOR: &str = "Administrator";
pub const ROLE_OPERATOR: &str = "Operator";
pub const ROLE_VIEWER: &str = "Viewer";

pub const PBKDF2_ITERATIONS: u32 = 1000;
pub const PASSWORD_HASH_BYTES: usize = 20;
pub const PASSWORD_SALT_BYTES: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserError {
    InvalidInput(String),
    DuplicateName(String),
}

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UserError::InvalidInput(message) => f.write_str(message),
            UserError::DuplicateName(name) => write!(f, "A user named '{name}' already exists"),
        }
    }
}

impl std::error::Error for UserError {}

/// Optional REST authentication settings persisted in the state document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthSettings {
    pub require_api_token: bool,
}

impl AuthSettings {
    pub fn to_json(&self) -> Value {
        json!({ "require_api_token": self.require_api_token })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "auth must be a JSON object".to_string())?;
        let require_api_token = match obj.get("require_api_token") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err("auth.require_api_token must be a boolean".into()),
        };
        Ok(Self { require_api_token })
    }
}

/// Parse a boolean env flag (`1`, `true`, `yes`, `on`, case-insensitive).
pub fn parse_env_flag(value: Option<&str>) -> bool {
    matches!(
        value.map(|text| text.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Whether `OCSTREAM_REQUIRE_API_TOKEN` currently forces token auth on.
pub fn env_require_api_token() -> bool {
    parse_env_flag(std::env::var(REQUIRE_API_TOKEN_ENV).ok().as_deref())
}

/// Strict GUID parser: 8-4-4-4-12 hex digits; returns the canonical lowercase
/// form used as user identifiers.
pub fn parse_guid(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let lengths = [8usize, 4, 4, 4, 12];
    for (part, expected) in parts.iter().zip(lengths.iter()) {
        if part.len() != *expected || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    Some(trimmed.to_ascii_lowercase())
}

static GUID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generate a random-looking version-4 GUID string without external RNG crates.
pub fn generate_guid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let pid = u128::from(std::process::id());
    let counter = u128::from(GUID_COUNTER.fetch_add(1, Ordering::Relaxed));
    let mixed = nanos
        ^ (pid << 96)
        ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ nanos.rotate_left(37);
    let a = (mixed & 0xffff_ffff) as u32;
    let b = ((mixed >> 32) & 0xffff) as u16;
    let c = (((mixed >> 48) & 0x0fff) as u16) | 0x4000;
    let d = (((mixed >> 60) & 0x3fff) as u16) | 0x8000;
    let e = ((mixed >> 74) & 0xffff_ffff_ffff) as u64;
    format!("{a:08x}-{b:04x}-{c:04x}-{d:04x}-{e:012x}")
}

fn random_salt() -> [u8; PASSWORD_SALT_BYTES] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let pid = u128::from(std::process::id());
    let counter = u128::from(GUID_COUNTER.fetch_add(1, Ordering::Relaxed));
    let mut seed = Vec::new();
    seed.extend_from_slice(&nanos.to_be_bytes());
    seed.extend_from_slice(&pid.to_be_bytes());
    seed.extend_from_slice(&counter.to_be_bytes());
    seed.extend_from_slice(&GUID_COUNTER.load(Ordering::Relaxed).to_be_bytes());
    let first = crate::ws::sha1(&seed);
    let mut second_input = seed.clone();
    second_input.extend_from_slice(b"ocstream-salt");
    let second = crate::ws::sha1(&second_input);
    let mut salt = [0u8; PASSWORD_SALT_BYTES];
    salt[..20].copy_from_slice(&first);
    salt[20..].copy_from_slice(&second[..4]);
    salt
}

/// HMAC-SHA1 (RFC 2104) using the crate's std-only SHA-1.
pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let hash = crate::ws::sha1(key);
        block[..20].copy_from_slice(&hash);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; BLOCK];
    let mut outer_pad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        inner_pad[i] ^= block[i];
        outer_pad[i] ^= block[i];
    }
    let mut inner = Vec::with_capacity(BLOCK + data.len());
    inner.extend_from_slice(&inner_pad);
    inner.extend_from_slice(data);
    let inner_hash = crate::ws::sha1(&inner);
    let mut outer = Vec::with_capacity(BLOCK + 20);
    outer.extend_from_slice(&outer_pad);
    outer.extend_from_slice(&inner_hash);
    crate::ws::sha1(&outer)
}

/// PBKDF2-HMAC-SHA1 key derivation.
pub fn pbkdf2_hmac_sha1(password: &[u8], salt: &[u8], iterations: u32, dk_len: usize) -> Vec<u8> {
    let iterations = iterations.max(1);
    let mut out = Vec::with_capacity(dk_len);
    let mut block_index: u32 = 1;
    while out.len() < dk_len {
        let mut salt_block = salt.to_vec();
        salt_block.extend_from_slice(&block_index.to_be_bytes());
        let mut u = hmac_sha1(password, &salt_block);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha1(password, &u);
            for i in 0..20 {
                t[i] ^= u[i];
            }
        }
        out.extend_from_slice(&t);
        block_index = block_index.wrapping_add(1);
    }
    out.truncate(dk_len);
    out
}

/// `base64(salt) + ":" + base64(PBKDF2-HMAC-SHA1(password, salt, 1000, 20))`.
pub fn hash_password(password: &str, salt: &[u8]) -> String {
    let derived = pbkdf2_hmac_sha1(
        password.as_bytes(),
        salt,
        PBKDF2_ITERATIONS,
        PASSWORD_HASH_BYTES,
    );
    format!(
        "{}:{}",
        crate::cred_store::base64_encode(salt),
        crate::cred_store::base64_encode(&derived)
    )
}

/// Verify a password against the stored `salt:hash` form.
pub fn verify_password(password: &str, stored: &str) -> bool {
    let Some((salt_b64, hash_b64)) = stored.split_once(':') else {
        return false;
    };
    let Ok(salt) = crate::cred_store::base64_decode(salt_b64) else {
        return false;
    };
    let Ok(expected) = crate::cred_store::base64_decode(hash_b64) else {
        return false;
    };
    if expected.is_empty() {
        return false;
    }
    let derived = pbkdf2_hmac_sha1(
        password.as_bytes(),
        &salt,
        PBKDF2_ITERATIONS,
        expected.len(),
    );
    derived.len() == expected.len()
        && derived
            .iter()
            .zip(expected.iter())
            .all(|(a, b)| a == b)
}

/// Canonical role name; unknown roles fall back to `Administrator` (the
/// studied `Enum.TryParse` else default behaviour).
pub fn canonical_role(role: Option<&str>) -> String {
    match role.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
        Some("operator") => ROLE_OPERATOR.to_string(),
        Some("viewer") => ROLE_VIEWER.to_string(),
        Some("administrator" | "admin") | None | Some("") => ROLE_ADMINISTRATOR.to_string(),
        Some(_) => ROLE_ADMINISTRATOR.to_string(),
    }
}

/// Default permissions granted to a role. Only `Administrator` carries
/// `ApiAccess`; custom permissions can be supplied explicitly on user creation.
pub fn permissions_for_role(role: &str) -> Vec<String> {
    match role {
        ROLE_ADMINISTRATOR => vec![
            PERMISSION_API_ACCESS.to_string(),
            "ManageChannels".to_string(),
            "ManageConfiguration".to_string(),
            "ManageUsers".to_string(),
        ],
        ROLE_OPERATOR => vec!["ManageChannels".to_string()],
        _ => Vec::new(),
    }
}

/// One stored user. `identifier` is a GUID string; `token` headers carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub identifier: String,
    pub name: String,
    pub description: String,
    pub role: String,
    pub permissions: Vec<String>,
    pub password_hash: String,
}

impl User {
    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|item| item == permission)
    }

    /// Public JSON shape (never includes the password hash).
    pub fn to_json(&self) -> Value {
        json!({
            "identifier": self.identifier,
            "id": self.identifier,
            "name": self.name,
            "description": self.description,
            "role": self.role,
            "permissions": self.permissions,
        })
    }

    pub fn to_persist_json(&self) -> Value {
        json!({
            "identifier": self.identifier,
            "name": self.name,
            "description": self.description,
            "role": self.role,
            "permissions": self.permissions,
            "password_hash": self.password_hash,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "user must be a JSON object".to_string())?;
        let identifier = match obj.get("identifier") {
            Some(Value::String(text)) => parse_guid(text)
                .ok_or_else(|| format!("user.identifier is not a valid GUID: '{text}'"))?,
            _ => return Err("user.identifier is required".into()),
        };
        let name = match obj.get("name") {
            Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
            _ => return Err("user.name is required".into()),
        };
        let description = match obj.get("description") {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        let role = match obj.get("role") {
            Some(Value::String(text)) if !text.trim().is_empty() => canonical_role(Some(text)),
            _ => canonical_role(Some(&description)),
        };
        let permissions = match obj.get("permissions") {
            None | Some(Value::Null) => permissions_for_role(&role),
            Some(Value::Array(items)) => {
                let mut list = Vec::new();
                for item in items {
                    let Some(text) = item.as_str() else {
                        return Err("user.permissions must contain strings".into());
                    };
                    let text = text.trim();
                    if text.is_empty() {
                        return Err("user.permissions must not contain empty values".into());
                    }
                    if !list.iter().any(|existing| existing == text) {
                        list.push(text.to_string());
                    }
                }
                list
            }
            Some(_) => return Err("user.permissions must be an array".into()),
        };
        let password_hash = match obj.get("password_hash") {
            Some(Value::String(text)) => text.clone(),
            _ => return Err("user.password_hash is required".into()),
        };
        Ok(Self {
            identifier,
            name,
            description: if description.is_empty() { role.clone() } else { description },
            role,
            permissions,
            password_hash,
        })
    }
}

/// Result of checking a REST `token` header against the user store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenAuth<'a> {
    Authorized(&'a User),
    MissingPermission(&'a User),
    UnknownToken,
    MalformedToken,
}

/// In-memory user collection persisted in the state document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserStore {
    users: Vec<User>,
}

impl UserStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> &[User] {
        &self.users
    }

    pub fn len(&self) -> usize {
        self.users.len()
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
    }

    pub fn get(&self, identifier: &str) -> Option<&User> {
        let wanted = parse_guid(identifier)?;
        self.users
            .iter()
            .find(|user| user.identifier == wanted)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&User> {
        let wanted = name.trim();
        self.users.iter().find(|user| user.name == wanted)
    }

    /// Create a user with a freshly hashed password and random GUID.
    pub fn create(
        &mut self,
        name: &str,
        password: &str,
        role: Option<&str>,
        permissions: Option<Vec<String>>,
    ) -> Result<User, UserError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(UserError::InvalidInput("User name required.".into()));
        }
        if password.is_empty() {
            return Err(UserError::InvalidInput("Password required.".into()));
        }
        if self.find_by_name(name).is_some() {
            return Err(UserError::DuplicateName(name.to_string()));
        }
        let permissions: Vec<String> = match permissions {
            Some(list) => {
                let mut clean = Vec::new();
                for permission in list {
                    let permission = permission.trim().to_string();
                    if permission.is_empty() {
                        return Err(UserError::InvalidInput(
                            "permissions must not contain empty values".into(),
                        ));
                    }
                    if !clean.iter().any(|item| item == &permission) {
                        clean.push(permission);
                    }
                }
                clean
            }
            None => permissions_for_role(&canonical_role(role)),
        };
        let role = canonical_role(role);
        let salt = random_salt();
        let user = User {
            identifier: generate_guid(),
            name: name.to_string(),
            description: role.clone(),
            role,
            permissions,
            password_hash: hash_password(password, &salt),
        };
        self.users.push(user.clone());
        Ok(user)
    }

    /// Check a `token` header value: must be a valid GUID of a stored user with
    /// the `ApiAccess` permission.
    pub fn authorize_token(&self, token: &str) -> TokenAuth<'_> {
        let Some(identifier) = parse_guid(token) else {
            return TokenAuth::MalformedToken;
        };
        let Some(user) = self
            .users
            .iter()
            .find(|user| user.identifier == identifier)
        else {
            return TokenAuth::UnknownToken;
        };
        if user.has_permission(PERMISSION_API_ACCESS) {
            TokenAuth::Authorized(user)
        } else {
            TokenAuth::MissingPermission(user)
        }
    }

    pub fn snapshot_json(&self) -> Value {
        Value::Array(self.users.iter().map(User::to_persist_json).collect())
    }

    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let items = value
            .as_array()
            .ok_or_else(|| "users must be an array".to_string())?;
        let mut users: Vec<User> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let user = User::from_json(item).map_err(|err| format!("users[{index}]: {err}"))?;
            if users.iter().any(|existing| existing.identifier == user.identifier) {
                return Err(format!("users[{index}]: duplicate identifier {}", user.identifier));
            }
            if users.iter().any(|existing| existing.name == user.name) {
                return Err(format!("users[{index}]: duplicate name '{}'", user.name));
            }
            users.push(user);
        }
        Ok(Self { users })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_hmac_sha1_matches_rfc6070_vectors() {
        // RFC 6070 test vectors for PBKDF2-HMAC-SHA1.
        let v1 = pbkdf2_hmac_sha1(b"password", b"salt", 1, 20);
        assert_eq!(
            crate::sigv4::hex_encode(&v1),
            "0c60c80f961f0e71f3a9b524af6012062fe037a6"
        );
        let v2 = pbkdf2_hmac_sha1(b"password", b"salt", 2, 20);
        assert_eq!(
            crate::sigv4::hex_encode(&v2),
            "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"
        );
        let v4096 = pbkdf2_hmac_sha1(b"password", b"salt", 4096, 20);
        assert_eq!(
            crate::sigv4::hex_encode(&v4096),
            "4b007901b765489abead49d926f721d065a429c1"
        );
        // Multi-block output (25 bytes).
        let multi = pbkdf2_hmac_sha1(b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, 25);
        assert_eq!(
            crate::sigv4::hex_encode(&multi),
            "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"
        );
    }

    #[test]
    fn password_hash_format_is_salt_colon_pbkdf2_and_verifies() {
        let salt = [7u8; PASSWORD_SALT_BYTES];
        let stored = hash_password("live!", &salt);
        let (salt_b64, hash_b64) = stored.split_once(':').expect("salt:hash");
        assert_eq!(crate::cred_store::base64_decode(salt_b64).unwrap(), salt);
        assert_eq!(crate::cred_store::base64_decode(hash_b64).unwrap().len(), 20);
        assert!(verify_password("live!", &stored));
        assert!(!verify_password("wrong", &stored));
        assert!(!verify_password("live!", "not-a-hash"));
        assert!(stored != hash_password("live!", &[8u8; PASSWORD_SALT_BYTES]));

        let mut store = UserStore::new();
        let user = store.create("admin", "live!", None, None).unwrap();
        assert_eq!(user.role, ROLE_ADMINISTRATOR);
        assert!(user.has_permission(PERMISSION_API_ACCESS));
        assert!(verify_password("live!", &user.password_hash));
        assert!(parse_guid(&user.identifier).is_some());
        assert_ne!(user.identifier, generate_guid());
    }

    #[test]
    fn guid_parse_and_generation() {
        assert_eq!(
            parse_guid(" 3F2504E0-4F89-41D3-9A0C-0305E82C3301 ").as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301")
        );
        for bad in [
            "",
            "not-a-guid",
            "3f2504e0-4f89-41d3-9a0c-0305e82c330",
            "3f2504e0-4f89-41d3-9a0c-0305e82c33011",
            "3f2504e0-4f89-41d3-9a0c-0305e82c33zz",
            "3f2504e04f8941d39a0c0305e82c3301",
        ] {
            assert!(parse_guid(bad).is_none(), "{bad:?}");
        }
        let mut seen = Vec::new();
        for _ in 0..20 {
            let guid = generate_guid();
            assert!(parse_guid(&guid).is_some(), "{guid}");
            assert!(!seen.contains(&guid));
            // version 4 nibble and RFC 4122 variant bits.
            assert_eq!(&guid[14..15], "4");
            assert!(matches!(&guid[19..20], "8" | "9" | "a" | "b"), "{guid}");
            seen.push(guid);
        }
    }

    #[test]
    fn user_store_permissions_token_checks_and_snapshot_roundtrip() {
        let mut store = UserStore::new();
        let admin = store.create("admin", "live!", None, None).unwrap();
        let viewer = store.create("viewer", "pw", Some("Viewer"), None).unwrap();
        let custom = store
            .create("api", "pw2", Some("Operator"), Some(vec!["ApiAccess".into()]))
            .unwrap();
        assert!(matches!(
            store.create("ADMIN", "x", None, None),
            Ok(_) // names are case-sensitive; "ADMIN" is a distinct user
        ));
        assert!(matches!(
            store.create("admin", "x", None, None),
            Err(UserError::DuplicateName(_))
        ));
        assert!(matches!(
            store.create("  ", "x", None, None),
            Err(UserError::InvalidInput(_))
        ));
        assert!(matches!(
            store.create("nopass", "", None, None),
            Err(UserError::InvalidInput(_))
        ));
        assert_eq!(store.len(), 4);

        assert!(matches!(store.authorize_token(&admin.identifier), TokenAuth::Authorized(u) if u.name == "admin"));
        assert!(matches!(store.authorize_token(&admin.identifier.to_uppercase()), TokenAuth::Authorized(_)));
        assert!(matches!(store.authorize_token(&custom.identifier), TokenAuth::Authorized(u) if u.name == "api"));
        assert!(matches!(store.authorize_token(&viewer.identifier), TokenAuth::MissingPermission(u) if u.name == "viewer"));
        assert_eq!(store.authorize_token("not-a-guid"), TokenAuth::MalformedToken);
        assert_eq!(
            store.authorize_token("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            TokenAuth::UnknownToken
        );

        let snapshot = store.snapshot_json();
        let restored = UserStore::from_snapshot_json(&snapshot).unwrap();
        assert_eq!(restored, store);
        assert!(snapshot.to_string().contains("password_hash"));
        assert!(!admin.to_json().to_string().contains("password"));
        assert!(UserStore::from_snapshot_json(&json!([{"identifier": "bad"}])).is_err());
    }

    #[test]
    fn auth_settings_and_env_flag_parsing() {
        assert!(!parse_env_flag(None));
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(parse_env_flag(Some(on)), "{on}");
        }
        for off in ["", "0", "false", "no", "off", "2"] {
            assert!(!parse_env_flag(Some(off)), "{off}");
        }
        assert_eq!(AuthSettings::default(), AuthSettings { require_api_token: false });
        let parsed = AuthSettings::from_json(&json!({"require_api_token": true})).unwrap();
        assert!(parsed.require_api_token);
        assert_eq!(parsed.to_json(), json!({"require_api_token": true}));
        assert!(AuthSettings::from_json(&json!({"require_api_token": "yes"})).is_err());
        assert!(AuthSettings::from_json(&json!([])).is_err());
        assert_eq!(
            UNAUTHORIZED_BODY,
            "Unauthorized. To get authorization, see <host>:18000/Help"
        );
    }
}
