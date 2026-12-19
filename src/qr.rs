//! Standards-compliant QR Code (Model 2) encoder — pure std, byte mode.
//!
//! Supports error-correction level **L** for versions 1..=10 (up to 271 bytes
//! per symbol), which covers preview URLs produced by this service. The
//! encoder performs the complete ISO/IEC 18004 pipeline: byte-mode data
//! encoding, Reed–Solomon error correction over GF(256) (primitive polynomial
//! `0x11D`), block interleaving, function patterns (finders, separators,
//! timing, alignment, dark module, version info for versions >= 7), all eight
//! data masks with penalty-based selection, and BCH(15,5) format information.
//!
//! Output is a module matrix (`modules[y][x]`, `true` = dark) plus helper
//! renderers for a `0`/`1` string matrix and an SVG document. No external
//! crates or network resources are used.

use std::fmt;

/// Error-correction level used by this encoder (`L`, ~7% recovery).
pub const ECC_LEVEL: &str = "L";
/// Highest supported symbol version (40x40 modules).
pub const MAX_VERSION: u8 = 10;
/// Largest byte payload that fits version 10-L in byte mode (271 bytes).
pub const MAX_BYTES: usize = 271;

/// Why a payload could not be encoded as a QR symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrError {
    Empty,
    TooLong { bytes: usize, max: usize },
}

impl fmt::Display for QrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QrError::Empty => f.write_str("QR payload must not be empty"),
            QrError::TooLong { bytes, max } => write!(
                f,
                "QR payload is {bytes} bytes; version {MAX_VERSION}-{ECC_LEVEL} supports at most {max} bytes"
            ),
        }
    }
}

impl std::error::Error for QrError {}

/// Encoded QR symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCode {
    pub version: u8,
    pub size: usize,
    /// `modules[y][x]`, `true` = dark. Does not include the quiet zone.
    pub modules: Vec<Vec<bool>>,
    /// Mask pattern 0..=7 selected by the penalty score.
    pub mask: u8,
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
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{pixels}\" height=\"{pixels}\" viewBox=\"0 0 {pixels} {pixels}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"QR code version {version}\"><rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/><path fill=\"#0b111a\" d=\"{path}\"/></svg>",
            version = self.version
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct VersionInfo {
    total_codewords: usize,
    ecc_per_block: usize,
    group1_blocks: usize,
    group1_data: usize,
    group2_blocks: usize,
    group2_data: usize,
}

impl VersionInfo {
    fn data_codewords(&self) -> usize {
        self.group1_blocks * self.group1_data + self.group2_blocks * self.group2_data
    }

    fn blocks(&self) -> usize {
        self.group1_blocks + self.group2_blocks
    }

    fn count_bits(version: u8) -> usize {
        if version <= 9 {
            8
        } else {
            16
        }
    }

    fn capacity_bytes(version: u8, info: &VersionInfo) -> usize {
        let bits = info.data_codewords() * 8;
        let overhead = 4 + Self::count_bits(version);
        (bits - overhead) / 8
    }
}

/// Error-correction level L block table for versions 1..=10.
fn version_info(version: u8) -> Option<VersionInfo> {
    let info = match version {
        1 => VersionInfo { total_codewords: 26, ecc_per_block: 7, group1_blocks: 1, group1_data: 19, group2_blocks: 0, group2_data: 0 },
        2 => VersionInfo { total_codewords: 44, ecc_per_block: 10, group1_blocks: 1, group1_data: 34, group2_blocks: 0, group2_data: 0 },
        3 => VersionInfo { total_codewords: 70, ecc_per_block: 15, group1_blocks: 1, group1_data: 55, group2_blocks: 0, group2_data: 0 },
        4 => VersionInfo { total_codewords: 100, ecc_per_block: 20, group1_blocks: 1, group1_data: 80, group2_blocks: 0, group2_data: 0 },
        5 => VersionInfo { total_codewords: 134, ecc_per_block: 26, group1_blocks: 1, group1_data: 108, group2_blocks: 0, group2_data: 0 },
        6 => VersionInfo { total_codewords: 172, ecc_per_block: 18, group1_blocks: 2, group1_data: 68, group2_blocks: 0, group2_data: 0 },
        7 => VersionInfo { total_codewords: 196, ecc_per_block: 20, group1_blocks: 2, group1_data: 78, group2_blocks: 0, group2_data: 0 },
        8 => VersionInfo { total_codewords: 242, ecc_per_block: 24, group1_blocks: 2, group1_data: 97, group2_blocks: 0, group2_data: 0 },
        9 => VersionInfo { total_codewords: 292, ecc_per_block: 30, group1_blocks: 2, group1_data: 116, group2_blocks: 0, group2_data: 0 },
        10 => VersionInfo { total_codewords: 346, ecc_per_block: 18, group1_blocks: 2, group1_data: 68, group2_blocks: 2, group2_data: 69 },
        _ => return None,
    };
    Some(info)
}

