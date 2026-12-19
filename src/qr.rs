//! Standards-compliant QR Code (Model 2) encoder — pure std, byte mode.
//!
//! Supports all four error-correction levels (L/M/Q/H) and versions 1..=40
//! (21x21 .. 177x177 modules; up to 2953 bytes at version 40-L). The encoder
//! performs the complete ISO/IEC 18004 pipeline: byte-mode data encoding with
//! an optional UTF-8 ECI (assignment 26) header for non-ASCII payloads,
//! Reed–Solomon error correction over GF(256) (`0x11D`), block interleaving,
//! function patterns (finders, separators, timing, alignment, dark module,
//! version info for versions >= 7), all eight data masks with penalty-based
//! selection, and BCH(15,5) format information.
//!
//! Output is a module matrix (`modules[y][x]`, `true` = dark) plus helper
//! renderers for a `0`/`1` string matrix and an SVG document. No external
//! crates or network resources are used.

use std::fmt;

/// Default error-correction level (`L`, ~7% recovery).
pub const ECC_LEVEL: &str = "L";
/// Highest supported symbol version (177x177 modules).
pub const MAX_VERSION: u8 = 40;
/// Largest ASCII byte payload that fits version 40-L in byte mode (2953 bytes).
pub const MAX_BYTES: usize = 2953;

pub const MAX_NUMERIC_CHARS: usize = 7089;
pub const MAX_ALPHANUMERIC_CHARS: usize = 4296;

/// QR segment encoding mode selected for a payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrMode {
    Numeric,
    Alphanumeric,
    Byte,
}

impl QrMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            QrMode::Numeric => "numeric",
            QrMode::Alphanumeric => "alphanumeric",
            QrMode::Byte => "byte",
        }
    }

    fn indicator(self) -> u32 {
        match self {
            QrMode::Numeric => 0b0001,
            QrMode::Alphanumeric => 0b0010,
            QrMode::Byte => 0b0100,
        }
    }

    /// Character-count field width for an encoding mode and symbol version.
    fn count_bits(self, version: u8) -> usize {
        match self {
            QrMode::Numeric => match version {
                1..=9 => 10,
                10..=26 => 12,
                _ => 14,
            },
            QrMode::Alphanumeric => match version {
                1..=9 => 9,
                10..=26 => 11,
                _ => 13,
            },
            QrMode::Byte => {
                if version <= 9 {
                    8
                } else {
                    16
                }
            }
        }
    }
}

/// ISO/IEC 18004 alphanumeric character set (45 symbols).
const ALPHANUMERIC_CHARSET: &[u8; 45] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

fn alphanumeric_value(byte: u8) -> Option<u32> {
    ALPHANUMERIC_CHARSET
        .iter()
        .position(|&candidate| candidate == byte)
        .map(|index| index as u32)
}


/// QR error-correction level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ecc {
    L,
    M,
    Q,
    H,
}

impl Ecc {
    pub const ALL: [Ecc; 4] = [Ecc::L, Ecc::M, Ecc::Q, Ecc::H];

    pub fn as_str(&self) -> &'static str {
        match self {
            Ecc::L => "L",
            Ecc::M => "M",
            Ecc::Q => "Q",
            Ecc::H => "H",
        }
    }

    /// Case-insensitive parse of `L`/`M`/`Q`/`H` (also accepts `low`/`medium`/
    /// `quartile`/`high`).
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "l" | "low" => Some(Ecc::L),
            "m" | "medium" => Some(Ecc::M),
            "q" | "quartile" => Some(Ecc::Q),
            "h" | "high" => Some(Ecc::H),
            _ => None,
        }
    }

    fn table_index(self) -> usize {
        match self {
            Ecc::L => 0,
            Ecc::M => 1,
            Ecc::Q => 2,
            Ecc::H => 3,
        }
    }

    /// Two-bit format-information value (ISO/IEC 18004 Table 12).
    fn format_bits(self) -> u32 {
        match self {
            Ecc::L => 0b01,
            Ecc::M => 0b00,
            Ecc::Q => 0b11,
            Ecc::H => 0b10,
        }
    }

    #[cfg(test)]
    fn from_format_bits(bits: u32) -> Option<Self> {
        match bits & 0b11 {
            0b01 => Some(Ecc::L),
            0b00 => Some(Ecc::M),
            0b11 => Some(Ecc::Q),
            0b10 => Some(Ecc::H),
            _ => None,
        }
    }
}

impl fmt::Display for Ecc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a payload could not be encoded as a QR symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrError {
    Empty,
    TooLong {
        bytes: usize,
        ecc: &'static str,
        max: usize,
    },
    UnknownEcc(String),
}

impl fmt::Display for QrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QrError::Empty => f.write_str("QR payload must not be empty"),
            QrError::TooLong { bytes, ecc, max } => write!(
                f,
                "QR payload is too long: {bytes} units; version {MAX_VERSION}-{ecc} supports at most {max} units (characters for numeric/alphanumeric mode, bytes for byte mode)"
            ),
            QrError::UnknownEcc(text) => {
                write!(f, "unsupported QR error-correction level '{text}' (use L, M, Q or H)")
            }
        }
    }
}

impl std::error::Error for QrError {}

/// Encoded QR symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCode {
    pub version: u8,
    pub ecc: Ecc,
    pub size: usize,
    /// `modules[y][x]`, `true` = dark. Does not include the quiet zone.
    pub modules: Vec<Vec<bool>>,
    /// Mask pattern 0..=7 selected by the penalty score.
    pub mask: u8,
    /// Selected segment encoding mode.
    pub mode: QrMode,
    /// Whether a UTF-8 ECI (assignment 26) header was emitted.
    pub utf8_eci: bool,
}

impl QrCode {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules
            .get(y)
            .and_then(|row| row.get(x))
            .copied()
            .unwrap_or(false)
    }

    /// Matrix rows as strings of `0` (light) and `1` (dark).
    pub fn to_matrix_strings(&self) -> Vec<String> {
        self.modules
            .iter()
            .map(|row| {
                row.iter()
                    .map(|&dark| if dark { '1' } else { '0' })
                    .collect::<String>()
            })
            .collect()
    }

    /// Render a clean SVG (4-module quiet zone, crisp edges, no external refs).
    pub fn to_svg(&self) -> String {
        let border = 4usize;
        let dim = self.size + border * 2;
        let scale = 4usize;
        let pixels = dim * scale;
        let mut path = String::new();
        for (y, row) in self.modules.iter().enumerate() {
            for (x, &dark) in row.iter().enumerate() {
                if dark {
                    path.push_str(&format!(
                        "M{},{}h{scale}v{scale}h-{scale}z",
                        (x + border) * scale,
                        (y + border) * scale
                    ));
                }
            }
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{pixels}\" height=\"{pixels}\" viewBox=\"0 0 {pixels} {pixels}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"QR code version {version} error correction {ecc}\"><rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/><path fill=\"#0b111a\" d=\"{path}\"/></svg>",
            version = self.version,
            ecc = self.ecc.as_str()
        )
    }
}

