//! Integer-only DEV6 plate predictors, including compressed correction tables.
//! The inverse tables are writer heuristics. Decoding only uses a stored
//! six-count matrix or the fixed eight-count matrix and integer arithmetic.
use super::devices::{pack as compress, unpack as decompress};
use crate::takm::{err, Result};
use std::collections::HashMap;
use std::sync::OnceLock;

const MAX_ROWS: usize = 1 << 20;
const MAX_COUNT: i64 = 1 << 18;
const LIMIT_WORD: u32 = 141 << 23;
type Words = [u32; 6];
type Candidate = (u8, Vec<u8>);

// Observed steps in units of 1/100000.
const BERTEC: [[i64; 6]; 8] = [
    [21090, -1910, 2434, -141, 1024, 3129],
    [22278, -505, -1957, 218, 1015, -3177],
    [2032, 22923, -3323, -737, 76, 4358],
    [432, 20763, 2889, -1230, 35, -4186],
    [-429, -206, 38285, -7182, -4972, -487],
    [-291, -277, 37507, 6898, 4864, -367],
    [121, 259, 36288, -7009, 4911, 252],
    [275, 221, 36226, 7113, -4935, 282],
];

// Six-count bases in units of 2^-32.
const AMTI: [[[i64; 6]; 6]; 2] = [
    [
        [384096873, -4628711, -3791965, -133229, 15098112, 2816],
        [5593820, 384369126, 4010904, -15533674, -340496, -2944],
        [-7361421, 5903800, 1584049125, -1815812, 2085421, -794518],
        [0, 0, 0, 211360827, 0, 0],
        [0, 0, 0, 0, 168823975, 0],
        [0, 0, 0, 0, 0, 39676251],
    ],
    [
        [383695050, -2896983, -1604153, -893231, 15705808, 732],
        [3370705, 382565208, -3422749, -15158061, -1129768, 1939],
        [6067261, -1311843, 1521078473, -278610, -1103265, -1266103],
        [0, 0, 0, 188465961, 0, 0],
        [0, 0, 0, 0, 150926154, 0],
        [0, 0, 0, 0, 0, 79202912],
    ],
];

// AMTI inverse matrices rounded to Q22.
const INVERSE: [[[i64; 6]; 6]; 2] = [
    [
        [46894589, 563019, 110833, 71890, -4194068, -1067],
        [-684769, 46861045, -120294, 3442523, 157238, 1117],
        [220482, -172036, 11373337, 85204, -160556, 227723],
        [0, 0, 0, 85230545, 0, 0],
        [0, 0, 0, 0, 106705215, 0],
        [0, 0, 0, 0, 0, 454034796],
    ],
    [
        [46945861, 355671, 50310, 251180, -4882291, 362],
        [-415309, 47085656, 105515, 3785223, 396452, 538],
        [-187615, 39190, 11843065, 19770, 106390, 189319],
        [0, 0, 0, 95584361, 0, 0],
        [0, 0, 0, 0, 119359024, 0],
        [0, 0, 0, 0, 0, 227446164],
    ],
];

// Bertec minimum-norm pair and inverse, rounded to Q22.
const SEARCH: [[i64; 8]; 6] = [
    [
        9295933, 878565, 18294696, 6395978, -6702771, -2499306, 1676086, 3018288,
    ],
    [
        -1119780, -690712, -1005276, 9165567, 10094179, 1398159, -1427341, -36373,
    ],
    [
        303385, 2824387, -69598, -430104, 339919, -11025, 5783437, 5725917,
    ],
    [
        -834733, -14950489, 367526, 2600875, -2076098, 30204640, -30407780, -388895,
    ],
    [
        46622, -21274168, 807706, 3935176, -3276018, 43272117, -1000827, -43133871,
    ],
    [
        22963388, -1472714, -3247515, 45094081, -50004680, -1843945, 6011248, 3836484,
    ],
];

// Bertec coupling of the pair into the remaining six counts, Q30.
const ADJUST: [[i64; 6]; 2] = [
    [
        968190999, 668416888, -817511734, -54081497, 190012442, 116613518,
    ],
    [
        -39372387,
        -208139554,
        177564312,
        -1102895629,
        1130063874,
        1109288119,
    ],
];