/// Alignment-pattern center coordinates for versions 1..=10.
fn alignment_positions(version: u8) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        _ => &[],
    }
}

/// Encode `text` (UTF-8 bytes) as a QR Code byte-mode symbol, choosing the
/// smallest version that fits (1..=10, ECC level L).
pub fn encode_text(text: &str) -> Result<QrCode, QrError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return Err(QrError::Empty);
    }
    if bytes.len() > MAX_BYTES {
        return Err(QrError::TooLong {
            bytes: bytes.len(),
            max: MAX_BYTES,
        });
    }
    let mut chosen: Option<(u8, VersionInfo)> = None;
    for version in 1..=MAX_VERSION {
        let info = version_info(version).ok_or(QrError::TooLong {
            bytes: bytes.len(),
            max: MAX_BYTES,
        })?;
        if bytes.len() <= VersionInfo::capacity_bytes(version, &info) {
            chosen = Some((version, info));
            break;
        }
    }
    let (version, info) = chosen.ok_or(QrError::TooLong {
        bytes: bytes.len(),
        max: MAX_BYTES,
    })?;
    let data_codewords = build_data_codewords(bytes, version, &info);
    debug_assert_eq!(data_codewords.len(), info.data_codewords());
    let all_codewords = interleave_blocks(&data_codewords, &info);

    let size = 17 + 4 * version as usize;
    let (func, data_slots) = build_function_matrix(version, size);
    // Place raw (unmasked) data bits into non-function modules.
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
    debug_assert!(data_slots > 0);

    // Try all eight masks, keep the one with the lowest penalty.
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
        draw_format_bits(&mut candidate, size, mask);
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
        size,
        modules,
        mask,
    })
}