/// ECC codewords per block for versions 0..=40 (index 0 is a placeholder).
const ECC_CODEWORDS_PER_BLOCK: [[i16; 41]; 4] = [
    // L
    [-1, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    // M
    [-1, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28],
    // Q
    [-1, 13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    // H
    [-1, 17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
];

/// Number of error-correction blocks for versions 0..=40 (index 0 placeholder).
const NUM_ERROR_CORRECTION_BLOCKS: [[i16; 41]; 4] = [
    // L
    [-1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25],
    // M
    [-1, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
    // Q
    [-1, 1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
    // H
    [-1, 1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];

#[derive(Debug, Clone, Copy)]
struct VersionInfo {
    total_codewords: usize,
    ecc_per_block: usize,
    blocks: usize,
}

impl VersionInfo {
    fn data_codewords(&self) -> usize {
        self.total_codewords - self.ecc_per_block * self.blocks
    }

    /// Data-codeword lengths per block: `(short_count, short_len, long_count, long_len)`.
    fn block_layout(&self) -> (usize, usize, usize, usize) {
        let short_total = self.total_codewords / self.blocks;
        let long_count = self.total_codewords % self.blocks;
        let short_count = self.blocks - long_count;
        let short_data = short_total - self.ecc_per_block;
        (short_count, short_data, long_count, short_data + 1)
    }

    /// Byte-mode payload capacity for `eci` (UTF-8 ECI header) payloads.
    #[cfg(test)]
    fn capacity_bytes(version: u8, info: &VersionInfo, eci: bool) -> usize {
        max_units(version, QrMode::Byte, info, eci)
    }
}

/// Number of data modules (raw bits) available in a symbol of `version`.
fn num_raw_data_modules(version: u8) -> usize {
    let v = usize::from(version);
    let mut result = (16 * v + 128) * v + 64;
    if v >= 2 {
        let num_align = v / 7 + 2;
        result -= (25 * num_align - 10) * num_align - 55;
        if v >= 7 {
            result -= 36;
        }
    }
    result
}

fn version_info(version: u8, ecc: Ecc) -> Option<VersionInfo> {
    if !(1..=MAX_VERSION).contains(&version) {
        return None;
    }
    let idx = usize::from(version);
    let table = ecc.table_index();
    let ecc_per_block = ECC_CODEWORDS_PER_BLOCK[table][idx];
    let blocks = NUM_ERROR_CORRECTION_BLOCKS[table][idx];
    if ecc_per_block <= 0 || blocks <= 0 {
        return None;
    }
    Some(VersionInfo {
        total_codewords: num_raw_data_modules(version) / 8,
        ecc_per_block: ecc_per_block as usize,
        blocks: blocks as usize,
    })
}

/// Alignment-pattern center coordinates for any version 1..=40.
fn alignment_positions(version: u8) -> Vec<usize> {
    if version <= 1 {
        return Vec::new();
    }
    let v = usize::from(version);
    let num_align = v / 7 + 2;
    let step = if v == 32 {
        26
    } else {
        (v * 4 + num_align * 2 + 1) / (num_align * 2 - 2) * 2
    };
    let size = v * 4 + 17;
    let mut result = vec![6usize; num_align];
    let mut pos = size - 7;
    for i in (1..num_align).rev() {
        result[i] = pos;
        pos -= step;
    }
    result
}

/// Choose the most compact standard segment mode for a UTF-8 payload. Numeric
/// payloads use numeric mode, ASCII strings inside the 45-character
/// alphanumeric set use alphanumeric mode, and everything else uses byte mode
/// (with UTF-8 ECI assignment 26 when non-ASCII).
fn select_mode(text: &str) -> (QrMode, bool) {
    if !text.is_ascii() {
        return (QrMode::Byte, true);
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        (QrMode::Numeric, false)
    } else if text.bytes().all(|byte| alphanumeric_value(byte).is_some()) {
        (QrMode::Alphanumeric, false)
    } else {
        (QrMode::Byte, false)
    }
}

/// Maximum number of payload characters/bytes representable in one segment of
/// `mode` at `version` for a [`VersionInfo`], accounting for the optional ECI
/// header. Numeric/alphanumeric counts are characters; byte counts are bytes.
fn max_units(version: u8, mode: QrMode, info: &VersionInfo, utf8_eci: bool) -> usize {
    let data_bits = info.data_codewords() * 8;
    let overhead = if utf8_eci { 12 } else { 0 } + 4 + mode.count_bits(version);
    if data_bits <= overhead {
        return 0;
    }
    let available = data_bits - overhead;
    match mode {
        QrMode::Byte => available / 8,
        QrMode::Numeric => {
            let groups = available / 10;
            let remainder = available % 10;
            let tail = match remainder {
                7..=9 => 2,
                4..=6 => 1,
                _ => 0,
            };
            groups * 3 + tail
        }
        QrMode::Alphanumeric => {
            let pairs = available / 11;
            let remainder = available % 11;
            pairs * 2 + usize::from(remainder >= 6)
        }
    }
}

/// Encode `text` (UTF-8 bytes) with the default ECC level L, choosing the most
/// compact mode (numeric / alphanumeric / byte) and the smallest version that
/// fits (1..=40).
pub fn encode_text(text: &str) -> Result<QrCode, QrError> {
    encode_text_with_ecc(text, Ecc::L)
}

/// Encode `text` (UTF-8 bytes) with a specific ECC level, choosing the most
/// compact mode and smallest version that fits (1..=40). Non-ASCII payloads
/// prepend a UTF-8 ECI header before the byte-mode segment.
pub fn encode_text_with_ecc(text: &str, ecc: Ecc) -> Result<QrCode, QrError> {
    if text.is_empty() {
        return Err(QrError::Empty);
    }
    let (mode, utf8_eci) = select_mode(text);
    let units = if mode == QrMode::Byte {
        text.len()
    } else {
        text.chars().count()
    };
    let mut chosen: Option<(u8, VersionInfo)> = None;
    for version in 1..=MAX_VERSION {
        let info = version_info(version, ecc).ok_or(QrError::TooLong {
            bytes: units,
            ecc: ecc.as_str(),
            max: MAX_BYTES,
        })?;
        if units <= max_units(version, mode, &info, utf8_eci) {
            chosen = Some((version, info));
            break;
        }
    }
    let Some((version, info)) = chosen else {
        let max = version_info(MAX_VERSION, ecc)
            .map(|info| max_units(MAX_VERSION, mode, &info, utf8_eci))
            .unwrap_or(0);
        return Err(QrError::TooLong {
            bytes: units,
            ecc: ecc.as_str(),
            max,
        });
    };
    let data_codewords = build_data_codewords(text, mode, version, &info, utf8_eci);
    debug_assert_eq!(data_codewords.len(), info.data_codewords());
    let all_codewords = interleave_blocks(&data_codewords, &info);

    let size = 17 + 4 * usize::from(version);
    let (func, _) = build_function_matrix(version, size);
    let mut raw_bits = Vec::with_capacity(all_codewords.len() * 8);
    for byte in &all_codewords {
        for bit in (0..8).rev() {
            raw_bits.push((byte >> bit) & 1 != 0);
        }
    }
    let mut data_matrix = vec![vec![None; size]; size];
    let mut bit_index = 0usize;
    let mut right = size as i64 - 1;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        let upward = ((right + 1) & 2) == 0;
        for vert in 0..size {
            let y = if upward { size - 1 - vert } else { vert };
            for j in 0..2 {
                let x = (right - j) as usize;
                if !func[y][x].1 {
                    let bit = if bit_index < raw_bits.len() {
                        raw_bits[bit_index]
                    } else {
                        false
                    };
                    bit_index += 1;
                    data_matrix[y][x] = Some(bit);
                }
            }
        }
        right -= 2;
    }

    let mut best: Option<(u32, u8, Vec<Vec<bool>>)> = None;
    for mask in 0..8u8 {
        let mut candidate = vec![vec![false; size]; size];
        for y in 0..size {
            for x in 0..size {
                let (value, is_function) = func[y][x];
                candidate[y][x] = if is_function {
                    value
                } else {
                    let raw = data_matrix[y][x].unwrap_or(false);
                    raw ^ mask_bit(mask, x, y)
                };
            }
        }
        // Format information is mask-dependent and included in the penalty
        // evaluation (matching the reference `qrcode` encoder vectors).
        draw_format_bits(&mut candidate, size, ecc, mask);
        let penalty = penalty_score(&candidate);
        let better = match &best {
            None => true,
            Some((best_penalty, best_mask, _)) => {
                penalty < *best_penalty || (penalty == *best_penalty && mask < *best_mask)
            }
        };
        if better {
            best = Some((penalty, mask, candidate));
        }
    }
    let (_, mask, modules) = best.expect("at least one mask candidate");
    Ok(QrCode {
        version,
        ecc,
        size,
        modules,
        mask,
        mode,
        utf8_eci,
    })
}

/// Build the final data codewords (optional UTF-8 ECI, chosen segment mode,
/// character count, payload, terminator, bit padding, pad bytes).
fn build_data_codewords(
    text: &str,
    mode: QrMode,
    version: u8,
    info: &VersionInfo,
    utf8_eci: bool,
) -> Vec<u8> {
    let total_bits = info.data_codewords() * 8;
    let mut bits: Vec<bool> = Vec::with_capacity(total_bits);
    if utf8_eci {
        push_bits(&mut bits, 0b0111, 4); // ECI mode indicator
        push_bits(&mut bits, 0b0001_1010, 8); // ECI assignment 26 (UTF-8), 1-byte form
    }
    push_bits(&mut bits, mode.indicator(), 4);
    let bytes = text.as_bytes();
    let units = if mode == QrMode::Byte {
        bytes.len()
    } else {
        text.chars().count()
    };
    push_bits(&mut bits, units as u32, mode.count_bits(version));
    match mode {
        QrMode::Byte => {
            for &byte in bytes {
                push_bits(&mut bits, u32::from(byte), 8);
            }
        }
        QrMode::Numeric => {
            let mut index = 0usize;
            while index + 3 <= bytes.len() {
                let value = u32::from(bytes[index] - b'0') * 100
                    + u32::from(bytes[index + 1] - b'0') * 10
                    + u32::from(bytes[index + 2] - b'0');
                push_bits(&mut bits, value, 10);
                index += 3;
            }
            let remaining = bytes.len() - index;
            if remaining == 2 {
                let value = u32::from(bytes[index] - b'0') * 10 + u32::from(bytes[index + 1] - b'0');
                push_bits(&mut bits, value, 7);
            } else if remaining == 1 {
                push_bits(&mut bits, u32::from(bytes[index] - b'0'), 4);
            }
        }
        QrMode::Alphanumeric => {
            let mut index = 0usize;
            while index + 2 <= bytes.len() {
                let first = alphanumeric_value(bytes[index]).unwrap_or(0);
                let second = alphanumeric_value(bytes[index + 1]).unwrap_or(0);
                push_bits(&mut bits, first * 45 + second, 11);
                index += 2;
            }
            if index < bytes.len() {
                push_bits(&mut bits, alphanumeric_value(bytes[index]).unwrap_or(0), 6);
            }
        }
    }
    let terminator = 4.min(total_bits.saturating_sub(bits.len()));
    push_bits(&mut bits, 0, terminator);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut codewords: Vec<u8> = bits
        .chunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0u8, |acc, &bit| (acc << 1) | u8::from(bit))
        })
        .collect();
    let mut pad = [0xECu8, 0x11].into_iter().cycle();
    while codewords.len() < info.data_codewords() {
        if let Some(byte) = pad.next() {
            codewords.push(byte);
        }
    }
    codewords
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push((value >> shift) & 1 != 0);
    }
}

/// GF(256) multiplication with the QR primitive polynomial x^8+x^4+x^3+x^2+1.
fn gf_mul(a: u8, b: u8) -> u8 {
    let mut x = u16::from(a);
    let mut y = u16::from(b);
    let mut z = 0u16;
    for _ in 0..8 {
        if y & 1 != 0 {
            z ^= x;
        }
        let hi = x & 0x80 != 0;
        x = (x << 1) & 0xFF;
        if hi {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    z as u8
}

/// Reed–Solomon generator polynomial of the given degree, leading term first.
fn rs_generator(degree: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; g.len() + 1];
        for (j, &coef) in g.iter().enumerate() {
            next[j] ^= coef;
            next[j + 1] ^= gf_mul(coef, root);
        }
        g = next;
        root = gf_mul(root, 0x02);
    }
    g
}

/// Reed–Solomon remainder (error-correction codewords) of `data`.
fn rs_remainder(data: &[u8], degree: usize) -> Vec<u8> {
    let gen = rs_generator(degree);
    let mut rem = vec![0u8; degree];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.remove(0);
        rem.push(0);
        if factor != 0 {
            for (i, slot) in rem.iter_mut().enumerate() {
                *slot ^= gf_mul(gen[i + 1], factor);
            }
        }
    }
    rem
}

