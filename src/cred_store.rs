//! Credential parameter protection for persisted channel/configuration items.
//!
//! Recovered format: AES-256-CBC (PKCS#7) with the fixed 32-byte key
//! `[1..=9, 16..=25, 32..=41, 48, 49, 50]` and 16-byte IV `[1..=9, 16..=22]`.
//! The plaintext is a UTF-8 stream including the BOM (EF BB BF), matching a
//! `StreamWriter` preamble; ciphertext is Base64-encoded and suffixed with the
//! marker `7CCB6B0420774E2AADA597D07D4331461`. Values already ending with the
//! marker are left unchanged. Pure std, no external crypto dependency.

pub const CREDENTIAL_TAG: &str = "7CCB6B0420774E2AADA597D07D4331461";

pub fn recovered_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    for (i, b) in k.iter_mut().enumerate() {
        *b = match i {
            0..=8 => (i + 1) as u8,
            9..=18 => (i - 9 + 16) as u8,
            19..=28 => (i - 19 + 32) as u8,
            29 => 48,
            30 => 49,
            _ => 50,
        };
    }
    k
}

pub fn recovered_iv() -> [u8; 16] {
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = match i {
            0..=8 => (i + 1) as u8,
            _ => (i - 9 + 16) as u8,
        };
    }
    iv
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn gf_pow(mut a: u8, mut e: u8) -> u8 {
    let mut r = 1u8;
    while e > 0 {
        if e & 1 != 0 {
            r = gf_mul(r, a);
        }
        a = gf_mul(a, a);
        e >>= 1;
    }
    r
}

fn sbox() -> [u8; 256] {
    let mut s = [0u8; 256];
    for x in 0..256usize {
        let inv = if x == 0 { 0 } else { gf_pow(x as u8, 254) };
        let rot = |n: u32| inv.rotate_left(n);
        s[x] = inv ^ rot(1) ^ rot(2) ^ rot(3) ^ rot(4) ^ 0x63;
    }
    s
}

fn inv_sbox(s: &[u8; 256]) -> [u8; 256] {
    let mut inv = [0u8; 256];
    for (i, &v) in s.iter().enumerate() {
        inv[v as usize] = i as u8;
    }
    inv
}

struct Aes256 {
    round_keys: [[u8; 16]; 15],
    sbox: [u8; 256],
    inv_sbox: [u8; 256],
}

impl Aes256 {
    fn new(key: &[u8; 32]) -> Self {
        let s = sbox();
        let inv = inv_sbox(&s);
        let mut w = [[0u8; 4]; 60];
        for i in 0..8 {
            w[i].copy_from_slice(&key[i * 4..i * 4 + 4]);
        }
        let mut rcon = 1u8;
        for i in 8..60 {
            let mut temp = w[i - 1];
            if i % 8 == 0 {
                temp = [s[temp[1] as usize], s[temp[2] as usize], s[temp[3] as usize], s[temp[0] as usize]];
                temp[0] ^= rcon;
                rcon = gf_mul(rcon, 2);
            } else if i % 8 == 4 {
                temp = [s[temp[0] as usize], s[temp[1] as usize], s[temp[2] as usize], s[temp[3] as usize]];
            }
            for j in 0..4 {
                w[i][j] = w[i - 8][j] ^ temp[j];
            }
        }
        let mut round_keys = [[0u8; 16]; 15];
        for r in 0..15 {
            for c in 0..4 {
                for j in 0..4 {
                    round_keys[r][c * 4 + j] = w[r * 4 + c][j];
                }
            }
        }
        Self { round_keys, sbox: s, inv_sbox: inv }
    }

