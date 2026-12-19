//! S3 Push / Deploy state machine and HTTP transport (LV-OUT-01, LV-Q-05).
//!
//! [`S3PushState`] models the observed S3 push behaviour: the object key is
//! `s3Path + fileName`, uploads are retried up to `max_attempts`, and streaming
//! completion is detected from the manifest content (`.m3u8` with
//! `#EXT-X-ENDLIST`, `.mpd` with closing `</MPD>`).
//!
//! [`put_object`] performs the real HTTP `PUT` for a path-style S3-compatible
//! URL (`endpoint/bucket/key`), signed with AWS Signature Version 4
//! ([`crate::sigv4`]).
//!
//! * `http://` endpoints use the built-in plain `TcpStream` HTTP/1.1 client.
//! * `https://` endpoints use the same signed request bytes over a `rustls`
//!   TLS session with real certificate-chain and hostname verification. The
//!   trust store combines the platform's public roots
//!   (`rustls-native-certs`) with an optional extra CA bundle in PEM format
//!   named by the `OCSTREAM_TLS_CA_FILE` environment variable. Certificate,
//!   hostname and handshake failures are returned as clear
//!   [`PushError::Transport`] errors; a missing/invalid CA file is a
//!   [`PushError::Validation`] error reported before any connection attempt.

use std::fmt;
use std::fs;
use std::io::{BufReader, Cursor, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{json, Value};

use crate::outputs::S3OutputConfig;
use crate::sigv4::{self, SigningInput};

/// Environment variable naming an additional CA certificate bundle (PEM) to
/// trust for outbound `https://` S3 push requests. The bundle is added on top
/// of the platform root store (default public roots remain trusted).
pub const TLS_CA_FILE_ENV: &str = "OCSTREAM_TLS_CA_FILE";
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
/// Connect/read/write timeout for one built-in HTTP push request.
pub const PUSH_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum response bytes read from the push target.
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// Maximum local file size accepted through the `path` push source.
pub const MAX_PUSH_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3PushState {
    pub bucket: String,
    /// Normalized prefix: empty or ending in `/`.
    pub s3_path: String,
    pub max_attempts: u32,
    pub uploaded: Vec<String>,
    /// Per-file attempt counters (file name -> attempts).
    pub attempts: Vec<(String, u32)>,
    pub failed: Vec<String>,
    pub manifest_complete: bool,
}

impl S3PushState {
    pub fn new(bucket: &str, s3_path: &str) -> Self {
        let mut prefix = s3_path.trim().to_string();
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        Self {
            bucket: bucket.to_string(),
            s3_path: prefix,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            uploaded: Vec::new(),
            attempts: Vec::new(),
            failed: Vec::new(),
            manifest_complete: false,
        }
    }

    pub fn with_max_attempts(mut self, n: u32) -> Self {
        self.max_attempts = n.max(1);
        self
    }

    /// Object key: `s3Path + fileName`.
    pub fn object_key(&self, file_name: &str) -> String {
        format!("{}{}", self.s3_path, file_name)
    }

    fn bump(&mut self, file_name: &str) -> u32 {
        if let Some(e) = self.attempts.iter_mut().find(|(f, _)| f == file_name) {
            e.1 += 1;
            e.1
        } else {
            self.attempts.push((file_name.to_string(), 1));
            1
        }
    }

    /// Record a successful upload (idempotent on the uploaded list).
    pub fn upload_ok(&mut self, file_name: &str) {
        self.bump(file_name);
        if !self.uploaded.iter().any(|f| f == file_name) {
            self.uploaded.push(file_name.to_string());
        }
        self.failed.retain(|f| f != file_name);
    }

    /// Record a failed upload; returns `true` when another attempt is allowed.
    pub fn upload_failed(&mut self, file_name: &str) -> bool {
        let n = self.bump(file_name);
        if n >= self.max_attempts {
            if !self.failed.iter().any(|f| f == file_name) {
                self.failed.push(file_name.to_string());
            }
            false
        } else {
            true
        }
    }

    /// Observe a manifest's content; sets `manifest_complete` for finished HLS/DASH manifests.
    pub fn observe_manifest(&mut self, file_name: &str, content: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        if lower.ends_with(".m3u8") && content.contains("#EXT-X-ENDLIST") {
            self.manifest_complete = true;
        } else if lower.ends_with(".mpd") && content.contains("</MPD>") {
            self.manifest_complete = true;
        }
        self.manifest_complete
    }

    pub fn is_complete(&self) -> bool {
        self.manifest_complete
    }

    pub fn to_json(&self) -> Value {
        json!({
            "bucket": self.bucket,
            "s3Path": self.s3_path,
            "maxAttempts": self.max_attempts,
            "uploaded": self.uploaded,
            "attempts": self.attempts.iter().map(|(f, n)| json!({"file": f, "attempts": n})).collect::<Vec<_>>(),
            "failed": self.failed,
            "manifestComplete": self.manifest_complete,
        })
    }
}

/* ------------------------------------------------------------------------- */
/* HTTP push transport (path-style, AWS SigV4)                               */
/* ------------------------------------------------------------------------- */

/// Failure classes for the built-in S3-compatible HTTP push client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    /// Request/configuration problem detected before or during preparation
    /// (maps to HTTP 400 in the JSON API).
    Validation(String),
    /// Endpoint scheme is not supported by the built-in client (retained for
    /// API compatibility; unknown schemes are reported as [`PushError::Validation`]).
    UnsupportedScheme(String),
    /// DNS, TCP connect, timeout or I/O failure talking to the endpoint.
    Transport(String),
    /// A malformed or truncated HTTP response from the endpoint.
    Protocol(String),
    /// The endpoint answered with a non-2xx status.
    HttpStatus { status: u16, body: String },
}

