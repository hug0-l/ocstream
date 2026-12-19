//! Pure-std SHA-256, HMAC-SHA256 and AWS Signature Version 4 (SigV4).
//!
//! Used by the S3-compatible push client ([`crate::s3push`]) to sign `PUT`
//! requests with the `Authorization: AWS4-HMAC-SHA256 ...` header scheme.
//! No external crypto or HTTP crates are required.
//!
//! Test vectors covered in this module:
//! - SHA-256: FIPS 180-4 (`""`, `"abc"`, two-block input).
//! - HMAC-SHA256: RFC 4231 test cases 1, 2 and 6.
//! - SigV4: AWS S3 documentation `GET Object` example (signature
//!   `f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41`)
//!   and a path-style `PUT Object` example whose canonical request, string to
//!   sign and signature are pinned below.

use std::time::{SystemTime, UNIX_EPOCH};

/// SHA-256 round constants (first 32 bits of the fractional parts of the cube
/// roots of the first 64 primes).
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 initial hash values (first 32 bits of the fractional parts of the
/// square roots of the first 8 primes).
const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

fn sha256_compress(state: &mut [u32; 8], block: &[u8]) {
    debug_assert_eq!(block.len(), 64);
    let mut w = [0u32; 64];
    for (index, word) in w.iter_mut().take(16).enumerate() {
        let offset = index * 4;
        *word = u32::from_be_bytes([
            block[offset],
            block[offset + 1],
            block[offset + 2],
            block[offset + 3],
        ]);
    }
    for index in 16..64 {
        let s0 = w[index - 15].rotate_right(7)
            ^ w[index - 15].rotate_right(18)
            ^ (w[index - 15] >> 3);
        let s1 = w[index - 2].rotate_right(17)
            ^ w[index - 2].rotate_right(19)
            ^ (w[index - 2] >> 10);
        w[index] = w[index - 16]
            .wrapping_add(s0)
            .wrapping_add(w[index - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for index in 0..64 {
        let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(big_s1)
            .wrapping_add(choose)
            .wrapping_add(SHA256_K[index])
            .wrapping_add(w[index]);
        let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = big_s0.wrapping_add(majority);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

/// Compute the SHA-256 digest of `data` (FIPS 180-4).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = SHA256_H0;
    let mut offset = 0usize;
    while offset + 64 <= data.len() {
        sha256_compress(&mut state, &data[offset..offset + 64]);
        offset += 64;
    }

    // Padding: 0x80, zero bytes, then the 64-bit big-endian bit length.
    let mut tail = [0u8; 128];
    let remaining = data.len() - offset;
    tail[..remaining].copy_from_slice(&data[offset..]);
    tail[remaining] = 0x80;
    let padded_len = if remaining < 56 { 64 } else { 128 };
    let bit_len = (data.len() as u64).wrapping_mul(8);
    tail[padded_len - 8..padded_len].copy_from_slice(&bit_len.to_be_bytes());
    sha256_compress(&mut state, &tail[..64]);
    if padded_len == 128 {
        sha256_compress(&mut state, &tail[64..128]);
    }

    let mut out = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Lowercase hexadecimal encoding.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Compute HMAC-SHA256 (RFC 2104) of `message` under `key`.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut padded_key = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = sha256(key);
        padded_key[..digest.len()].copy_from_slice(&digest);
    } else {
        padded_key[..key.len()].copy_from_slice(key);
    }

    let mut inner = Vec::with_capacity(BLOCK_SIZE + message.len());
    for byte in padded_key {
        inner.push(byte ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_digest = sha256(&inner);

    let mut outer = Vec::with_capacity(BLOCK_SIZE + inner_digest.len());
    for byte in padded_key {
        outer.push(byte ^ 0x5c);
    }
    outer.extend_from_slice(&inner_digest);
    sha256(&outer)
}

/// AWS URI percent-encoding: unreserved characters (`A-Z a-z 0-9 - _ . ~`) are
/// kept; every other byte is `%XX` with uppercase hex. `/` is kept only when
/// `encode_slash` is `false` (used for object-key paths).
pub fn uri_encode(input: &str, encode_slash: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (*byte == b'/' && !encode_slash);
        if keep {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// Convert Unix epoch seconds to `(YYYYMMDDTHHMMSSZ, YYYYMMDD)` in UTC.
pub fn format_amz_date(epoch_secs: u64) -> (String, String) {
    let days = (epoch_secs / 86_400) as i64;
    let secs_of_day = epoch_secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let date = format!("{year:04}{month:02}{day:02}");
    let timestamp = format!("{date}T{hour:02}{minute:02}{second:02}Z");
    (timestamp, date)
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 -> (year, month, day).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32; // [1, 12]
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Current UTC time as `(YYYYMMDDTHHMMSSZ, YYYYMMDD)`.
pub fn now_amz_dates() -> (String, String) {
    let epoch_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    format_amz_date(epoch_secs)
}

/// Inputs for one SigV4-signed request. Header canonicalization is handled by
/// [`sign_request`] for the `host`, `x-amz-content-sha256` and `x-amz-date`
/// headers (plus any extras in `extra_headers`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningInput {
    pub method: String,
    /// Already URI-encoded canonical URI path (starting with `/`).
    pub canonical_uri: String,
    /// Already canonicalized query string (empty for none).
    pub canonical_query: String,
    pub host: String,
    pub region: String,
    pub service: String,
    pub access_key: String,
    pub secret_key: String,
    pub payload_sha256: String,
    pub amz_date: String,
    /// Extra lowercase header name/value pairs (e.g. `range`,
    /// `x-amz-storage-class`). Sorted and merged with the three standard ones.
    pub extra_headers: Vec<(String, String)>,
}

impl SigningInput {
    /// Build inputs for an S3 `PUT` signed with `host`, `x-amz-content-sha256`
    /// and `x-amz-date` only.
    pub fn s3_put(
        host: &str,
        canonical_uri: &str,
        access_key: &str,
        secret_key: &str,
        region: &str,
        payload_sha256: &str,
        amz_date: &str,
    ) -> Self {
        Self {
            method: "PUT".into(),
            canonical_uri: canonical_uri.into(),
            canonical_query: String::new(),
            host: host.into(),
            region: region.into(),
            service: "s3".into(),
            access_key: access_key.into(),
            secret_key: secret_key.into(),
            payload_sha256: payload_sha256.into(),
            amz_date: amz_date.into(),
            extra_headers: Vec::new(),
        }
    }

    pub fn with_extra_header(mut self, name: &str, value: &str) -> Self {
        self.extra_headers
            .push((name.to_ascii_lowercase(), value.trim().to_string()));
        self
    }
}

/// Everything computed while signing, including the `Authorization` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedRequest {
    pub authorization: String,
    pub amz_date: String,
    pub payload_sha256: String,
    pub signed_headers: String,
    pub canonical_request: String,
    pub string_to_sign: String,
    pub signature: String,
    pub scope: String,
}

/// Derive the SigV4 signing key: HMAC chain over date, region, service, terminator.
pub fn signing_key(secret_key: &str, date: &str, region: &str, service: &str) -> [u8; 32] {
    let initial = format!("AWS4{secret_key}");
    let k_date = hmac_sha256(initial.as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

/// Sign a request with AWS Signature Version 4 (header-based authorization).
pub fn sign_request(input: &SigningInput) -> SignedRequest {
    let date = input.amz_date.get(..8).unwrap_or(&input.amz_date);
    let host_value = input.host.trim().to_ascii_lowercase();

    let mut headers: Vec<(String, String)> = vec![
        ("host".to_string(), host_value),
        (
            "x-amz-content-sha256".to_string(),
            input.payload_sha256.trim().to_string(),
        ),
        ("x-amz-date".to_string(), input.amz_date.trim().to_string()),
    ];
    for (name, value) in &input.extra_headers {
        let name = name.trim().to_ascii_lowercase();
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(existing) = headers.iter_mut().find(|(key, _)| *key == name) {
            existing.1 = format!("{},{}", existing.1, value);
        } else {
            headers.push((name, value));
        }
    }
    headers.sort_by(|left, right| left.0.cmp(&right.0));

    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        input.method.trim().to_ascii_uppercase(),
        input.canonical_uri,
        input.canonical_query,
        canonical_headers,
        signed_headers,
        input.payload_sha256.trim()
    );

    let scope = format!("{date}/{}/{}/aws4_request", input.region, input.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        input.amz_date.trim(),
        scope,
        hex_encode(&sha256(canonical_request.as_bytes()))
    );

    let key = signing_key(&input.secret_key, date, &input.region, &input.service);
    let signature = hex_encode(&hmac_sha256(&key, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        input.access_key, scope, signed_headers, signature
    );

    SignedRequest {
        authorization,
        amz_date: input.amz_date.trim().to_string(),
        payload_sha256: input.payload_sha256.trim().to_string(),
        signed_headers,
        canonical_request,
        string_to_sign,
        signature,
        scope,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            hex_encode(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_encode(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_encode(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Exactly one block and 56-byte boundary exercise both padding branches.
        assert_eq!(
            hex_encode(&sha256(&[b'a'; 55])),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            hex_encode(&sha256(&[b'a'; 56])),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
        assert_eq!(
            hex_encode(&sha256(&[b'a'; 64])),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
    }

    #[test]
    fn hmac_sha256_rfc4231_vectors() {
        // RFC 4231 test case 1.
        let key = [0x0b_u8; 20];
        assert_eq!(
            hex_encode(&hmac_sha256(&key, b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        // RFC 4231 test case 2.
        assert_eq!(
            hex_encode(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // RFC 4231 test case 6 (key longer than the hash block size).
        let key = [0xaa_u8; 131];
        assert_eq!(
            hex_encode(&hmac_sha256(
                &key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn date_formatting_matches_known_utc_timestamps() {
        assert_eq!(
            format_amz_date(0),
            ("19700101T000000Z".to_string(), "19700101".to_string())
        );
        assert_eq!(
            format_amz_date(1_369_353_600),
            ("20130524T000000Z".to_string(), "20130524".to_string())
        );
        assert_eq!(
            format_amz_date(1_709_164_800),
            ("20240229T000000Z".to_string(), "20240229".to_string())
        );
        let (stamp, date) = now_amz_dates();
        assert_eq!(stamp.len(), 16);
        assert!(stamp.ends_with('Z'));
        assert_eq!(&stamp[..8], date);
    }

    #[test]
    fn uri_encode_follows_aws_rules() {
        assert_eq!(uri_encode("AZaz09-_.~", true), "AZaz09-_.~");
        assert_eq!(uri_encode("a b/c", true), "a%20b%2Fc");
        assert_eq!(uri_encode("a b/c", false), "a%20b/c");
        assert_eq!(uri_encode("caf\u{e9}", false), "caf%C3%A9");
    }

    #[test]
    fn sigv4_matches_aws_s3_get_object_documented_vector() {
        let input = SigningInput {
            method: "GET".into(),
            canonical_uri: "/test.txt".into(),
            canonical_query: String::new(),
            host: "examplebucket.s3.amazonaws.com".into(),
            region: "us-east-1".into(),
            service: "s3".into(),
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            payload_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .into(),
            amz_date: "20130524T000000Z".into(),
            extra_headers: vec![("range".into(), "bytes=0-9".into())],
        };
        let signed = sign_request(&input);
        assert_eq!(
            signed.signature,
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert_eq!(
            signed.signed_headers,
            "host;range;x-amz-content-sha256;x-amz-date"
        );
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn sigv4_path_style_put_vector() {
        let payload_hash = hex_encode(&sha256(b"Welcome to Amazon S3."));
        assert_eq!(
            payload_hash,
            "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
        );
        let input = SigningInput::s3_put(
            "127.0.0.1:9000",
            "/opencapture-stream/out/seg.ts",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            &payload_hash,
            "20130524T000000Z",
        );
        let signed = sign_request(&input);
        assert_eq!(
            signed.canonical_request,
            "PUT\n/opencapture-stream/out/seg.ts\n\nhost:127.0.0.1:9000\nx-amz-content-sha256:44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072\nx-amz-date:20130524T000000Z\n\nhost;x-amz-content-sha256;x-amz-date\n44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
        );
        assert_eq!(
            signed.scope,
            "20130524/us-east-1/s3/aws4_request"
        );
        assert_eq!(
            signed.string_to_sign,
            "AWS4-HMAC-SHA256\n20130524T000000Z\n20130524/us-east-1/s3/aws4_request\nbc0b6d260b412fed3f3f07d3df5b1fae179ab25bca915e1579cb52a33c1afe35"
        );
        assert_eq!(
            signed.signature,
            "05fb70dde207b555b7f297c3ebc6b008e8ff238fc882fadbc84d37f395964f7a"
        );
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=05fb70dde207b555b7f297c3ebc6b008e8ff238fc882fadbc84d37f395964f7a"
        );
    }

    #[test]
    fn signing_key_is_deterministic_and_sensitive_to_region() {
        let a = signing_key("secret", "20130524", "us-east-1", "s3");
        let b = signing_key("secret", "20130524", "us-east-1", "s3");
        let c = signing_key("secret", "20130524", "eu-west-1", "s3");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
