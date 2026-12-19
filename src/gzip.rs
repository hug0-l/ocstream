//! Minimal gzip writer (stored / uncompressed deflate blocks) used for manifest
//! uploads. Produces RFC 1952 gzip streams that any gzip decoder accepts.

/// CRC-32 (IEEE, reflected) used by gzip.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Encode `data` as a valid gzip stream using stored (BTYPE=00) deflate blocks
/// of at most 65,535 bytes each.
pub fn gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 32 + data.len() / 65535 * 5);
    // Header: ID1 ID2 CM FLG MTIME XFL OS
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    } else {
        let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            let last = i + 1 == chunks.len();
            out.push(if last { 0x01 } else { 0x00 });
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_header_crc_and_size_fields() {
        for data in [&b""[..], b"abc", &vec![b'x'; 70_000][..]] {
            let gz = gzip_stored(data);
            assert_eq!(&gz[..4], &[0x1f, 0x8b, 0x08, 0x00]);
            assert_eq!(gz.len() >= 18, true);
            let tail = &gz[gz.len() - 8..];
            let stored_crc = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
            let stored_size = u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]);
            assert_eq!(stored_crc, crc32(data));
            assert_eq!(stored_size, data.len() as u32);
        }
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // Empty input still carries the mandatory final stored block.
        assert_eq!(gzip_stored(b"").len(), 10 + 5 + 8);
    }
}