impl PushError {
    /// `true` when the caller supplied an invalid request/configuration value.
    pub fn is_validation(&self) -> bool {
        matches!(
            self,
            PushError::Validation(_) | PushError::UnsupportedScheme(_)
        )
    }
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PushError::Validation(message) => f.write_str(message),
            PushError::UnsupportedScheme(message) => f.write_str(message),
            PushError::Transport(message) => write!(f, "push transport error: {message}"),
            PushError::Protocol(message) => write!(f, "push protocol error: {message}"),
            PushError::HttpStatus { status, body } => {
                if body.is_empty() {
                    write!(f, "push target returned HTTP {status}")
                } else {
                    write!(f, "push target returned HTTP {status}: {body}")
                }
            }
        }
    }
}

impl std::error::Error for PushError {}

/// Result of one successful (2xx) SigV4-signed `PUT` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpPushResult {
    pub region: String,
    pub key: String,
    pub url: String,
    pub host: String,
    pub canonical_uri: String,
    pub status: u16,
    pub bytes_sent: usize,
    pub payload_sha256: String,
    pub amz_date: String,
    pub authorization: String,
    pub etag: Option<String>,
    pub response_body: String,
}

impl HttpPushResult {
    pub fn to_json(&self) -> Value {
        json!({
            "region": self.region,
            "key": self.key,
            "url": self.url,
            "host": self.host,
            "status": self.status,
            "bytes_sent": self.bytes_sent,
            "payload_sha256": self.payload_sha256,
            "amz_date": self.amz_date,
            "authorization": self.authorization,
            "etag": self.etag,
            "response_body": self.response_body,
        })
    }
}

/// Validate an object key or relative file name: non-empty, no control
/// characters, no backslash, no leading `/`, and no empty/`.`/`..` segments.
pub fn validate_object_key(key: &str) -> Result<String, String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("object key must not be empty".into());
    }
    if trimmed.len() > 1024 {
        return Err("object key must be at most 1024 characters".into());
    }
    if trimmed.starts_with('/') {
        return Err("object key must not start with '/'".into());
    }
    if trimmed.contains('\\') {
        return Err("object key must not contain '\\'".into());
    }
    if trimmed.chars().any(|ch| ch.is_control()) {
        return Err("object key must not contain control characters".into());
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err("object key must not contain empty, '.' or '..' path segments".into());
        }
    }
    Ok(trimmed.to_string())
}

struct EndpointParts {
    /// `http` or `https`.
    scheme: &'static str,
    authority: String,
    connect_addr: String,
    /// Host name (no brackets or port) passed to TLS SNI / hostname checks.
    tls_host: String,
    base_path_segments: Vec<String>,
}

fn parse_http_endpoint(endpoint: &str) -> Result<EndpointParts, PushError> {
    let (scheme, rest, default_port) = if let Some(rest) = endpoint.strip_prefix("http://") {
        ("http", rest, 80u16)
    } else if let Some(rest) = endpoint.strip_prefix("https://") {
        ("https", rest, 443u16)
    } else {
        return Err(PushError::Validation(
            "outputs.endpoint must start with lowercase http:// or https://".into(),
        ));
    };
    if rest.is_empty()
        || rest
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(PushError::Validation(
            "outputs.endpoint must include a host and no whitespace/control characters".into(),
        ));
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(PushError::Validation(
            "outputs.endpoint must not contain a query string or fragment".into(),
        ));
    }
    let authority = rest.split('/').next().unwrap_or("").to_string();
    if authority.is_empty() || authority.starts_with(':') {
        return Err(PushError::Validation(
            "outputs.endpoint must include a host".into(),
        ));
    }
    let (connect_addr, tls_host) = if authority.starts_with('[') {
        match authority.find(']') {
            Some(close) if authority[close + 1..].starts_with(':') => {
                (authority.clone(), authority[1..close].to_string())
            }
            Some(close) if close + 1 == authority.len() => (
                format!("{authority}:{default_port}"),
                authority[1..close].to_string(),
            ),
            _ => {
                return Err(PushError::Validation(
                    "outputs.endpoint has an invalid IPv6 authority".into(),
                ))
            }
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.is_empty() || port.is_empty() {
            return Err(PushError::Validation(
                "outputs.endpoint has an empty port".into(),
            ));
        }
        (authority.clone(), host.to_string())
    } else {
        (format!("{authority}:{default_port}"), authority.clone())
    };
    let path = &rest[authority.len()..];
    let base_path_segments: Vec<String> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| segment.to_string())
        .collect();
    Ok(EndpointParts {
        scheme,
        authority,
        connect_addr,
        tls_host,
        base_path_segments,
    })
}