#[inline]
fn to_q(word: u32, bits: i32) -> i64 {
    // Callers admit only magnitudes below 2^14. Subnormals round to zero.
    let mantissa = ((word & 0x7fffff) | 0x800000) as i64;
    let shift = ((word >> 23) & 255) as i32 - 150 + bits;
    let mag = if shift >= 0 {
        mantissa << shift
    } else if shift < -24 {
        0
    } else {
        (mantissa + (1 << (-shift - 1))) >> -shift
    };
    if word >> 31 == 0 {
        mag
    } else {
        -mag
    }
}

#[inline]
fn word(q: i64) -> u32 {
    // Q32 to binary32. Right shifts round to nearest, ties to even.
    // Addition, rather than OR, lets a rounded mantissa raise the exponent.
    if q == 0 {
        return 0;
    }
    let mag = q.unsigned_abs();
    let exponent = 63 - mag.leading_zeros();
    let normalized = if exponent <= 23 {
        mag << (23 - exponent)
    } else {
        let shift = exponent - 23;
        let hi = mag >> shift;
        let half = 1 << (shift - 1);
        let rem = mag - (hi << shift);
        hi + u64::from(rem > half || (rem == half && hi & 1 != 0))
    };
    let sign = u32::from(q < 0) << 31;
    sign | (((exponent + 94) << 23) + normalized as u32)
}

#[inline]
fn product<const N: usize, const M: usize>(row: &[i64; N], matrix: &[[i64; M]; N]) -> [i64; M] {
    let mut sums = [0; M];
    for (&count, coefficients) in row.iter().zip(matrix) {
        for (sum, coefficient) in sums.iter_mut().zip(coefficients) {
            *sum += count * coefficient;
        }
    }
    sums
}

fn stream(dst: &mut Vec<u8>, values: &[i32]) -> Result<()> {
    let bytes = compress(values)?;
    dst.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    dst.extend_from_slice(&bytes);
    Ok(())
}

fn push_columns<const N: usize>(
    dst: &mut Vec<u8>,
    values: &[[i32; N]],
    range: std::ops::Range<usize>,
) -> Result<()> {
    for j in range {
        let column: Vec<_> = values.iter().map(|row| row[j]).collect();
        stream(dst, &column)?;
    }
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n).ok_or_else(|| crate::tak::TakError("short plate block".into()))?;
        self.0 = tail;
        Ok(head)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| crate::tak::TakError("short plate u32".into()))?,
        ))
    }

    fn stream(&mut self, n: usize) -> Result<Vec<i32>> {
        let length = self.u32()? as usize;
        decompress(self.take(length)?, n)
    }

    fn columns(&mut self, n: usize) -> Result<Vec<[i32; 6]>> {
        let mut result = vec![[0; 6]; n];
        for j in 0..6 {
            let values = self.stream(n)?;
            for (row, value) in result.iter_mut().zip(values) {
                row[j] = value;
            }
        }
        Ok(result)
    }
}

#[inline]
fn coarse(counts: [i32; 6], matrix: &[[i64; 6]; 6]) -> Words {
    // Any i32 matrix and six counts <=2^18 give absolute sums < 2^52.
    product(&counts.map(i64::from), matrix).map(|q| (word(q) + 256) >> 9)
}

#[inline]
fn key(c: [i32; 6]) -> usize {
    ((c[0] & 31) | ((c[1] & 31) << 5) | ((c[2] & 31) << 10)) as usize
}

fn read_amti(src: &mut Reader<'_>, n: usize, cached: bool) -> Result<Vec<Words>> {
    let mut matrix = [[0; 6]; 6];
    for coefficient in matrix.iter_mut().flatten() {
        *coefficient = src.u32()? as i32 as i64;
    }
    let counts = src.columns(n)?;
    let residuals = src.columns(n)?;
    let mut table = vec![[0i32; 3]; if cached { 1 << 15 } else { 0 }];
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .map_err(|e| crate::tak::TakError(e.to_string()))?;
    for (count, residual) in counts.into_iter().zip(residuals) {
        if count.iter().any(|&v| i64::from(v).abs() > MAX_COUNT) {
            return err("invalid plate counts");
        }
        let mut row = coarse(count, &matrix);
        for j in 0..6 {
            let mut r = residual[j];
            if cached && j < 3 {
                let old = &mut table[key(count)][j];
                r = r.checked_add(*old).ok_or_else(|| crate::tak::TakError("plate correction overflow".into()))?;
                *old = r;
            }
            if r.unsigned_abs() >= 1 << 23 {
                return err("invalid plate correction");
            }
            row[j] = row[j].wrapping_add(r as u32) << 9;
        }
        out.push(row);
    }
    Ok(out)
}