/// Split data into RS blocks, append ECC per block and interleave.
fn interleave_blocks(data: &[u8], info: &VersionInfo) -> Vec<u8> {
    let (short_count, short_data, long_count, long_data) = info.block_layout();
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(info.blocks);
    let mut ecc_blocks: Vec<Vec<u8>> = Vec::with_capacity(info.blocks);
    let mut offset = 0usize;
    for index in 0..info.blocks {
        let len = if index < short_count { short_data } else { long_data };
        let block = &data[offset..offset + len];
        offset += len;
        data_blocks.push(block);
        ecc_blocks.push(rs_remainder(block, info.ecc_per_block));
    }
    debug_assert_eq!(short_count + long_count, info.blocks);
    let max_data = short_data.max(long_data);
    let mut out = Vec::with_capacity(info.total_codewords);
    for i in 0..max_data {
        for block in &data_blocks {
            if i < block.len() {
                out.push(block[i]);
            }
        }
    }
    for i in 0..info.ecc_per_block {
        for block in &ecc_blocks {
            out.push(block[i]);
        }
    }
    out
}

fn set_func(func: &mut [Vec<(bool, bool)>], x: usize, y: usize, value: bool) {
    func[y][x] = (value, true);
}

fn draw_finder_pattern(func: &mut [Vec<(bool, bool)>], size: usize, ox: usize, oy: usize) {
    for dy in -1i64..=7 {
        for dx in -1i64..=7 {
            let x = ox as i64 + dx;
            let y = oy as i64 + dy;
            if x < 0 || y < 0 || x >= size as i64 || y >= size as i64 {
                continue;
            }
            let inside = (0..=6).contains(&dx) && (0..=6).contains(&dy);
            let dark = inside
                && (dx == 0
                    || dx == 6
                    || dy == 0
                    || dy == 6
                    || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
            set_func(func, x as usize, y as usize, dark);
        }
    }
}

/// Build the function-pattern grid. Returns `(cells, data_slot_count)` where
/// each cell is `(value, is_function)`.
fn build_function_matrix(version: u8, size: usize) -> (Vec<Vec<(bool, bool)>>, usize) {
    let mut func = vec![vec![(false, false); size]; size];
    draw_finder_pattern(&mut func, size, 0, 0);
    draw_finder_pattern(&mut func, size, size - 7, 0);
    draw_finder_pattern(&mut func, size, 0, size - 7);

    let positions = alignment_positions(version);
    for &cy in &positions {
        for &cx in &positions {
            // Skip only the three combinations overlapping finder patterns;
            // alignment patterns on the timing row/column overwrite timing.
            if (cx == 6 && cy == 6)
                || (cx == 6 && cy == size - 7)
                || (cx == size - 7 && cy == 6)
            {
                continue;
            }
            for dy in -2i64..=2 {
                for dx in -2i64..=2 {
                    let x = (cx as i64 + dx) as usize;
                    let y = (cy as i64 + dy) as usize;
                    let dark = dx.abs() == 2 || dy.abs() == 2 || (dx == 0 && dy == 0);
                    set_func(&mut func, x, y, dark);
                }
            }
        }
    }

    for i in 0..size {
        if !func[i][6].1 {
            set_func(&mut func, 6, i, i % 2 == 0);
        }
        if !func[6][i].1 {
            set_func(&mut func, i, 6, i % 2 == 0);
        }
    }

    {
        let mut placeholder = vec![vec![false; size]; size];
        draw_format_bits(&mut placeholder, size, Ecc::L, 0);
        for y in 0..size {
            for x in 0..size {
                if is_format_position(x, y, size) || (x == 8 && y == size - 8) {
                    func[y][x] = (placeholder[y][x], true);
                }
            }
        }
    }

    if version >= 7 {
        let mut rem = u32::from(version);
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let bits = (u32::from(version) << 12) | rem;
        for i in 0..18usize {
            let bit = (bits >> i) & 1 != 0;
            let a = size - 11 + i % 3;
            let b = i / 3;
            set_func(&mut func, a, b, bit);
            set_func(&mut func, b, a, bit);
        }
    }

    let data_slots = func
        .iter()
        .flatten()
        .filter(|(_, is_function)| !*is_function)
        .count();
    (func, data_slots)
}

fn is_format_position(x: usize, y: usize, size: usize) -> bool {
    if (x == 8 && y <= 8 && y != 6) || (y == 8 && x <= 8 && x != 6) {
        return true;
    }
    if y == 8 && x >= size - 8 {
        return true;
    }
    if x == 8 && y >= size - 7 {
        return true;
    }
    false
}

/// Draw the 15-bit BCH(15,5) format information for `ecc` and `mask` (both
/// copies plus the always-dark module).
fn draw_format_bits(modules: &mut [Vec<bool>], size: usize, ecc: Ecc, mask: u8) {
    let data = (ecc.format_bits() << 3) | u32::from(mask & 0b111);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;
    let bit = |i: u32| (bits >> i) & 1 != 0;
    let mut set = |x: usize, y: usize, value: bool| {
        modules[y][x] = value;
    };
    for i in 0..=5u32 {
        set(8, i as usize, bit(i));
    }
    set(8, 7, bit(6));
    set(8, 8, bit(7));
    set(7, 8, bit(8));
    for i in 9..15u32 {
        set((14 - i) as usize, 8, bit(i));
    }
    for i in 0..8u32 {
        set(size - 1 - i as usize, 8, bit(i));
    }
    for i in 8..15u32 {
        set(8, size - 15 + i as usize, bit(i));
    }
    set(8, size - 8, true);
}

/// Data mask predicates per ISO/IEC 18004 table 10.
fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (x / 3 + y / 2) % 2 == 0,
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
        7 => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
        _ => false,
    }
}