/// Build the final data codewords (mode, count, payload, terminator, pad).
fn build_data_codewords(bytes: &[u8], version: u8, info: &VersionInfo) -> Vec<u8> {
    let total_bits = info.data_codewords() * 8;
    let mut bits: Vec<bool> = Vec::with_capacity(total_bits);
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, bytes.len() as u32, VersionInfo::count_bits(version));
    for &byte in bytes {
        push_bits(&mut bits, u32::from(byte), 8);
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

/// Reed–Solomon generator polynomial of the given degree, highest term
/// first (`g[0] == 1`).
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
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(info.blocks());
    let mut ecc_blocks: Vec<Vec<u8>> = Vec::with_capacity(info.blocks());
    let mut offset = 0usize;
    for index in 0..info.blocks() {
        let len = if index < info.group1_blocks {
            info.group1_data
        } else {
            info.group2_data
        };
        let block = &data[offset..offset + len];
        offset += len;
        data_blocks.push(block);
        ecc_blocks.push(rs_remainder(block, info.ecc_per_block));
    }
    let max_data = info.group1_data.max(info.group2_data);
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

/// Build the function-pattern grid. Returns `(cells, data_slot_count)` where
/// each cell is `(value, is_function)`.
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

fn build_function_matrix(version: u8, size: usize) -> (Vec<Vec<(bool, bool)>>, usize) {
    let mut func = vec![vec![(false, false); size]; size];
    // Finder patterns + separators at three corners.
    draw_finder_pattern(&mut func, size, 0, 0);
    draw_finder_pattern(&mut func, size, size - 7, 0);
    draw_finder_pattern(&mut func, size, 0, size - 7);

    // Alignment patterns (skip combinations overlapping finders).
    let positions = alignment_positions(version);
    for &cy in positions {
        for &cx in positions {
            if func[cy][cx].1 {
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

    // Timing patterns.
    for i in 0..size {
        if !func[i][6].1 {
            set_func(&mut func, 6, i, i % 2 == 0);
        }
        if !func[6][i].1 {
            set_func(&mut func, i, 6, i % 2 == 0);
        }
    }

    // Reserve format information + dark module using mask 0 as placeholder.
    {
        let mut placeholder = vec![vec![false; size]; size];
        draw_format_bits(&mut placeholder, size, 0);
        for y in 0..size {
            for x in 0..size {
                if is_format_position(x, y, size) || (x == 8 && y == size - 8) {
                    func[y][x] = (placeholder[y][x], true);
                }
            }
        }
    }

    // Version information for versions >= 7.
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

/// Whether `(x, y)` is one of the 15 format-information module positions of
/// either copy (including the always-dark module for the reference grid).
fn is_format_position(x: usize, y: usize, size: usize) -> bool {
    // First copy: column 8 rows 0..=8 except timing row 6, row 8 cols 0..=8
    // except timing col 6.
    if (x == 8 && y <= 8 && y != 6) || (y == 8 && x <= 8 && x != 6) {
        return true;
    }
    // Second copy: row 8 right side (size-8..size) and column 8 bottom side
    // (size-7..size).
    if y == 8 && x >= size - 8 {
        return true;
    }
    if x == 8 && y >= size - 7 {
        return true;
    }
    false
}

/// Draw the 15-bit BCH(15,5) format information for ECC level L and `mask`
/// (both copies plus the always-dark module).
fn draw_format_bits(modules: &mut [Vec<bool>], size: usize, mask: u8) {
    let ecc_bits: u32 = 0b01; // L
    let data = (ecc_bits << 3) | u32::from(mask & 0b111);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;
    let bit = |i: u32| (bits >> i) & 1 != 0;
    let mut set = |x: usize, y: usize, value: bool| {
        modules[y][x] = value;
    };
    // Copy 1
    for i in 0..=5u32 {
        set(8, i as usize, bit(i));
    }
    set(8, 7, bit(6));
    set(8, 8, bit(7));
    set(7, 8, bit(8));
    for i in 9..15u32 {
        set((14 - i) as usize, 8, bit(i));
    }
    // Copy 2
    for i in 0..8u32 {
        set(size - 1 - i as usize, 8, bit(i));
    }
    for i in 8..15u32 {
        set(8, size - 15 + i as usize, bit(i));
    }
    // Dark module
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
    // N1: runs of 5+ same-colored modules in rows and columns.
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
    // N2: 2x2 blocks of the same color.
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = modules[y][x];
            if modules[y][x + 1] == c && modules[y + 1][x] == c && modules[y + 1][x + 1] == c {
                penalty += 3;
            }
        }
    }
    // N3: finder-like 1:1:3:1:1 patterns with 4 light modules on either side.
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
    // N4: dark/light balance.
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

    /// Independent test-side decoder: reads format bits, unmasks, checks RS
    /// syndromes and extracts the byte-mode payload from the rendered matrix.
    fn decode_payload(code: &QrCode) -> Result<Vec<u8>, String> {
        let size = code.size;
        // Read both format copies and check they agree.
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
        // BCH check: recompute remainder over the 15-bit word (data 5 bits = top 5 of the masked payload).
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
        if ecc_bits != 0b01 {
            return Err(format!("unexpected ECC bits {ecc_bits}"));
        }
        if mask != code.mask {
            return Err(format!("mask mismatch: format {mask}, struct {}", code.mask));
        }
        let info = version_info(code.version).ok_or("bad version")?;
        let (func, _) = build_function_matrix(code.version, size);
        // Rebuild masked data stream from matrix.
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
        // Deinterleave into blocks and verify each block's RS syndrome is zero.
        let mut blocks: Vec<Vec<u8>> = Vec::new();
        let mut data_lens: Vec<usize> = Vec::new();
        for index in 0..info.blocks() {
            let len = if index < info.group1_blocks {
                info.group1_data
            } else {
                info.group2_data
            };
            data_lens.push(len);
            blocks.push(Vec::with_capacity(len + info.ecc_per_block));
        }
        let mut pos = 0usize;
        let max_data = info.group1_data.max(info.group2_data);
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
            // Independent syndrome check: evaluate codeword polynomial at α^0..α^(ecc-1).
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
        // Parse byte-mode data stream.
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
        let mode = read_bits(&stream, 0, 4);
        if mode != 0b0100 {
            return Err(format!("unexpected mode {mode:04b}"));
        }
        let count_bits = VersionInfo::count_bits(code.version);
        let count = read_bits(&stream, 4, count_bits) as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let start = 4 + count_bits + i * 8;
            if start + 8 > stream.len() {
                return Err("data stream ended early".into());
            }
            let mut byte = 0u8;
            for j in 0..8 {
                byte = (byte << 1) | u8::from(stream[start + j]);
            }
            out.push(byte);
        }
        Ok(out)
    }

    fn read_bits(bits: &[bool], start: usize, count: usize) -> u32 {
        let mut value = 0u32;
        for i in 0..count {
            value = (value << 1) | u32::from(bits[start + i]);
        }
        value
    }

    #[test]
    fn encoder_round_trips_known_and_multi_version_payloads() {
        let payloads = [
            "HELLO WORLD",
            "https://example.test/packages/1/index.m3u8",
            "http://127.0.0.1:18000/preview/hls.html?stream=/packages/12/variants/7/index.m3u8&variant=7",
            &"A".repeat(17),
            &"B".repeat(18),
            &"C".repeat(106),
            &"D".repeat(107),
            &"E".repeat(230),
            &"F".repeat(231),
            &"G".repeat(271),
        ];
        let mut seen_versions = std::collections::BTreeSet::new();
        for payload in payloads {
            let code = encode_text(payload).unwrap_or_else(|err| panic!("{payload}: {err}"));
            seen_versions.insert(code.version);
            assert_eq!(code.size, 17 + 4 * code.version as usize, "size for version {}", code.version);
            assert_eq!(code.modules.len(), code.size);
            assert!(code.modules.iter().all(|row| row.len() == code.size));
            // Quiet-zone-free matrix: 7x7 finder patterns at all three corners.
            let n = code.size;
            for (cx, cy) in [(3usize, 3usize), (n - 4, 3), (3, n - 4)] {
                assert!(code.dark(cx, cy), "finder center {cx},{cy}");
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        assert!(
                            code.dark((cx as i64 + dx) as usize, (cy as i64 + dy) as usize),
                            "finder center block"
                        );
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
            // Dark module at (8, 4*version+9).
            assert!(code.dark(8, 4 * code.version as usize + 9));
            // Timing patterns alternate starting dark at even coordinates.
            for i in 8..n - 8 {
                assert_eq!(code.dark(i, 6), i % 2 == 0, "horizontal timing {i}");
                assert_eq!(code.dark(6, i), i % 2 == 0, "vertical timing {i}");
            }
            let decoded = decode_payload(&code).unwrap_or_else(|err| panic!("decode {payload}: {err}"));
            assert_eq!(decoded, payload.as_bytes());
        }
        // Payload sizes exercise several versions including version 10.
        for version in [1u8, 5, 9, 10] {
            assert!(seen_versions.contains(&version), "expected version {version} among {seen_versions:?}");
        }
    }

    #[test]
    fn rejects_empty_and_oversized_payloads_and_emits_svg() {
        assert_eq!(encode_text(""), Err(QrError::Empty));
        let too_long = "x".repeat(MAX_BYTES + 1);
        match encode_text(&too_long) {
            Err(QrError::TooLong { bytes, max }) => {
                assert_eq!(bytes, 272);
                assert_eq!(max, 271);
            }
            other => panic!("expected TooLong, got {other:?}"),
        }
        let code = encode_text("OpenCapture Stream").unwrap();
        let rows = code.to_matrix_strings();
        assert_eq!(rows.len(), code.size);
        assert!(rows.iter().all(|row| row.len() == code.size && row.chars().all(|c| c == '0' || c == '1')));
        let svg = code.to_svg();
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("shape-rendering=\"crispEdges\""));
        assert!(svg.contains("aria-label=\"QR code version"));
        assert!(svg.contains("<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>"));
        assert!(svg.ends_with("</svg>"));
        assert!(!svg.contains("<script"));
    }

    #[test]
    fn format_bits_match_qr_spec_vectors() {
        // Known format information strings for ECC L (mask 0..7), MSB-first.
        // ISO/IEC 18004 Table C.1: L/mask0 = 111011111000100, L/mask1 = 111001011110011, ...
        let expected = [
            "111011111000100",
            "111001011110011",
            "111110110101010",
            "111100010011101",
            "110011000101111",
            "110001100011000",
            "110110001000001",
            "110100101110110",
        ];
        for (mask, expected_bits) in expected.iter().enumerate() {
            let size = 21;
            let mut m = vec![vec![false; size]; size];
            draw_format_bits(&mut m, size, mask as u8);
            // Copy 1 bit order is bit 14..0 placed at: col 8 rows 0..5, (8,7),(8,8),(7,8), row 8 cols 5..0.
            let mut read = Vec::new();
            // bits at (8,0..=5) hold bits 0..5 (LSB first), so reconstruct MSB-first string.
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
            for i in (0..15).rev() {
                read.push(if bits[i] { '1' } else { '0' });
            }
            let got: String = read.into_iter().collect();
            assert_eq!(&got, expected_bits, "L mask {mask}");
        }
    }

    #[test]
    fn gf_and_rs_helpers_are_consistent() {
        // α^0=1, α^1=2, α^8=0x1D (since x^8 = x^4+x^3+x^2+1).
        assert_eq!(gf_mul(1, 1), 1);
        assert_eq!(gf_mul(2, 2), 4);
        let mut p = 1u8;
        for _ in 0..8 {
            p = gf_mul(p, 2);
        }
        assert_eq!(p, 0x1D);
        // A valid codeword has zero remainder by construction.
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
}