#[inline]
fn accumulated(first: &[i64; 6], counts: [i32; 8]) -> Option<Words> {
    let sums = product(&counts.map(i64::from), &BERTEC);
    let mut row = [0; 6];
    for j in 0..6 {
        if sums[j].unsigned_abs() >= 1 << 30 {
            return None;
        }
        // div_euclid implements floor for both signs of the numerator.
        let offset = ((sums[j] << 32) + 50_000).div_euclid(100_000);
        row[j] = word(first[j] + offset);
    }
    Some(row)
}

fn read_bertec(src: &mut Reader<'_>, n: usize, shared: bool) -> Result<Vec<Words>> {
    let distinct = src.u32()? as usize;
    if !(1..=n).contains(&distinct) || (!shared && distinct != n) {
        return err("invalid plate table size");
    }
    let mut initial = [0; 6];
    for value in &mut initial {
        *value = src.u32()?;
        if *value & 0x7fffffff >= LIMIT_WORD {
            return err("invalid plate origin");
        }
    }
    let steps = src.stream(8 * (n - 1))?;
    let residuals = src.columns(distinct - 1)?;
    let first = initial.map(|x| to_q(x, 32));
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .map_err(|e| crate::tak::TakError(e.to_string()))?;
    let mut counts = [0; 8];
    let mut seen = HashMap::new();
    if shared {
        seen.reserve(distinct);
        seen.insert(counts, 0);
    }
    out.push(initial);
    let mut next = 0;
    for i in 1..n {
        for k in 0..8 {
            let value = i64::from(counts[k]) + i64::from(steps[k * (n - 1) + i - 1]);
            if value.abs() > MAX_COUNT {
                return err("invalid accumulated plate counts");
            }
            counts[k] = value as i32;
        }
        if shared {
            let index = *seen.entry(counts).or_insert(i);
            if index != i {
                out.push(out[index]);
                continue;
            }
        }
        let r = residuals.get(next).ok_or_else(|| crate::tak::TakError("plate table too short".into()))?;
        let prediction = accumulated(&first, counts).ok_or_else(|| crate::tak::TakError("invalid plate sums".into()))?;
        out.push(std::array::from_fn(|j| {
            prediction[j].wrapping_add(r[j] as u32)
        }));
        next += 1;
    }
    if next != residuals.len() {
        return err("plate table too long");
    }
    Ok(out)
}

/// Decode only the variable words. DEV6 owns all frame and slot metadata.
pub(super) fn unpack(mode: u8, payload: &[u8], expected_n: usize) -> Result<Vec<Words>> {
    let mut src = Reader(payload);
    let n = src.u32()? as usize;
    if n != expected_n || !(32..=MAX_ROWS).contains(&n) {
        return err("invalid plate size");
    }
    let out = match mode {
        3 | 6 => read_amti(&mut src, n, mode == 6)?,
        4 | 5 => read_bertec(&mut src, n, mode == 5)?,
        _ => return err("invalid plate mode"),
    };
    if !src.0.is_empty() {
        return err("trailing plate data");
    }
    Ok(out)
}

#[inline]
fn rounded(value: i64, shift: u32) -> i64 {
    (value + (1i64 << (shift - 1))) >> shift
}