/// Build the path-style canonical URI (`/bucket/key`, optionally below an
/// endpoint path prefix) with each segment AWS URI-encoded.
pub fn build_canonical_uri(
    bucket: &str,
    key: &str,
    base_path_segments: &[String],
) -> Result<String, PushError> {
    let bucket = bucket.trim();
    if bucket.is_empty() {
        return Err(PushError::Validation(
            "outputs.bucket must not be empty".into(),
        ));
    }
    if bucket.contains('/') || bucket.contains('\\') || bucket.chars().any(|ch| ch.is_control()) {
        return Err(PushError::Validation(
            "outputs.bucket contains invalid characters".into(),
        ));
    }
    let key = validate_object_key(key).map_err(PushError::Validation)?;
    let mut uri = String::new();
    for segment in base_path_segments {
        uri.push('/');
        uri.push_str(&sigv4::uri_encode(segment, true));
    }
    uri.push('/');
    uri.push_str(&sigv4::uri_encode(bucket, true));
    for segment in key.split('/') {
        uri.push('/');
        uri.push_str(&sigv4::uri_encode(segment, true));
    }
    Ok(uri)
}

/// Perform one SigV4-signed path-style `PUT` of `body` to
/// `endpoint/bucket/key` using a plain `TcpStream` HTTP/1.1 client.
pub fn put_object(
    config: &S3OutputConfig,
    key: &str,
    body: &[u8],
) -> Result<HttpPushResult, PushError> {
    put_object_with_headers(config, key, body, &[])
}

/// Content-Type used for uploaded manifests.
pub fn manifest_content_type(key: &str) -> Option<&'static str> {
    let lower = key.to_ascii_lowercase();
    if lower.ends_with(".m3u8") {
        Some("application/vnd.apple.mpegurl")
    } else if lower.ends_with(".mpd") {
        Some("application/dash+xml")
    } else {
        None
    }
}

/// Push a manifest (optionally stored-gzip compressed) with the recovered
/// `Content-Type` header and `Content-Encoding: gzip`. Both headers participate
/// in SigV4 signing.
pub fn put_manifest(
    config: &S3OutputConfig,
    key: &str,
    body: &[u8],
    compress: bool,
) -> Result<HttpPushResult, PushError> {
    let payload = if compress { crate::gzip::gzip_stored(body) } else { body.to_vec() };
    let mut extra: Vec<(&str, &str)> = Vec::new();
    if let Some(ct) = manifest_content_type(key) {
        extra.push(("content-type", ct));
    }
    if compress {
        extra.push(("content-encoding", "gzip"));
    }
    put_object_with_headers(config, key, &payload, &extra)
}