/// Penalty score for mask selection (rules N1..N4).
fn penalty_score(modules: &[Vec<bool>]) -> u32 {
    let size = modules.len();
    let mut penalty = 0u32;
    for y in 0..size {
        let mut run = 1u32;
        for x in 1..size {
            if modules[y][x] == modules[y][x - 1] {
                run += 1;
                if run == 5 {
                    penalty += 3;
                } else if run > 5 {
                    penalty += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for x in 0..size {
        let mut run = 1u32;
        for y in 1..size {
            if modules[y][x] == modules[y - 1][x] {
                run += 1;
                if run == 5 {
                    penalty += 3;
                } else if run > 5 {
                    penalty += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = modules[y][x];
            if modules[y][x + 1] == c && modules[y + 1][x] == c && modules[y + 1][x + 1] == c {
                penalty += 3;
            }
        }
    }
    let pattern_a = [true, false, true, true, true, false, true, false, false, false, false];
    let pattern_b = [false, false, false, false, true, false, true, true, true, false, true];
    for y in 0..size {
        for x in 0..size.saturating_sub(10) {
            let window: Vec<bool> = (0..11).map(|i| modules[y][x + i]).collect();
            if window == pattern_a {
                penalty += 40;
            }
            if window == pattern_b {
                penalty += 40;
            }
        }
    }
    for x in 0..size {
        for y in 0..size.saturating_sub(10) {
            let window: Vec<bool> = (0..11).map(|i| modules[y + i][x]).collect();
            if window == pattern_a {
                penalty += 40;
            }
            if window == pattern_b {
                penalty += 40;
            }
        }
    }
    let dark = modules.iter().flatten().filter(|&&m| m).count();
    let total = size * size;
    let percent = dark * 100 / total;
    let deviation = (percent as i64 - 50).unsigned_abs() as u32;
    penalty += (deviation / 5) * 10;
    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent test-side decoder: reads format bits, recovers ECC level and
    /// mask, unmasks, deinterleaves, verifies RS syndromes and extracts the
    /// byte-mode payload (skipping a UTF-8 ECI header when present).
    fn decode_payload(code: &QrCode) -> Result<Vec<u8>, String> {
        let size = code.size;
        let mut copy1 = Vec::new();
        for i in 0..=5 {
            copy1.push(code.modules[i][8]);
        }
        copy1.push(code.modules[7][8]);
        copy1.push(code.modules[8][8]);
        copy1.push(code.modules[8][7]);
        for i in 9..15 {
            copy1.push(code.modules[8][14 - i]);
        }
        let mut copy2 = Vec::new();
        for i in 0..8 {
            copy2.push(code.modules[8][size - 1 - i]);
        }
        for i in 8..15 {
            copy2.push(code.modules[size - 15 + i][8]);
        }
        if copy1 != copy2 {
            return Err("format information copies differ".into());
        }
        let mut format_bits = 0u32;
        for (i, &bit) in copy1.iter().enumerate() {
            if bit {
                format_bits |= 1 << i;
            }
        }
        let unmasked = format_bits ^ 0x5412;
        let data = unmasked >> 10;
        let rem_expected = unmasked & 0x3FF;
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        if (rem & 0x3FF) != rem_expected {
            return Err("format BCH check failed".into());
        }
        let ecc_bits = (data >> 3) & 0b11;
        let mask = (data & 0b111) as u8;
        let ecc = Ecc::from_format_bits(ecc_bits).ok_or("bad ECC format bits")?;
        if ecc != code.ecc {
            return Err(format!("ECC mismatch: format {ecc}, struct {}", code.ecc));
        }
        if mask != code.mask {
            return Err(format!("mask mismatch: format {mask}, struct {}", code.mask));
        }
        let info = version_info(code.version, ecc).ok_or("bad version/ECC")?;
        let (func, _) = build_function_matrix(code.version, size);
        let mut bits = Vec::new();
        let mut right = size as i64 - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            let upward = ((right + 1) & 2) == 0;
            for vert in 0..size {
                let y = if upward { size - 1 - vert } else { vert };
                for j in 0..2 {
                    let x = (right - j) as usize;
                    if !func[y][x].1 {
                        bits.push(code.modules[y][x] ^ mask_bit(mask, x, y));
                    }
                }
            }
            right -= 2;
        }
        let mut codewords = Vec::new();
        for chunk in bits.chunks(8) {
            if chunk.len() < 8 {
                break;
            }
            let mut byte = 0u8;
            for &b in chunk {
                byte = (byte << 1) | u8::from(b);
            }
            codewords.push(byte);
        }
        codewords.truncate(info.total_codewords);
        let (short_count, short_data, _long_count, long_data) = info.block_layout();
        let data_lens: Vec<usize> = (0..info.blocks)
            .map(|index| if index < short_count { short_data } else { long_data })
            .collect();
        let mut blocks: Vec<Vec<u8>> = data_lens
            .iter()
            .map(|len| Vec::with_capacity(len + info.ecc_per_block))
            .collect();
        let mut pos = 0usize;
        let max_data = short_data.max(long_data);
        for i in 0..max_data {
            for (b, block) in blocks.iter_mut().enumerate() {
                if i < data_lens[b] {
                    block.push(codewords[pos]);
                    pos += 1;
                }
            }
        }
        for _ in 0..info.ecc_per_block {
            for block in blocks.iter_mut() {
                block.push(codewords[pos]);
                pos += 1;
            }
        }
        for block in &blocks {
            let data_part = &block[..block.len() - info.ecc_per_block];
            let ecc_part = &block[block.len() - info.ecc_per_block..];
            if rs_remainder(data_part, info.ecc_per_block) != ecc_part {
                return Err("RS remainder mismatch".into());
            }
            let mut root = 1u8;
            for _ in 0..info.ecc_per_block {
                let mut acc = 0u8;
                for &byte in block.iter() {
                    acc = gf_mul(acc, root) ^ byte;
                }
                if acc != 0 {
                    return Err("RS syndrome non-zero".into());
                }
                root = gf_mul(root, 0x02);
            }
        }
        let mut data_codewords = Vec::new();
        for block in blocks {
            data_codewords.extend_from_slice(&block[..block.len() - info.ecc_per_block]);
        }
        let mut stream = Vec::new();
        for byte in data_codewords {
            for bit in (0..8).rev() {
                stream.push((byte >> bit) & 1 != 0);
            }
        }
        let mut cursor = 0usize;
        let mut mode = read_bits(&stream, cursor, 4)?;
        cursor += 4;
        let mut saw_eci = false;
        if mode == 0b0111 {
            let first = read_bits(&stream, cursor, 8)?;
            cursor += 8;
            if first & 0x80 == 0 {
                if first != 26 {
                    return Err(format!("unexpected ECI assignment {first}"));
                }
            } else {
                return Err("unsupported multi-byte ECI".into());
            }
            saw_eci = true;
            mode = read_bits(&stream, cursor, 4)?;
            cursor += 4;
        }
        if saw_eci != code.utf8_eci {
            return Err("ECI header mismatch".into());
        }
        let expected_mode = match code.mode {
            QrMode::Numeric => 0b0001,
            QrMode::Alphanumeric => 0b0010,
            QrMode::Byte => 0b0100,
        };
        if mode != expected_mode {
            return Err(format!("mode mismatch: stream {mode:04b}, struct {:?}", code.mode));
        }
        let count_bits = code.mode.count_bits(code.version);
        let count = read_bits(&stream, cursor, count_bits)? as usize;
        cursor += count_bits;
        let mut out = Vec::new();
        match code.mode {
            QrMode::Byte => {
                out.reserve(count);
                for _ in 0..count {
                    let byte = read_bits(&stream, cursor, 8)?;
                    cursor += 8;
                    out.push(byte as u8);
                }
            }
            QrMode::Numeric => {
                out.reserve(count);
                let mut remaining = count;
                while remaining > 0 {
                    if remaining >= 3 {
                        let value = read_bits(&stream, cursor, 10)?;
                        cursor += 10;
                        if value > 999 {
                            return Err("numeric group out of range".into());
                        }
                        out.push(b'0' + (value / 100) as u8);
                        out.push(b'0' + ((value / 10) % 10) as u8);
                        out.push(b'0' + (value % 10) as u8);
                        remaining -= 3;
                    } else if remaining == 2 {
                        let value = read_bits(&stream, cursor, 7)?;
                        cursor += 7;
                        if value > 99 {
                            return Err("numeric pair out of range".into());
                        }
                        out.push(b'0' + (value / 10) as u8);
                        out.push(b'0' + (value % 10) as u8);
                        remaining -= 2;
                    } else {
                        let value = read_bits(&stream, cursor, 4)?;
                        cursor += 4;
                        if value > 9 {
                            return Err("numeric digit out of range".into());
                        }
                        out.push(b'0' + value as u8);
                        remaining -= 1;
                    }
                }
            }
            QrMode::Alphanumeric => {
                out.reserve(count);
                const CHARS: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
                let mut remaining = count;
                while remaining > 0 {
                    if remaining >= 2 {
                        let value = read_bits(&stream, cursor, 11)? as usize;
                        cursor += 11;
                        if value >= 45 * 45 {
                            return Err("alphanumeric pair out of range".into());
                        }
                        out.push(CHARS[value / 45]);
                        out.push(CHARS[value % 45]);
                        remaining -= 2;
                    } else {
                        let value = read_bits(&stream, cursor, 6)? as usize;
                        cursor += 6;
                        if value >= 45 {
                            return Err("alphanumeric symbol out of range".into());
                        }
                        out.push(CHARS[value]);
                        remaining -= 1;
                    }
                }
            }
        }
        Ok(out)
    }

    fn read_bits(bits: &[bool], start: usize, count: usize) -> Result<u32, String> {
        if start + count > bits.len() {
            return Err("data stream ended early".into());
        }
        let mut value = 0u32;
        for i in 0..count {
            value = (value << 1) | u32::from(bits[start + i]);
        }
        Ok(value)
    }

    fn assert_symbol(code: &QrCode, expected_payload: &str) {
        assert_eq!(code.size, 17 + 4 * usize::from(code.version));
        assert_eq!(code.modules.len(), code.size);
        assert!(code.modules.iter().all(|row| row.len() == code.size));
        let n = code.size;
        for (cx, cy) in [(3usize, 3usize), (n - 4, 3), (3, n - 4)] {
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    assert!(code.dark((cx as i64 + dx) as usize, (cy as i64 + dy) as usize));
                }
            }
            for d in -3i64..=3 {
                for (x, y) in [
                    (cx as i64 + d, cy as i64 - 3),
                    (cx as i64 + d, cy as i64 + 3),
                    (cx as i64 - 3, cy as i64 + d),
                    (cx as i64 + 3, cy as i64 + d),
                ] {
                    assert!(code.dark(x as usize, y as usize), "finder ring");
                }
            }
        }
        assert!(code.dark(8, 4 * usize::from(code.version) + 9), "dark module");
        let aligns = alignment_positions(code.version);
        let overwritten = |i: usize| -> bool {
            aligns
                .iter()
                .any(|&c| c != 6 && c != n - 7 && (i as i64 - c as i64).abs() <= 2)
        };
        for i in 8..n - 8 {
            if !overwritten(i) {
                assert_eq!(code.dark(i, 6), i % 2 == 0, "horizontal timing {i}");
                assert_eq!(code.dark(6, i), i % 2 == 0, "vertical timing {i}");
            }
        }
        assert_eq!(code.mode, select_mode(expected_payload).0, "mode for {expected_payload:?}");
        let decoded = decode_payload(code).unwrap_or_else(|err| panic!("decode {expected_payload:?}: {err}"));
        assert_eq!(decoded, expected_payload.as_bytes());
    }

    #[test]
    fn encoder_round_trips_known_and_multi_version_payloads() {
        let payloads = [
            "HELLO WORLD",
            "https://example.test/packages/1/index.m3u8",
            "http://127.0.0.1:18000/preview/hls.html?stream=/packages/12/variants/7/index.m3u8&variant=7",
            &"A".repeat(17),
            &"b".repeat(18),
            &"C".repeat(106),
            &"d".repeat(107),
            &"E".repeat(230),
            &"f".repeat(231),
            &"G".repeat(271),
            &"j".repeat(271),
            &"h".repeat(1000),
            &"Z".repeat(MAX_ALPHANUMERIC_CHARS),
            &"z".repeat(MAX_BYTES),
        ];
        let mut seen_versions = std::collections::BTreeSet::new();
        for payload in payloads {
            let code = encode_text(payload).unwrap_or_else(|err| panic!("{payload}: {err}"));
            seen_versions.insert(code.version);
            assert_symbol(&code, payload);
        }
        for version in [1u8, 2, 10, 40] {
            assert!(seen_versions.contains(&version), "expected version {version} among {seen_versions:?}");
        }
    }

    #[test]
    fn all_ecc_levels_round_trip_and_choose_expected_versions() {
        // Known byte-mode capacities for ECC level L at the extremes.
        assert_eq!(VersionInfo::capacity_bytes(1, &version_info(1, Ecc::L).unwrap(), false), 17);
        assert_eq!(VersionInfo::capacity_bytes(1, &version_info(1, Ecc::M).unwrap(), false), 14);
        assert_eq!(VersionInfo::capacity_bytes(1, &version_info(1, Ecc::Q).unwrap(), false), 11);
        assert_eq!(VersionInfo::capacity_bytes(1, &version_info(1, Ecc::H).unwrap(), false), 7);
        assert_eq!(VersionInfo::capacity_bytes(40, &version_info(40, Ecc::L).unwrap(), false), 2953);
        assert_eq!(VersionInfo::capacity_bytes(40, &version_info(40, Ecc::M).unwrap(), false), 2331);
        assert_eq!(VersionInfo::capacity_bytes(40, &version_info(40, Ecc::Q).unwrap(), false), 1663);
        assert_eq!(VersionInfo::capacity_bytes(40, &version_info(40, Ecc::H).unwrap(), false), 1273);
        assert_eq!(MAX_BYTES, 2953);
        for ecc in Ecc::ALL {
            for payload in ["A", "Hello, QR!", &"x".repeat(60), &"y".repeat(500)] {
                let code = encode_text_with_ecc(payload, ecc)
                    .unwrap_or_else(|err| panic!("{ecc} {payload}: {err}"));
                assert_eq!(code.ecc, ecc);
                assert_symbol(&code, payload);
            }
        }
        let exact_max = "z".repeat(MAX_BYTES);
        let code = encode_text(&exact_max).unwrap();
        assert_eq!(code.version, 40);
        assert_symbol(&code, &exact_max);
        match encode_text(&"z".repeat(MAX_BYTES + 1)) {
            Err(QrError::TooLong { bytes, ecc, max }) => {
                assert_eq!(bytes, MAX_BYTES + 1);
                assert_eq!(ecc, "L");
                assert_eq!(max, MAX_BYTES);
            }
            other => panic!("expected TooLong, got {other:?}"),
        }
        match encode_text_with_ecc(&"z".repeat(1274), Ecc::H) {
            Err(QrError::TooLong { max, ecc, .. }) => {
                assert_eq!(max, 1273);
                assert_eq!(ecc, "H");
            }
            other => panic!("expected TooLong, got {other:?}"),
        }
        assert_eq!(Ecc::parse("q"), Some(Ecc::Q));
        assert_eq!(Ecc::parse("HIGH"), Some(Ecc::H));
        assert_eq!(Ecc::parse("bogus"), None);
        assert!(matches!(
            encode_text_with_ecc("x", Ecc::L),
            Ok(code) if code.ecc == Ecc::L
        ));
    }

    #[test]
    fn utf8_eci_header_is_emitted_for_non_ascii_payloads() {
        for payload in ["你好，世界", "Café — naïve", "QR 🎉 日本語", "ünïcödé"] {
            let utf8_code = encode_text_with_ecc(payload, Ecc::M).unwrap();
            assert!(utf8_code.utf8_eci, "non-ASCII payload must use ECI 26");
            assert_symbol(&utf8_code, payload);
        }
        let ascii = encode_text("ASCII only").unwrap();
        assert!(!ascii.utf8_eci);
        assert_symbol(&ascii, "ASCII only");
        // ECI header consumes 12 bits; capacity is one byte smaller.
        let info = version_info(1, Ecc::L).unwrap();
        assert_eq!(VersionInfo::capacity_bytes(1, &info, true), 16);
        assert_eq!(VersionInfo::capacity_bytes(1, &info, false), 17);
        let sixteen = "é".repeat(7) + "aa"; // 16 UTF-8 bytes
        assert_eq!(sixteen.len(), 16);
        let code = encode_text(&sixteen).unwrap();
        assert!(code.utf8_eci);
        assert_eq!(code.version, 1);
        assert_symbol(&code, &sixteen);
    }

    #[test]
    fn alignment_patterns_and_high_versions_are_valid() {
        assert_eq!(alignment_positions(1), Vec::<usize>::new());
        assert_eq!(alignment_positions(2), vec![6, 18]);
        assert_eq!(alignment_positions(7), vec![6, 22, 38]);
        assert_eq!(alignment_positions(32), vec![6, 34, 60, 86, 112, 138]);
        let v40 = alignment_positions(40);
        assert_eq!(v40.len(), 7);
        assert_eq!(v40[0], 6);
        assert_eq!(*v40.last().unwrap(), 177 - 7);
        // Version 40 with each ECC level: version info bits + alignment matrix.
        for ecc in Ecc::ALL {
            let payload = format!("version-40-{ecc}-{}", "q".repeat(600));
            let code = encode_text_with_ecc(&payload, ecc).unwrap();
            assert!(code.version >= 10, "expected a high version, got {}", code.version);
            assert_symbol(&code, &payload);
        }
        // 2953-byte URL-like payload decodes back from a version-40 symbol.
        let url = format!("https://example.test/{}", "segment/".repeat(360));
        assert!(url.len() <= MAX_BYTES && url.len() > 2000);
        let code = encode_text(&url).unwrap();
        assert!(code.version >= 30);
        assert_symbol(&code, &url);
    }

    #[test]
    fn rejects_empty_and_emits_svg() {
        assert_eq!(encode_text(""), Err(QrError::Empty));
        let code = encode_text("OpenCapture Stream").unwrap();
        let rows = code.to_matrix_strings();
        assert_eq!(rows.len(), code.size);
        assert!(rows.iter().all(|row| row.len() == code.size && row.chars().all(|c| c == '0' || c == '1')));
        let svg = code.to_svg();
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("shape-rendering=\"crispEdges\""));
        assert!(svg.contains("aria-label=\"QR code version"));
        assert!(svg.contains("error correction L"));
        assert!(svg.contains("<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>"));
        assert!(svg.ends_with("</svg>"));
        assert!(!svg.contains("<script"));
    }

    #[test]
    fn format_bits_match_qr_spec_vectors() {
        let expected_l = [
            "111011111000100",
            "111001011110011",
            "111110110101010",
            "111100010011101",
            "110011000101111",
            "110001100011000",
            "110110001000001",
            "110100101110110",
        ];
        for (mask, expected_bits) in expected_l.iter().enumerate() {
            let size = 21;
            let mut m = vec![vec![false; size]; size];
            draw_format_bits(&mut m, size, Ecc::L, mask as u8);
            let mut bits = [false; 15];
            for i in 0..=5 {
                bits[i] = m[i][8];
            }
            bits[6] = m[7][8];
            bits[7] = m[8][8];
            bits[8] = m[8][7];
            for i in 9..15 {
                bits[i] = m[8][14 - i];
            }
            let got: String = (0..15).rev().map(|i| if bits[i] { '1' } else { '0' }).collect();
            assert_eq!(&got, expected_bits, "L mask {mask}");
        }
        // Every ECC/mask combination round-trips its 5-bit data + BCH remainder.
        for ecc in Ecc::ALL {
            for mask in 0..8u8 {
                let size = 21;
                let mut m = vec![vec![false; size]; size];
                draw_format_bits(&mut m, size, ecc, mask);
                let mut format_bits = 0u32;
                for i in 0..=5 {
                    if m[i][8] {
                        format_bits |= 1 << i;
                    }
                }
                for (i, row, col) in [(6usize, 7usize, 8usize), (7, 8, 8), (8, 8, 7)] {
                    if m[row][col] {
                        format_bits |= 1 << i;
                    }
                }
                for i in 9..15 {
                    if m[8][14 - i] {
                        format_bits |= 1 << i;
                    }
                }
                let unmasked = format_bits ^ 0x5412;
                let data = unmasked >> 10;
                let expected_data = (ecc.format_bits() << 3) | u32::from(mask);
                assert_eq!(data, expected_data);
                let mut rem = data;
                for _ in 0..10 {
                    rem = (rem << 1) ^ ((rem >> 9) * 0x537);
                }
                assert_eq!(rem & 0x3FF, unmasked & 0x3FF);
                assert!(m[size - 8][8], "dark module");
            }
        }
    }

    #[test]
    fn gf_and_rs_helpers_are_consistent() {
        assert_eq!(gf_mul(1, 1), 1);
        assert_eq!(gf_mul(2, 2), 4);
        let mut p = 1u8;
        for _ in 0..8 {
            p = gf_mul(p, 2);
        }
        assert_eq!(p, 0x1D);
        let data = [0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11];
        let rem = rs_remainder(&data, 10);
        assert_eq!(rem.len(), 10);
        let mut block = data.to_vec();
        block.extend_from_slice(&rem);
        let mut root = 1u8;
        for _ in 0..10 {
            let mut acc = 0u8;
            for &byte in &block {
                acc = gf_mul(acc, root) ^ byte;
            }
            assert_eq!(acc, 0);
            root = gf_mul(root, 2);
        }
    }

    #[test]
    fn numeric_and_alphanumeric_modes_compress_and_enforce_limits() {
        let info_l1 = version_info(1, Ecc::L).unwrap();
        assert_eq!(max_units(1, QrMode::Numeric, &info_l1, false), 41);
        assert_eq!(max_units(1, QrMode::Alphanumeric, &info_l1, false), 25);
        assert_eq!(max_units(1, QrMode::Byte, &info_l1, false), 17);
        let info_l40 = version_info(40, Ecc::L).unwrap();
        assert_eq!(max_units(40, QrMode::Numeric, &info_l40, false), MAX_NUMERIC_CHARS);
        assert_eq!(max_units(40, QrMode::Alphanumeric, &info_l40, false), MAX_ALPHANUMERIC_CHARS);
        assert_eq!(max_units(40, QrMode::Byte, &info_l40, false), MAX_BYTES);

        // Numeric mode: groups of 3/2/1 digits and version boundary at 41/42.
        let numeric = "0123456789".repeat(4) + "123"; // 43 digits
        let code = encode_text(&numeric).unwrap();
        assert_eq!(code.mode, QrMode::Numeric);
        assert_eq!(code.version, 2);
        assert!(!code.utf8_eci);
        assert_symbol(&code, &numeric);
        let n41 = "8".repeat(41);
        let code41 = encode_text(&n41).unwrap();
        assert_eq!((code41.mode, code41.version), (QrMode::Numeric, 1));
        assert_symbol(&code41, &n41);
        let n42 = "8".repeat(42);
        let code42 = encode_text(&n42).unwrap();
        assert_eq!((code42.mode, code42.version), (QrMode::Numeric, 2));
        assert_symbol(&code42, &n42);
        // Numeric maximum at version 40-L: 7089 digits; 7090 rejected.
        let numeric_max = "7".repeat(MAX_NUMERIC_CHARS);
        let code_max = encode_text(&numeric_max).unwrap();
        assert_eq!((code_max.mode, code_max.version), (QrMode::Numeric, 40));
        assert_symbol(&code_max, &numeric_max);
        match encode_text(&"7".repeat(MAX_NUMERIC_CHARS + 1)) {
            Err(QrError::TooLong { max, .. }) => assert_eq!(max, MAX_NUMERIC_CHARS),
            other => panic!("expected TooLong numeric, got {other:?}"),
        }

        // Alphanumeric mode: the full 45-character set, pairs + trailing single.
        let alnum = "HELLO WORLD $%*+-./: 0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let code = encode_text(alnum).unwrap();
        assert_eq!(code.mode, QrMode::Alphanumeric);
        assert_symbol(&code, alnum);
        let a25 = "A".repeat(25);
        let code25 = encode_text(&a25).unwrap();
        assert_eq!((code25.mode, code25.version), (QrMode::Alphanumeric, 1));
        assert_symbol(&code25, &a25);
        let a26 = "A".repeat(26);
        let code26 = encode_text(&a26).unwrap();
        assert_eq!((code26.mode, code26.version), (QrMode::Alphanumeric, 2));
        assert_symbol(&code26, &a26);
        let alnum_max = "A".repeat(MAX_ALPHANUMERIC_CHARS);
        let code_max = encode_text(&alnum_max).unwrap();
        assert_eq!((code_max.mode, code_max.version), (QrMode::Alphanumeric, 40));
        assert_symbol(&code_max, &alnum_max);
        match encode_text(&"A".repeat(MAX_ALPHANUMERIC_CHARS + 1)) {
            Err(QrError::TooLong { max, .. }) => assert_eq!(max, MAX_ALPHANUMERIC_CHARS),
            other => panic!("expected TooLong alphanumeric, got {other:?}"),
        }

        // Mixed/lowercase payloads fall back to byte mode without ECI.
        let code = encode_text("lowercase 123").unwrap();
        assert_eq!(code.mode, QrMode::Byte);
        assert!(!code.utf8_eci);
        assert_symbol(&code, "lowercase 123");
        // Mode selection applies to every ECC level.
        for ecc in Ecc::ALL {
            let numeric = encode_text_with_ecc("314159265358979323846", ecc).unwrap();
            assert_eq!(numeric.mode, QrMode::Numeric);
            assert_symbol(&numeric, "314159265358979323846");
            let alpha = encode_text_with_ecc("STREAM 2026-12-19", ecc).unwrap();
            assert_eq!(alpha.mode, QrMode::Alphanumeric);
            assert_symbol(&alpha, "STREAM 2026-12-19");
        }
    }

    #[test]
    fn known_vector_matrices_match_independent_encoder() {
        // Independent reference matrices generated with the separate
        // `qrcode` Python library (ISO/IEC 18004, standard padding) for
        // numeric (v1-M), alphanumeric (v1-Q) and byte (v2-L) payloads.
        // Exact matrix equality checks data encoding, Reed-Solomon blocks,
        // placement, mask selection and format information together; UTF-8
        // ECI payloads are covered by the independent decoder tests above.
    const KNOWN_VECTORS: &[(&str, &str, &str, u8, u8, &[&str])] = &[
        ("numeric", "M", "01234567", 1, 0, &[
            "111111100011101111111",
            "100000101110001000001",
            "101110100110001011101",
            "101110100101101011101",
            "101110101101101011101",
            "100000100001001000001",
            "111111101010101111111",
            "000000000000000000000",
            "101010100010100010010",
            "110100001011010100010",
            "000110111011011101110",
            "110011010101110110010",
            "001001110111011100001",
            "000000001010001000010",
            "111111100000100010001",
            "100000100010001001011",
            "101110101110101011101",
            "101110100101010101110",
            "101110101101011100101",
            "100000100001110111000",
            "111111101001011100101",
        ]),
        ("alnum", "Q", "HELLO WORLD 123", 1, 0, &[
            "111111101111001111111",
            "100000101001001000001",
            "101110101000001011101",
            "101110101101101011101",
            "101110101111001011101",
            "100000100010001000001",
            "111111101010101111111",
            "000000001111100000000",
            "011010110010001011111",
            "101110010111001100001",
            "001100101100111111000",
            "000110001101111101110",
            "001000101010000110101",
            "000000001001110000101",
            "111111101101101101100",
            "100000100010011101001",
            "101110101111110111111",
            "101110100001001100010",
            "101110101000101101001",
            "100000101011010001011",
            "111111100000110100001",
        ]),
        ("byte", "L", "https://example.test/x", 2, 4, &[
            "1111111010000111101111111",
            "1000001010011100001000001",
            "1011101011001011001011101",
            "1011101011101111001011101",
            "1011101001101101101011101",
            "1000001011100010001000001",
            "1111111010101010101111111",
            "0000000000110010000000000",
            "1100111000101001000101111",
            "0101000110000101010011010",
            "0011101001100011011101100",
            "1001110101001001010100110",
            "0100011110010010011101111",
            "1011110111101011100010010",
            "0001111001111111110111100",
            "0010000001010011000110110",
            "1100101100101001111111100",
            "0000000010000000100010000",
            "1111111001100000101010000",
            "1000001010101000100011111",
            "1011101011010110111111111",
            "1011101000001010011100111",
            "1011101000111111111001010",
            "1000001010010100001111110",
            "1111111010001101011000111",
        ]),
    ];
        for (name, ecc_text, payload, version, mask, matrix) in KNOWN_VECTORS {
            let ecc = Ecc::parse(ecc_text).unwrap_or_else(|| panic!("bad ECC {ecc_text}"));
            let code = encode_text_with_ecc(payload, ecc)
                .unwrap_or_else(|err| panic!("encode {name} failed: {err}"));
            let expected_mode = match *name {
                "numeric" => QrMode::Numeric,
                "alnum" => QrMode::Alphanumeric,
                _ => QrMode::Byte,
            };
            assert_eq!(code.mode, expected_mode, "{name}: mode");
            assert_eq!(code.version, *version, "{name}: version");
            assert_eq!(code.mask, *mask, "{name}: mask");
            assert_eq!(code.to_matrix_strings(), matrix.iter().map(|row| row.to_string()).collect::<Vec<_>>(), "{name}: matrix");
            assert!(!code.utf8_eci, "{name}: ASCII vector must not emit ECI");
            assert_symbol(&code, payload);
        }
    }

}