fn write_amti(values: &[Words], use_cache: bool) -> Result<Option<Candidate>> {
    // Q20 by Q22. Even the largest inverse column has L1 norm below
    // 109, so |value| < 2^14 keeps the Q42 dot products within i64.
    let cost = |inverse: &[[i64; 6]; 6]| -> i64 {
        let mut score = 0;
        for row in values.iter().step_by((values.len() / 512).max(1)) {
            for v in product(&row.map(|x| to_q(x, 20)), inverse) {
                let error = (v - (rounded(v, 42) << 42)).abs();
                score += error.min((1i64 << 42) / 10);
            }
        }
        score
    };
    let model = usize::from(cost(&INVERSE[1]) < cost(&INVERSE[0]));
    let matrix = &AMTI[model];
    let mut counts = Vec::new();
    let mut corrections = Vec::new();
    counts.try_reserve_exact(values.len()).map_err(|e| crate::tak::TakError(e.to_string()))?;
    corrections.try_reserve_exact(values.len()).map_err(|e| crate::tak::TakError(e.to_string()))?;
    for row in values {
        let raw = product(&row.map(|x| to_q(x, 20)), &INVERSE[model]);
        let integer = raw.map(|v| rounded(v, 42));
        if integer.iter().any(|v| v.abs() > MAX_COUNT) {
            return Ok(None);
        }
        let count = integer.map(|v| v as i32);
        let predicted = coarse(count, matrix);
        counts.push(count);
        corrections.push(std::array::from_fn::<_, 6, _>(|j| {
            (row[j] >> 9) as i32 - predicted[j] as i32
        }));
    }
    let mut body = (values.len() as u32).to_le_bytes().to_vec();
    for &coefficient in matrix.iter().flatten() {
        body.extend_from_slice(&(coefficient as i32).to_le_bytes());
    }
    push_columns(&mut body, &counts, 0..6)?;
    let mut best = Vec::new();
    push_columns(&mut best, &corrections, 0..3)?;
    let mut mode = 3;
    if use_cache {
        let mut table = vec![[0i32; 3]; 1 << 15];
        for (c, r) in counts.into_iter().zip(&mut corrections) {
            let old = &mut table[key(c)];
            for j in 0..3 {
                let value = r[j];
                r[j] -= old[j];
                old[j] = value;
            }
        }
        let mut cached = Vec::new();
        push_columns(&mut cached, &corrections, 0..3)?;
        if cached.len() < best.len() {
            best = cached;
            mode = 6;
        }
    }
    body.extend_from_slice(&best);
    push_columns(&mut body, &corrections, 3..6)?;
    Ok(Some((mode, body)))
}

fn index(values: &[i64; 6], bits: u32) -> usize {
    let part = |i: usize| (rounded(values[i], bits - 6) & 63) as usize;
    part(0) | (part(1) << 6) | (part(2) << 12)
}

fn correction_table() -> &'static [[i8; 2]] {
    static TABLE: OnceLock<Vec<[i8; 2]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![[0; 2]; 64 * 64 * 64];
        for a in -32..=32 {
            for b in -32..=32 {
                let key = index(&product(&[a, b], &ADJUST), 30);
                table[key] = [a as i8, b as i8];
            }
        }
        table
    })
}

fn steps(delta: &[i64; 6], table: &[[i8; 2]]) -> [i64; 8] {
    // A two-count estimate determines the other six. The inverse column
    // norms are <=19, free-pair norms <=11 and coupling norms <=1.24.
    // The resulting Q42 products fit i64 even for deltas near 2^15.
    let raw = product(delta, &SEARCH);
    let mut free = [rounded(raw[0], 42), rounded(raw[1], 42)];
    let v = product(&free, &ADJUST);
    let rest = std::array::from_fn(|j| raw[j + 2] - (v[j] << 12));
    let adjustment = table[index(&rest, 42)].map(i64::from);
    free[0] += adjustment[0];
    free[1] += adjustment[1];
    let shift = product(&adjustment, &ADJUST);
    let other = std::array::from_fn::<_, 6, _>(|j| rounded(rest[j] - (shift[j] << 12), 42));
    [
        free[0], other[0], other[1], other[2], free[1], other[3], other[4], other[5],
    ]
}

fn write_bertec(values: &[Words], dense: bool) -> Result<Option<Candidate>> {
    let n = values.len();
    let table = correction_table();
    let first = values[0].map(|x| to_q(x, 32));
    let mut increments = vec![0; 8 * (n - 1)];
    let mut counts = [0i32; 8];
    let mut all = Vec::new();
    let mut distinct = Vec::new();
    let mut seen = HashMap::new();
    let mut shareable = !dense;
    let mut previous = values[0].map(|x| to_q(x, 20));
    all.try_reserve_exact(n).map_err(|e| crate::tak::TakError(e.to_string()))?;
    for (i, row) in values.iter().enumerate() {
        let q = row.map(|x| to_q(x, 20));
        if i != 0 {
            let delta = std::array::from_fn(|j| q[j] - previous[j]);
            let step = steps(&delta, table);
            for k in 0..8 {
                let value = i64::from(counts[k]) + step[k];
                if value.abs() > MAX_COUNT {
                    return Ok(None);
                }
                counts[k] = value as i32;
                increments[k * (n - 1) + i - 1] = step[k] as i32;
            }
        }
        previous = q;
        all.push(counts);
        if shareable {
            let index = *seen.entry(counts).or_insert(i);
            if index == i {
                distinct.push(i);
            } else if values[index] != *row {
                // This state cannot stand for two different samples.
                shareable = false;
            }
        }
    }
    let shared = shareable && distinct.len() < n;
    let d = if shared { distinct.len() } else { n };
    let mut corrections = Vec::new();
    corrections.try_reserve_exact(d - 1).map_err(|e| crate::tak::TakError(e.to_string()))?;
    for k in 1..d {
        let i = if shared { distinct[k] } else { k };
        let Some(predicted) = accumulated(&first, all[i]) else {
            return Ok(None);
        };
        corrections.push(std::array::from_fn::<_, 6, _>(|j| {
            values[i][j].wrapping_sub(predicted[j]) as i32
        }));
    }
    let mut body = (n as u32).to_le_bytes().to_vec();
    body.extend_from_slice(&(d as u32).to_le_bytes());
    for w in values[0] {
        body.extend_from_slice(&w.to_le_bytes());
    }
    stream(&mut body, &increments)?;
    push_columns(&mut body, &corrections, 0..6)?;
    Ok(Some((if shared { 5 } else { 4 }, body)))
}