    fn add_round_key(state: &mut [u8; 16], rk: &[u8; 16]) {
        for i in 0..16 {
            state[i] ^= rk[i];
        }
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut st = *input;
        Self::add_round_key(&mut st, &self.round_keys[0]);
        for round in 1..=14 {
            for b in st.iter_mut() {
                *b = self.sbox[*b as usize];
            }
            // ShiftRows (column-major indexing).
            let old = st;
            for r in 1..4 {
                for c in 0..4 {
                    st[r + 4 * c] = old[r + 4 * ((c + r) % 4)];
                }
            }
            if round != 14 {
                for c in 0..4 {
                    let i = c * 4;
                    let (a0, a1, a2, a3) = (st[i], st[i + 1], st[i + 2], st[i + 3]);
                    st[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
                    st[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
                    st[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
                    st[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
                }
            }
            Self::add_round_key(&mut st, &self.round_keys[round]);
        }
        st
    }

    fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut st = *input;
        Self::add_round_key(&mut st, &self.round_keys[14]);
        for round in (0..14).rev() {
            // InvShiftRows.
            let old = st;
            for r in 1..4 {
                for c in 0..4 {
                    st[r + 4 * c] = old[r + 4 * ((c + 4 - r) % 4)];
                }
            }
            for b in st.iter_mut() {
                *b = self.inv_sbox[*b as usize];
            }
            Self::add_round_key(&mut st, &self.round_keys[round]);
            if round != 0 {
                for c in 0..4 {
                    let i = c * 4;
                    let (a0, a1, a2, a3) = (st[i], st[i + 1], st[i + 2], st[i + 3]);
                    st[i] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
                    st[i + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
                    st[i + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
                    st[i + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
                }
            }
        }
        st
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(B64[(b[0] >> 2) as usize] as char);
        out.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { B64[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut vals = Vec::new();
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            break;
        }
        let v = B64.iter().position(|c| *c == b).ok_or("invalid base64 character")? as u8;
        vals.push(v);
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        let mut acc = 0u32;
        for (i, v) in chunk.iter().enumerate() {
            acc |= (*v as u32) << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Ok(out)
}

/// Encrypt a credential string into `<base64 of AES-256-CBC(BOM+utf8)><TAG>`.
pub fn encrypt_credential(plain: &str) -> String {
    if plain.ends_with(CREDENTIAL_TAG) {
        return plain.to_string();
    }
    let mut data = Vec::with_capacity(3 + plain.len() + 16);
    data.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    data.extend_from_slice(plain.as_bytes());
    let pad = 16 - (data.len() % 16);
    data.extend(std::iter::repeat(pad as u8).take(pad));
    let aes = Aes256::new(&recovered_key());
    let mut prev = recovered_iv();
    let mut out = Vec::with_capacity(data.len());
    for block in data.chunks_exact(16) {
        let mut x = [0u8; 16];
        for i in 0..16 {
            x[i] = block[i] ^ prev[i];
        }
        let enc = aes.encrypt_block(&x);
        out.extend_from_slice(&enc);
        prev = enc;
    }
    format!("{}{CREDENTIAL_TAG}", base64_encode(&out))
}

/// Decrypt a stored credential. Values without the tag are returned unchanged.
pub fn decrypt_credential(stored: &str) -> Result<String, String> {
    let Some(body) = stored.strip_suffix(CREDENTIAL_TAG) else {
        return Ok(stored.to_string());
    };
    let mut data = base64_decode(body)?;
    if data.is_empty() || data.len() % 16 != 0 {
        return Err("ciphertext length is not a multiple of 16".into());
    }
    let aes = Aes256::new(&recovered_key());
    let mut prev = recovered_iv();
    let mut out = Vec::with_capacity(data.len());
    for block in data.chunks_exact_mut(16) {
        let cur: [u8; 16] = block.try_into().unwrap();
        let dec = aes.decrypt_block(&cur);
        for i in 0..16 {
            out.push(dec[i] ^ prev[i]);
        }
        prev = cur;
    }
    let pad = *out.last().ok_or("empty plaintext")? as usize;
    if pad == 0 || pad > 16 || out.len() < pad || !out[out.len() - pad..].iter().all(|b| *b as usize == pad) {
        return Err("invalid PKCS#7 padding".into());
    }
    out.truncate(out.len() - pad);
    if out.starts_with(&[0xEF, 0xBB, 0xBF]) {
        out.drain(..3);
    }
    String::from_utf8(out).map_err(|e| format!("invalid UTF-8: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sbox_and_recovered_key_iv_shapes() {
        let s = sbox();
        assert_eq!(s[0x00], 0x63);
        assert_eq!(s[0x01], 0x7c);
        assert_eq!(s[0x53], 0xed);
        let k = recovered_key();
        assert_eq!(k.len(), 32);
        assert_eq!(&k[..9], &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(&k[9..19], &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25]);
        assert_eq!(&k[19..29], &[32, 33, 34, 35, 36, 37, 38, 39, 40, 41]);
        assert_eq!(&k[29..], &[48, 49, 50]);
        assert_eq!(recovered_iv(), [1, 2, 3, 4, 5, 6, 7, 8, 9, 16, 17, 18, 19, 20, 21, 22]);
    }

    #[test]
    fn aes_block_roundtrip() {
        let aes = Aes256::new(&recovered_key());
        // FIPS-197 AES-256 example key/plaintext/ciphertext.
        let key: [u8; 32] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b,
            0x1c, 0x1d, 0x1e, 0x1f,
        ];
        let pt: [u8; 16] = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];
        let fips = Aes256::new(&key);
        let ct = fips.encrypt_block(&pt);
        assert_eq!(
            ct,
            [0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49, 0x60, 0x89]
        );
        assert_eq!(fips.decrypt_block(&ct), pt);
        let our = aes.encrypt_block(&pt);
        assert_eq!(aes.decrypt_block(&our), pt);
    }

    #[test]
    fn credential_encrypt_decrypt_and_tag_passthrough() {
        for plain in ["", "hunter2", "p@ss w0rd with unicode 密码", &"x".repeat(100)] {
            let enc = encrypt_credential(plain);
            if !plain.is_empty() {
                assert!(enc.ends_with(CREDENTIAL_TAG));
                assert!(!enc.contains(plain));
                assert_ne!(enc, plain);
            }
            assert_eq!(decrypt_credential(&enc).unwrap(), plain);
        }
        // Already-tagged value is returned verbatim by encrypt.
        let tagged = format!("abc{CREDENTIAL_TAG}");
        assert_eq!(encrypt_credential(&tagged), tagged);
        // Plaintext without tag passes through decrypt unchanged.
        assert_eq!(decrypt_credential("plain-password").unwrap(), "plain-password");
        assert!(decrypt_credential("!!!notbase64!!!7CCB6B0420774E2AADA597D07D4331461").is_err());
    }

    #[test]
    fn base64_roundtrip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foobar"] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }
}