/// Perform one SigV4-signed path-style `PUT` with additional signed headers.
pub fn put_object_with_headers(
    config: &S3OutputConfig,
    key: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> Result<HttpPushResult, PushError> {
    config
        .validate()
        .map_err(|err| PushError::Validation(err.to_string()))?;
    let parts = parse_http_endpoint(config.endpoint.trim())?;
    let canonical_uri = build_canonical_uri(&config.bucket, key, &parts.base_path_segments)?;
    let key = validate_object_key(key).map_err(PushError::Validation)?;
    let host_header = parts.authority.to_ascii_lowercase();
    let region = config.region.trim().to_string();
    let payload_sha256 = sigv4::hex_encode(&sigv4::sha256(body));
    let (amz_date, _) = sigv4::now_amz_dates();
    let mut signing = SigningInput::s3_put(
        &host_header,
        &canonical_uri,
        config.access_key.trim(),
        &config.secret_key,
        &region,
        &payload_sha256,
        &amz_date,
    );
    for (name, value) in extra_headers {
        signing
            .extra_headers
            .push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    let signed = sigv4::sign_request(&signing);
    let extra_lines: String = extra_headers
        .iter()
        .map(|(n, v)| format!("{}: {v}\r\n", n.trim()))
        .collect();

    let head = format!(
        "PUT {canonical_uri} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         {extra_lines}Authorization: {}\r\n\
         x-amz-content-sha256: {payload_sha256}\r\n\
         x-amz-date: {amz_date}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         User-Agent: ocstream/{}\r\n\
         \r\n",
        signed.authorization,
        body.len(),
        env!("CARGO_PKG_VERSION")
    );

    // For https endpoints build the verified TLS client before connecting so a
    // broken custom CA file is reported as a validation error immediately.
    let tls_config = if parts.scheme == "https" {
        let ca_file = tls_ca_file_path();
        Some(build_tls_client_config(ca_file.as_deref())?)
    } else {
        None
    };

    let tcp = connect_endpoint(&parts.connect_addr)?;

    let raw_response = if let Some(config) = tls_config {
        let server_name = ServerName::try_from(parts.tls_host.clone()).map_err(|err| {
            PushError::Transport(format!(
                "TLS: invalid server name '{}' for {}: {err}",
                parts.tls_host, parts.authority
            ))
        })?;
        let connection = ClientConnection::new(config, server_name).map_err(|err| {
            PushError::Transport(format!(
                "TLS setup failed for {}: {err}",
                parts.authority
            ))
        })?;
        let mut stream = StreamOwned::new(connection, tcp);
        if let Err(err) = stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(body))
            .and_then(|_| stream.flush())
        {
            if stream.conn.is_handshaking() || looks_like_tls_error(&err.to_string()) {
                return Err(classify_tls_error(
                    &parts.authority,
                    &parts.tls_host,
                    &err.to_string(),
                ));
            }
            return Err(PushError::Transport(format!("cannot send request: {err}")));
        }
        match read_http_response_bytes(&mut stream) {
            Ok(raw) => raw,
            Err(ResponseReadError::TooLarge(limit)) => {
                return Err(PushError::Protocol(format!(
                    "push target response exceeds {limit} bytes"
                )))
            }
            Err(ResponseReadError::Timeout) => {
                return Err(PushError::Transport(
                    "timed out waiting for the push target response".into(),
                ))
            }
            Err(ResponseReadError::Io(err)) => {
                let detail = err.to_string();
                if stream.conn.is_handshaking() || looks_like_tls_error(&detail) {
                    return Err(classify_tls_error(
                        &parts.authority,
                        &parts.tls_host,
                        &detail,
                    ));
                }
                return Err(PushError::Transport(format!(
                    "cannot read push target response: {detail}"
                )));
            }
        }
    } else {
        let mut stream = tcp;
        let _ = stream.set_read_timeout(Some(PUSH_TIMEOUT));
        let _ = stream.set_write_timeout(Some(PUSH_TIMEOUT));
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(body))
            .and_then(|_| stream.flush())
            .map_err(|err| PushError::Transport(format!("cannot send request: {err}")))?;
        read_http_response(&mut stream)?
    };

    let response = parse_http_response(&raw_response)?;
    if !(200..300).contains(&response.status) {
        return Err(PushError::HttpStatus {
            status: response.status,
            body: response.body,
        });
    }

    let url = format!("{}://{}{}", parts.scheme, parts.authority, canonical_uri);
    Ok(HttpPushResult {
        region,
        key,
        url,
        host: host_header,
        canonical_uri,
        status: response.status,
        bytes_sent: body.len(),
        payload_sha256,
        amz_date,
        authorization: signed.authorization,
        etag: response.etag,
        response_body: response.body,
    })
}

/// Resolve and connect to `connect_addr` (host:port) with [`PUSH_TIMEOUT`].
fn connect_endpoint(connect_addr: &str) -> Result<TcpStream, PushError> {
    let addresses: Vec<_> = connect_addr
        .to_socket_addrs()
        .map_err(|err| PushError::Transport(format!("cannot resolve {connect_addr}: {err}")))?
        .collect();
    if addresses.is_empty() {
        return Err(PushError::Transport(format!(
            "cannot resolve {connect_addr}: no addresses"
        )));
    }
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, PUSH_TIMEOUT) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(PUSH_TIMEOUT));
                let _ = stream.set_write_timeout(Some(PUSH_TIMEOUT));
                return Ok(stream);
            }
            Err(err) => last_error = Some(err),
        }
    }
    let detail = last_error
        .map(|err| err.to_string())
        .unwrap_or_else(|| "connect failed".into());
    Err(PushError::Transport(format!(
        "cannot connect to {connect_addr}: {detail}"
    )))
}

