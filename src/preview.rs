//! Live preview transport helpers recovered from the low-bandwidth fMP4 path.
//!
//! * The server replays `ftyp` + `moov` to each subscriber and patches the movie
//!   duration in the `moov` box at offset 32 (the `mvhd` duration field for the
//!   32-bit version layout used by the original writer), then broadcasts incoming
//!   fragments (`moof` + `mdat`).
//! * A preview subscription with no polling subscriber is closed automatically
//!   after 300 empty polls.
//! * Binary frames carry a 16-byte identifier, a 16-byte context and the payload.

pub const PREVIEW_EMPTY_POLL_LIMIT: u32 = 300;
pub const MOOV_DURATION_OFFSET: usize = 32;
pub const BINARY_HEADER_LEN: usize = 16 + 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitSegment {
    pub bytes: Vec<u8>,
}

/// Extract the leading `ftyp` and `moov` boxes from a fragmented MP4 stream and
/// concatenate them as the preview init segment.
pub fn extract_init_segment(stream: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    let mut saw_ftyp = false;
    let mut saw_moov = false;
    while offset + 8 <= stream.len() {
        let size = u32::from_be_bytes([
            stream[offset],
            stream[offset + 1],
            stream[offset + 2],
            stream[offset + 3],
        ]) as usize;
        if size < 8 || offset + size > stream.len() {
            break;
        }
        let kind = &stream[offset + 4..offset + 8];
        if kind == b"ftyp" {
            out.extend_from_slice(&stream[offset..offset + size]);
            saw_ftyp = true;
        } else if kind == b"moov" && saw_ftyp {
            out.extend_from_slice(&stream[offset..offset + size]);
            saw_moov = true;
            break;
        } else if saw_ftyp {
            break;
        }
        offset += size;
    }
    if saw_ftyp && saw_moov {
        Some(out)
    } else {
        None
    }
}

/// Patch the 32-bit `moov` duration field at byte offset 32 of the concatenated
/// `ftyp`+`moov` init segment (big-endian u32).
pub fn patch_moov_duration(init: &mut [u8], duration: u32) -> Result<(), String> {
    if init.len() < MOOV_DURATION_OFFSET + 4 {
        return Err("init segment too short to hold a duration at offset 32".into());
    }
    init[MOOV_DURATION_OFFSET..MOOV_DURATION_OFFSET + 4].copy_from_slice(&duration.to_be_bytes());
    Ok(())
}

/// Build the replayed init bytes with the patched duration.
pub fn replay_init(stream: &[u8], duration: u32) -> Option<Vec<u8>> {
    let mut init = extract_init_segment(stream)?;
    patch_moov_duration(&mut init, duration).ok()?;
    Some(init)
}

/// Frame a binary preview message: 16-byte identifier || 16-byte context || payload.
pub fn frame_binary(identifier: &[u8; 16], context: &[u8; 16], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(BINARY_HEADER_LEN + payload.len());
    out.extend_from_slice(identifier);
    out.extend_from_slice(context);
    out.extend_from_slice(payload);
    out
}

/// Parse a binary preview frame into `(identifier, context, payload)`.
pub fn parse_binary(frame: &[u8]) -> Option<([u8; 16], [u8; 16], &[u8])> {
    if frame.len() < BINARY_HEADER_LEN {
        return None;
    }
    let mut id = [0u8; 16];
    let mut ctx = [0u8; 16];
    id.copy_from_slice(&frame[..16]);
    ctx.copy_from_slice(&frame[16..32]);
    Some((id, ctx, &frame[32..]))
}

/// Tracks empty polls for a preview subscriber; returns true when it should be
/// auto-closed (strictly more than 300 empty polls).
#[derive(Debug, Clone, Default)]
pub struct PreviewSubscriber {
    pub empty_polls: u32,
    pub closed: bool,
}

impl PreviewSubscriber {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_poll(&mut self, saw_data: bool) -> bool {
        if saw_data {
            self.empty_polls = 0;
        } else {
            self.empty_polls = self.empty_polls.saturating_add(1);
            if self.empty_polls > PREVIEW_EMPTY_POLL_LIMIT {
                self.closed = true;
            }
        }
        self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()) as u32;
        let mut v = size.to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn sample_init() -> Vec<u8> {
        let mut s = boxed(b"ftyp", b"isom\0\0\0\0isom");
        let mut moov_payload = vec![0u8; 40];
        moov_payload[0..4].copy_from_slice(b"mvhd");
        s.extend_from_slice(&boxed(b"moov", &moov_payload));
        s.extend_from_slice(&boxed(b"moof", b"frag"));
        s.extend_from_slice(&boxed(b"mdat", b"data"));
        s
    }

    #[test]
    fn extracts_ftyp_moov_and_patches_offset_32() {
        let stream = sample_init();
        let mut init = extract_init_segment(&stream).unwrap();
        assert_eq!(&init[4..8], b"ftyp");
        assert!(init.windows(4).any(|w| w == b"moov"));
        assert!(!init.windows(4).any(|w| w == b"moof"));
        patch_moov_duration(&mut init, 1234).unwrap();
        assert_eq!(&init[32..36], &1234u32.to_be_bytes());
        let mut short = vec![0u8; 10];
        assert!(patch_moov_duration(&mut short, 1).is_err());
        let replayed = replay_init(&stream, 99).unwrap();
        assert_eq!(&replayed[32..36], &99u32.to_be_bytes());
        assert_eq!(extract_init_segment(&boxed(b"moof", b"x")), None);
    }

    #[test]
    fn binary_frames_carry_identifier_and_context() {
        let id = [1u8; 16];
        let ctx = [2u8; 16];
        let frame = frame_binary(&id, &ctx, b"payload");
        assert_eq!(frame.len(), 32 + 7);
        let (pid, pctx, payload) = parse_binary(&frame).unwrap();
        assert_eq!(pid, id);
        assert_eq!(pctx, ctx);
        assert_eq!(payload, b"payload");
        assert!(parse_binary(&[0u8; 10]).is_none());
    }

    #[test]
    fn subscriber_auto_closes_after_300_empty_polls() {
        let mut sub = PreviewSubscriber::new();
        for _ in 0..300 {
            assert!(!sub.record_poll(false));
        }
        // Data resets the counter.
        assert!(!sub.record_poll(true));
        assert_eq!(sub.empty_polls, 0);
        for _ in 0..301 {
            sub.record_poll(false);
        }
        assert!(sub.closed);
    }
}