/// A declined candidate leaves the six ordinary DEV6 channels available.
pub(super) fn pack(values: &[Words]) -> Result<Option<Candidate>> {
    if !(32..=MAX_ROWS).contains(&values.len())
        || values
            .iter()
            .flatten()
            .any(|w| w & 0x7fffffff >= LIMIT_WORD)
    {
        return Ok(None);
    }
    if values.iter().flatten().all(|w| w & 511 == 0) {
        write_amti(values, true)
    } else {
        write_bertec(values, false)
    }
}

#[cfg(test)]
pub(super) fn six_count_rows(rows: usize) -> Vec<[u32; 6]> {
    let mut values = Vec::with_capacity(rows);
    for i in 0..rows {
        let i = i as i32;
        let k = i % 13 - 6;
        let count = [k, 2 * k, -k, i % 7, i % 5 - 3, i % 11 - 5];
        let mut row = coarse(count, &AMTI[0]);
        for (v, r) in row.iter_mut().zip([k, 3 * k, k + 1]) {
            *v = v.wrapping_add(r as u32);
        }
        values.push(row.map(|x| x << 9));
    }
    values
}

#[cfg(test)]
pub(super) fn eight_count_rows(rows: usize, conflict: bool) -> Vec<[u32; 6]> {
    let initial = [
        0x3f800000, 0xbf000000, 0xc0c00000, 0x3e800000, 0, 0x80000000,
    ];
    let q = initial.map(|v| to_q(v, 32));
    let mut values = Vec::with_capacity(rows);
    for i in 0..rows {
        let k = (i % 17) as i32;
        let mut row = accumulated(&q, [k, 0, 0, 0, 0, k, 0, 0]).unwrap();
        row[3] = row[3].wrapping_add(k as u32);
        values.push(if k == 0 { initial } else { row });
    }
    if conflict && rows > 17 {
        values[17][0] ^= 1;
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn verify(values: &[Words], candidate: Candidate, expected: u8, key: &str) {
        let (mode, blob) = candidate;
        assert_eq!(mode, expected);
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/data/compact/r6_plate_vectors.json"))
                .unwrap();
        let fixture = &vectors["synthetic"][key];
        let hex = fixture["payload_hex"].as_str().unwrap();
        let python: Vec<_> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(unpack(mode, &python, values.len()).unwrap(), values);
        assert_eq!(blob, python);
        let mut digest = Sha256::new();
        for w in values.iter().flatten() {
            digest.update(w.to_le_bytes());
        }
        assert_eq!(
            format!("{:x}", digest.finalize()),
            fixture["input_sha256"].as_str().unwrap()
        );
        assert!(unpack(mode, &blob, values.len() + 1).is_err());
        assert!(unpack(mode, &blob[..blob.len() - 1], values.len()).is_err());
        let mut extra = blob.clone();
        extra.push(0);
        assert!(unpack(mode, &extra, values.len()).is_err());
        if mode == 5 {
            let mut invalid = blob;
            invalid[4..8].copy_from_slice(&2u32.to_le_bytes());
            assert!(unpack(mode, &invalid, values.len()).is_err());
        }
    }

    #[test]
    fn integer_rounding() {
        assert_eq!(word(0), 0);
        assert_eq!(word(1), 0x2f80_0000);
        assert_eq!(word(-1), 0xaf80_0000);
        assert_eq!(word((1 << 32) + 256), 0x3f80_0000);
        assert_eq!(word((1 << 32) + 768), 0x3f80_0002);
        assert_eq!(word((2 << 32) - 256), 0x4000_0000);
        assert_eq!(to_q(0x2f00_0000, 32), 1);
        assert_eq!(to_q(0xaf00_0000, 32), -1);
        assert_eq!(to_q(0x8000_0001, 32), 0);
        assert!(pack(&[[0x7fa0_0001; 6]; 32]).unwrap().is_none());
        assert!(pack(&[[0x7f80_0000; 6]; 32]).unwrap().is_none());
        assert!(pack(&[[0; 6]; 31]).unwrap().is_none());
        assert!(unpack(4, &u32::MAX.to_le_bytes(), u32::MAX as usize).is_err());
    }

    #[test]
    fn six_counts_direct_and_cached() {
        let mut values = Vec::new();
        for i in 0..384 {
            let k = i % 13 - 6;
            let count = [k, 2 * k, -k, i % 7, i % 5 - 3, i % 11 - 5];
            let mut row = coarse(count, &AMTI[0]);
            for (v, r) in row.iter_mut().zip([k, 3 * k, k + 1]) {
                *v = v.wrapping_add(r as u32);
            }
            values.push(row.map(|x| x << 9));
        }
        verify(&values, pack(&values).unwrap().unwrap(), 6, "cached");
        verify(
            &values,
            write_amti(&values, false).unwrap().unwrap(),
            3,
            "direct",
        );
    }

    #[test]
    fn eight_counts_reuse_collision_and_single_entry() {
        let initial = [
            0x3f800000, 0xbf000000, 0xc0c00000, 0x3e800000, 0, 0x80000000,
        ];
        let q = initial.map(|v| to_q(v, 32));
        let mut values = Vec::new();
        for i in 0..384 {
            let k = i % 17;
            let mut row = accumulated(&q, [k, 0, 0, 0, 0, k, 0, 0]).unwrap();
            row[3] = row[3].wrapping_add(k as u32);
            values.push(if k == 0 { initial } else { row });
        }
        verify(&values, pack(&values).unwrap().unwrap(), 5, "shared");
        // A one-bit difference for the same inferred vector precludes reuse.
        values[17][0] ^= 1;
        verify(&values, pack(&values).unwrap().unwrap(), 4, "conflict");
        let mut single = initial;
        single[0] += 1;
        values.fill(single);
        verify(&values, pack(&values).unwrap().unwrap(), 5, "single");
    }

    #[test]
    fn portable_plate_vectors() {
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/data/compact/portable_plate.json"))
                .unwrap();
        let rows = vectors["rows"].as_array().unwrap();
        assert!(rows.len() > 100);
        for row in rows {
            let op = row[0].as_str().unwrap();
            let args: Vec<i64> = row[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect();
            let expected = row[2].as_i64().unwrap();
            let actual = match op {
                "word" => i64::from(word(args[0])),
                "fixed" => to_q(args[0] as u32, args[1] as i32),
                "round" => rounded(args[0], args[1] as u32),
                "key" => key([args[0] as i32, args[1] as i32, args[2] as i32, 0, 0, 0]) as i64,
                "amti" => {
                    let matrix = if args[0] == 2 {
                        [[i32::MIN as i64; 6]; 6]
                    } else {
                        AMTI[args[0] as usize % 2]
                    };
                    let counts = [args[1], args[2], args[3], args[4], args[5], args[6]]
                        .map(|v| v as i32);
                    let correction = args[7] as u32;
                    let column = args[8] as usize % 6;
                    i64::from(coarse(counts, &matrix)[column].wrapping_add(correction) << 9)
                }
                "bertec" => {
                    let counts = [
                        args[1], args[2], args[3], args[4], args[5], args[6], args[7], args[8],
                    ]
                    .map(|v| v as i32);
                    let correction = args[9] as u32;
                    let column = args[10] as usize % 6;
                    match accumulated(&[to_q(args[0] as u32, 32); 6], counts) {
                        Some(row) => i64::from(row[column].wrapping_add(correction)),
                        None => -1,
                    }
                }
                other => panic!("unknown plate vector operation {other}"),
            };
            assert_eq!(actual, expected, "{op} {args:?}");
        }
    }
}