/// Optional path of the extra CA bundle configured through
/// [`TLS_CA_FILE_ENV`] (blank values are ignored).
pub(crate) fn tls_ca_file_path() -> Option<std::path::PathBuf> {
    std::env::var(TLS_CA_FILE_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
}

/// Build the rustls client configuration used for `https://` pushes: trust
/// the platform native root store plus, when supplied, every PEM certificate
/// in `ca_file`. Returns a [`PushError::Validation`] error when the configured
/// CA file cannot be read or contains no usable certificate.
#[allow(deprecated)]
pub(crate) fn build_tls_client_config(
    ca_file: Option<&Path>,
) -> Result<Arc<ClientConfig>, PushError> {
    let mut roots = RootCertStore::empty();
    // Load the platform trust store first (public roots for real endpoints),
    // caching the parsed native certificates for the process lifetime.
    // Individual malformed platform entries are skipped rather than aborting.
    for cert in native_root_certs() {
        let _ = roots.add(cert.clone());
    }
    if let Some(path) = ca_file {
        let bytes = fs::read(path).map_err(|err| {
            PushError::Validation(format!(
                "cannot read {TLS_CA_FILE_ENV} '{}': {err}",
                path.display()
            ))
        })?;
        let mut reader = BufReader::new(Cursor::new(bytes));
        let mut added = 0usize;
        for cert in rustls_pemfile::certs(&mut reader) {
            let cert = cert.map_err(|err| {
                PushError::Validation(format!(
                    "invalid PEM certificate in {TLS_CA_FILE_ENV} '{}': {err}",
                    path.display()
                ))
            })?;
            roots.add(cert).map_err(|err| {
                PushError::Validation(format!(
                    "invalid CA certificate in {TLS_CA_FILE_ENV} '{}': {err}",
                    path.display()
                ))
            })?;
            added += 1;
        }
        if added == 0 {
            return Err(PushError::Validation(format!(
                "{TLS_CA_FILE_ENV} '{}' contains no CERTIFICATE PEM blocks",
                path.display()
            )));
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| PushError::Validation(format!("cannot initialize TLS client: {err}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Platform trust store certificates loaded once per process.
fn native_root_certs() -> &'static [CertificateDer<'static>] {
    static NATIVE_ROOTS: OnceLock<Vec<CertificateDer<'static>>> = OnceLock::new();
    NATIVE_ROOTS
        .get_or_init(|| rustls_native_certs::load_native_certs().certs)
        .as_slice()
}

pub(crate) fn looks_like_tls_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    [
        "tls",
        "certificate",
        "notvalidforname",
        "unknownissuer",
        "handshake",
        "alert",
        "close_notify",
        "decrypt",
        "signature",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Turn a rustls/IO failure into a clear TLS/hostname error message. Shared
/// with the webhook delivery client ([`crate::webhooks`]).
pub(crate) fn tls_error_detail(authority: &str, host: &str, detail: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("notvalidforname")
        || lower.contains("not valid for name")
        || lower.contains("hostname")
    {
        format!("TLS hostname verification failed for {host} ({authority}): {detail}")
    } else if lower.contains("certificate")
        || lower.contains("unknownissuer")
        || lower.contains("badcertificate")
        || lower.contains("signature")
    {
        format!("TLS certificate verification failed for {host} ({authority}): {detail}")
    } else {
        format!("TLS handshake with {authority} failed: {detail}")
    }
}

/// Turn a rustls/IO failure into a clear TLS/hostname error message.
fn classify_tls_error(authority: &str, host: &str, detail: &str) -> PushError {
    PushError::Transport(tls_error_detail(authority, host, detail))
}

/// Execute one push attempt and record it in `state` (`upload_ok` on 2xx,
/// `upload_failed` otherwise). Manifest content is observed for completion.
pub fn push_file(
    config: &S3OutputConfig,
    state: &mut S3PushState,
    file_name: &str,
    key: &str,
    body: &[u8],
) -> Result<HttpPushResult, PushError> {
    match put_object(config, key, body) {
        Ok(result) => {
            state.upload_ok(file_name);
            if let Ok(text) = std::str::from_utf8(body) {
                state.observe_manifest(file_name, text);
            }
            Ok(result)
        }
        Err(err) => {
            state.upload_failed(file_name);
            Err(err)
        }
    }
}

enum ResponseReadError {
    TooLarge(usize),
    Timeout,
    Io(std::io::Error),
}

fn read_http_response_bytes<R: Read + ?Sized>(
    stream: &mut R,
) -> Result<Vec<u8>, ResponseReadError> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buf.extend_from_slice(&chunk[..read]);
                if buf.len() > MAX_RESPONSE_BYTES {
                    return Err(ResponseReadError::TooLarge(MAX_RESPONSE_BYTES));
                }
                if response_is_complete(&buf) {
                    break;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // Some minimal servers keep the socket open after the
                // Content-Length body; if we already have a complete response
                // accept it, otherwise report the timeout.
                if response_is_complete(&buf) {
                    break;
                }
                return Err(ResponseReadError::Timeout);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
                // TLS peers may close the transport without close_notify after
                // a complete Content-Length response; accept that and record
                // the EOF error otherwise.
                if response_is_complete(&buf) {
                    break;
                }
                return Err(ResponseReadError::Io(err));
            }
            Err(err) => return Err(ResponseReadError::Io(err)),
        }
    }
    Ok(buf)
}

fn read_http_response(stream: &mut TcpStream) -> Result<Vec<u8>, PushError> {
    read_http_response_bytes(stream).map_err(|err| match err {
        ResponseReadError::TooLarge(limit) => PushError::Protocol(format!(
            "push target response exceeds {limit} bytes"
        )),
        ResponseReadError::Timeout => {
            PushError::Transport("timed out waiting for the push target response".into())
        }
        ResponseReadError::Io(err) => {
            PushError::Transport(format!("cannot read push target response: {err}"))
        }
    })
}

fn response_is_complete(buf: &[u8]) -> bool {
    let Some(header_end) = buf.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    for line in head.split("\r\n").skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(length) = value.trim().parse::<usize>() {
                    return buf.len() >= header_end + 4 + length;
                }
            }
        }
    }
    false
}

struct ParsedResponse {
    status: u16,
    etag: Option<String>,
    body: String,
}

fn parse_http_response(raw: &[u8]) -> Result<ParsedResponse, PushError> {
    let Some(header_end) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(PushError::Protocol(
            "push target response is empty or missing the header terminator".into(),
        ));
    };
    let head = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| PushError::Protocol("push target response headers are not UTF-8".into()))?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/") {
        return Err(PushError::Protocol(format!(
            "invalid HTTP status line from push target: {status_line}"
        )));
    }
    let status: u16 = parts
        .next()
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| {
            PushError::Protocol(format!(
                "invalid HTTP status code from push target: {status_line}"
            ))
        })?;
    let mut etag = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("etag") {
                etag = Some(value.trim().trim_matches('"').to_string());
            }
        }
    }
    let body_bytes = &raw[header_end + 4..];
    let body_text = String::from_utf8_lossy(body_bytes).trim().to_string();
    let body = if body_text.len() > 4096 {
        format!("{}...", &body_text[..4096])
    } else {
        body_text
    };
    Ok(ParsedResponse {
        status,
        etag,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::OutputMode;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn object_key_joins_prefix() {
        let s = S3PushState::new("bucket", "out/cam1");
        assert_eq!(s.object_key("seg0001.ts"), "out/cam1/seg0001.ts");
        let s2 = S3PushState::new("bucket", "out/cam1/");
        assert_eq!(s2.object_key("seg0001.ts"), "out/cam1/seg0001.ts");
        let s3 = S3PushState::new("bucket", "");
        assert_eq!(s3.object_key("seg0001.ts"), "seg0001.ts");
    }

    #[test]
    fn retries_then_fails_at_max_attempts() {
        let mut s = S3PushState::new("b", "p").with_max_attempts(3);
        assert!(s.upload_failed("a.ts"));
        assert!(s.upload_failed("a.ts"));
        assert!(!s.upload_failed("a.ts"));
        assert!(s.failed.contains(&"a.ts".to_string()));
        let j = s.to_json();
        assert_eq!(j["attempts"][0]["attempts"], 3);
        // a later success clears failed and is recorded once
        s.upload_ok("a.ts");
        s.upload_ok("a.ts");
        assert!(!s.failed.contains(&"a.ts".to_string()));
        assert_eq!(s.uploaded.iter().filter(|f| *f == "a.ts").count(), 1);
    }

    #[test]
    fn manifest_completion_detection() {
        let mut s = S3PushState::new("b", "");
        assert!(!s.observe_manifest("master.m3u8", "#EXTM3U\nseg.ts\n"));
        assert!(s.observe_manifest("master.m3u8", "#EXTM3U\n#EXT-X-ENDLIST\n"));
        assert!(s.is_complete());
        let mut d = S3PushState::new("b", "");
        assert!(!d.observe_manifest("manifest.mpd", "<MPD><Period/>"));
        assert!(!d.observe_manifest("manifest.m3u8", "#EXTM3U"));
        assert!(d.observe_manifest("manifest.mpd", "<MPD></MPD>"));
        assert!(d.is_complete());
    }

    #[test]
    fn object_key_validation_rejects_unsafe_values() {
        assert_eq!(validate_object_key(" out/seg 1.ts ").unwrap(), "out/seg 1.ts");
        for bad in [
            "",
            "   ",
            "/abs.ts",
            "a\\b.ts",
            "a//b.ts",
            "../secret",
            "a/./b",
            "line\r\n.ts",
            "trail/",
        ] {
            assert!(validate_object_key(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn canonical_uri_is_path_style_and_percent_encoded() {
        let uri = build_canonical_uri("my-bucket", "out/cam 1/seg#1.ts", &[]).unwrap();
        assert_eq!(uri, "/my-bucket/out/cam%201/seg%231.ts");
        let uri = build_canonical_uri("b", "k.txt", &["tenant".into()]).unwrap();
        assert_eq!(uri, "/tenant/b/k.txt");
        assert!(matches!(
            build_canonical_uri("bad/bucket", "k", &[]),
            Err(PushError::Validation(_))
        ));
    }

    fn mock_config(addr: &str, region: &str) -> S3OutputConfig {
        S3OutputConfig {
            endpoint: format!("http://{addr}"),
            bucket: "test-bucket".into(),
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            mode: OutputMode::Push,
            region: region.into(),
        }
    }

    fn spawn_mock_server(status_line: &'static str, response_body: &'static str) -> (String, mpsc::Receiver<Vec<u8>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected_total: Option<usize> = None;
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        request.extend_from_slice(&buf[..n]);
                        if expected_total.is_none() {
                            if let Some(pos) = request
                                .windows(4)
                                .position(|window| window == b"\r\n\r\n")
                            {
                                let head = String::from_utf8_lossy(&request[..pos]);
                                let len = head
                                    .lines()
                                    .find_map(|line| {
                                        let (name, value) = line.split_once(':')?;
                                        if name.trim().eq_ignore_ascii_case("content-length") {
                                            value.trim().parse::<usize>().ok()
                                        } else {
                                            None
                                        }
                                    })
                                    .unwrap_or(0);
                                expected_total = Some(pos + 4 + len);
                            }
                        }
                        if let Some(total) = expected_total {
                            if request.len() >= total {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let response = format!(
                "{status_line}\r\nETag: \"mock-etag\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            let _ = tx.send(request);
        });
        (addr.to_string(), rx, handle)
    }

    fn split_request(request: &[u8]) -> (String, Vec<u8>) {
        let pos = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("request has header terminator");
        let head = String::from_utf8_lossy(&request[..pos]).into_owned();
        let body = request[pos + 4..].to_vec();
        (head, body)
    }

    fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case(name) {
                Some(value.trim())
            } else {
                None
            }
        })
    }

    #[test]
    fn put_object_sends_sigv4_signed_request_and_records_state() {
        let (addr, rx, handle) = spawn_mock_server("HTTP/1.1 200 OK", "");
        let config = mock_config(&addr, "us-east-1");
        let body = b"#EXTM3U\n#EXT-X-ENDLIST\n";
        let mut state = S3PushState::new("test-bucket", "out/cam1");
        let result = push_file(&config, &mut state, "index.m3u8", "out/cam1/index.m3u8", body).unwrap();
        let request = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        handle.join().unwrap();

        let (head, received_body) = split_request(&request);
        let request_line = head.lines().next().unwrap();
        assert_eq!(
            request_line,
            "PUT /test-bucket/out/cam1/index.m3u8 HTTP/1.1",
            "{head}"
        );
        let authorization = header_value(&head, "Authorization").unwrap();
        assert!(
            authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/"),
            "{authorization}"
        );
        assert!(authorization.contains("/us-east-1/s3/aws4_request"), "{authorization}");
        assert!(
            authorization.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"),
            "{authorization}"
        );
        assert!(authorization.contains("Signature="), "{authorization}");
        let payload_hash = sigv4::hex_encode(&sigv4::sha256(body));
        assert_eq!(
            header_value(&head, "x-amz-content-sha256"),
            Some(payload_hash.as_str())
        );
        let amz_date = header_value(&head, "x-amz-date").unwrap();
        assert_eq!(amz_date.len(), 16);
        assert!(amz_date.ends_with('Z'));
        assert_eq!(received_body, body);

        // The recorded Authorization header is exactly what went over the wire.
        assert_eq!(result.authorization, authorization);
        assert_eq!(result.status, 200);
        assert_eq!(result.etag.as_deref(), Some("mock-etag"));
        assert_eq!(result.bytes_sent, body.len());
        assert_eq!(result.url, format!("http://{addr}/test-bucket/out/cam1/index.m3u8"));

        assert_eq!(state.uploaded, vec!["index.m3u8".to_string()]);
        assert!(state.failed.is_empty());
        assert!(state.manifest_complete);
        let json = result.to_json();
        assert_eq!(json["status"], 200);
        assert_eq!(json["key"], "out/cam1/index.m3u8");
        assert_eq!(state.to_json()["uploaded"][0], "index.m3u8");
    }

    #[test]
    fn put_object_honors_configured_region_and_endpoint_path_prefix() {
        let (bind_addr, rx, handle) = spawn_mock_server("HTTP/1.1 201 Created", "stored");
        let mut config = mock_config(&bind_addr, "eu-west-1");
        config.endpoint = format!("http://{bind_addr}/s3prefix");
        let result = put_object(&config, "a b.txt", b"hello").unwrap();
        let request = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        handle.join().unwrap();
        let (head, body) = split_request(&request);
        assert_eq!(
            head.lines().next().unwrap(),
            "PUT /s3prefix/test-bucket/a%20b.txt HTTP/1.1"
        );
        let authorization = header_value(&head, "Authorization").unwrap();
        assert!(authorization.contains("/eu-west-1/s3/aws4_request"), "{authorization}");
        assert_ne!(result.amz_date, "");
        assert_eq!(body, b"hello");
        assert_eq!(result.status, 201);
        assert_eq!(result.response_body, "stored");
    }

    #[test]
    fn non_2xx_is_recorded_as_failed_attempt() {
        let (addr, _rx, handle) = spawn_mock_server("HTTP/1.1 403 Forbidden", "SignatureDoesNotMatch");
        let config = mock_config(&addr, "us-east-1");
        let mut state = S3PushState::new("test-bucket", "");
        let err = push_file(&config, &mut state, "a.ts", "a.ts", b"x").unwrap_err();
        handle.join().unwrap();
        match &err {
            PushError::HttpStatus { status, body } => {
                assert_eq!(*status, 403);
                assert_eq!(body, "SignatureDoesNotMatch");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(state.uploaded.is_empty());
        assert_eq!(state.attempts, vec![("a.ts".to_string(), 1)]);
        assert_eq!(state.to_json()["attempts"][0]["attempts"], 1);
        assert!(!err.is_validation());
    }

    #[test]
    fn endpoint_parser_accepts_https_with_default_port_and_tls_host() {
        let parts = parse_http_endpoint("https://s3.example.test").unwrap();
        assert_eq!(parts.scheme, "https");
        assert_eq!(parts.authority, "s3.example.test");
        assert_eq!(parts.connect_addr, "s3.example.test:443");
        assert_eq!(parts.tls_host, "s3.example.test");
        assert!(parts.base_path_segments.is_empty());

        let parts = parse_http_endpoint("https://LocalHost:9443/tenant/prefix").unwrap();
        assert_eq!(parts.scheme, "https");
        assert_eq!(parts.authority, "LocalHost:9443");
        assert_eq!(parts.connect_addr, "LocalHost:9443");
        assert_eq!(parts.tls_host, "LocalHost");
        assert_eq!(parts.base_path_segments, vec!["tenant", "prefix"]);

        let parts = parse_http_endpoint("https://[::1]").unwrap();
        assert_eq!(parts.connect_addr, "[::1]:443");
        assert_eq!(parts.tls_host, "::1");

        let parts = parse_http_endpoint("http://127.0.0.1:9000").unwrap();
        assert_eq!(parts.scheme, "http");
        assert_eq!(parts.connect_addr, "127.0.0.1:9000");

        for bad in [
            "ftp://example.test",
            "https://",
            "https:///path",
            "https://:443",
            "https://host:",
        ] {
            assert!(
                matches!(parse_http_endpoint(bad), Err(PushError::Validation(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn tls_error_classification_and_ca_validation_are_clear() {
        let hostname = classify_tls_error(
            "localhost:443",
            "localhost",
            "invalid peer certificate: NotValidForName(NotValidForName)",
        )
        .to_string();
        assert!(hostname.contains("TLS hostname verification failed"), "{hostname}");
        assert!(hostname.contains("localhost"), "{hostname}");

        let certificate = classify_tls_error(
            "s3.example.test:443",
            "s3.example.test",
            "invalid peer certificate: UnknownIssuer",
        )
        .to_string();
        assert!(certificate.contains("TLS certificate verification failed"), "{certificate}");
        assert!(certificate.contains("UnknownIssuer"), "{certificate}");

        let handshake = classify_tls_error(
            "s3.example.test:443",
            "s3.example.test",
            "received fatal alert: HandshakeFailure",
        )
        .to_string();
        assert!(handshake.contains("TLS handshake with s3.example.test:443 failed"), "{handshake}");

        // A missing CA file is a validation error reported before any connection.
        let missing = std::env::temp_dir().join(format!(
            "ocstream-missing-ca-{}.pem",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        let err = build_tls_client_config(Some(&missing)).unwrap_err();
        assert!(matches!(err, PushError::Validation(_)), "{err:?}");
        assert!(err.to_string().contains(TLS_CA_FILE_ENV));
    }

    #[test]
    fn connection_refused_is_a_transport_error_and_records_failure() {
        // Bind then drop to obtain a port that is almost certainly closed.
        let listener = TcpListener::bind(("127.0.0.1", 58_765)).unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let config = mock_config(&addr.to_string(), "us-east-1");
        let mut state = S3PushState::new("test-bucket", "");
        let err = push_file(&config, &mut state, "a.ts", "a.ts", b"x").unwrap_err();
        assert!(matches!(err, PushError::Transport(_)), "{err:?}");
        assert_eq!(state.attempts, vec![("a.ts".to_string(), 1)]);
    }
}
