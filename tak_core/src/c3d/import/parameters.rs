use super::*;
pub(super) struct Field {
    pub record: std::ops::Range<usize>,
    pub at: usize,
    pub len: usize,
    pub dims: Vec<u8>,
    kind: i8,
}
pub(super) struct Params<'a> {
    pub end: usize,
    pub bytes: &'a [u8],
    fields: HashMap<String, Field>,
}
pub(super) fn word(b: &[u8], i: usize) -> Result<usize> {
    crate::tak::container::u16_at(b, i).map(usize::from).map_err(|_| bad())
}
pub(super) fn float(b: &[u8]) -> f32 {
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn string(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches([' ', '\0']).to_string()
}
impl<'a> Params<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let mut groups = HashMap::new();
        let mut fields = HashMap::new();
        let mut i = 516;
        while i < bytes.len() && bytes[i] != 0 {
            let offset = i + 2 + (bytes[i] as i8).unsigned_abs() as usize;
            let id = *bytes.get(i + 1).ok_or_else(bad)? as i8;
            let name = std::str::from_utf8(bytes.get(i + 2..offset).ok_or_else(bad)?).map_err(|_| bad())?;
            let step = word(bytes, offset)?;
            let end = if step == 0 { bytes.len() } else { offset + step };
            let body = bytes.get(offset + 2..end).ok_or_else(bad)?;
            if id < 0 {
                if groups.insert(id.unsigned_abs(), name).is_some() {
                    return Err(bad());
                }
            } else {
                let group = groups.get(&(id as u8)).ok_or_else(bad)?;
                let kind = *body.first().ok_or_else(bad)? as i8;
                if !matches!(kind, -1 | 1 | 2 | 4) {
                    return Err(bad());
                }
                let rank = *body.get(1).ok_or_else(bad)? as usize;
                let dims = body.get(2..2 + rank).ok_or_else(bad)?;
                let len = dims
                    .iter()
                    .try_fold(kind.unsigned_abs() as usize, |size, &d| size.checked_mul(d as usize))
                    .ok_or_else(bad)?;
                if len >= body.len() - 2 - rank {
                    return Err(bad());
                }
                let at = offset + 4 + rank;
                if at + len + 1 + bytes[at + len] as usize > end {
                    return Err(bad());
                }
                if fields
                    .insert(
                        format!("{group}.{name}"),
                        Field {
                            record: i..at + len + 1 + bytes[at + len] as usize,
                            at,
                            len,
                            dims: dims.to_vec(),
                            kind,
                        },
                    )
                    .is_some()
                {
                    return Err(bad());
                }
            }
            i = end;
        }
        Ok(Self { bytes, fields, end: i })
    }
    pub fn field(&self, key: &str) -> Result<&Field> {
        self.fields.get(key).ok_or_else(bad)
    }
    pub fn data(&self, key: &str, kind: i8) -> Result<&[u8]> {
        let f = self.field(key)?;
        if f.kind != kind {
            return Err(bad());
        }
        Ok(&self.bytes[f.at..f.at + f.len])
    }
    pub fn short(&self, key: &str) -> Result<usize> {
        word(self.data(key, 2)?, 0)
    }
    pub fn real(&self, key: &str) -> Result<f32> {
        let b = self.data(key, 4)?;
        if b.len() != 4 {
            return Err(bad());
        }
        Ok(float(b))
    }
    pub fn text(&self, key: &str) -> Result<String> {
        Ok(string(self.data(key, -1)?))
    }
    pub fn strings(&self, key: &str) -> Result<Vec<String>> {
        let mut result = Vec::new();
        for k in 0.. {
            let name = super::super::numbered(key, k);
            let Some(f) = self.fields.get(&name) else { break };
            let &[width, _] = f.dims.as_slice() else {
                return Err(bad());
            };
            if width == 0 {
                return Err(bad());
            }
            result.extend(self.data(&name, -1)?.chunks_exact(width as usize).map(string));
        }
        Ok(result)
    }
    pub fn frames(&self) -> Result<(u32, u32)> {
        let trial =
            |key| -> Result<u32> { Ok(u32::from_le_bytes(self.data(key, 2)?.try_into().map_err(|_| bad())?)) };
        let (first, last) = if self.fields.contains_key("TRIAL.ACTUAL_START_FIELD")
            || self.fields.contains_key("TRIAL.ACTUAL_END_FIELD")
        {
            (trial("TRIAL.ACTUAL_START_FIELD")?, trial("TRIAL.ACTUAL_END_FIELD")?)
        } else {
            (word(self.bytes, 6)? as u32, word(self.bytes, 8)? as u32)
        };
        let count = last.checked_sub(first).and_then(|n| n.checked_add(1)).ok_or_else(bad)?;
        if self.short("POINT.FRAMES")? != count.min(65535) as usize {
            return Err(bad());
        }
        if self.fields.contains_key("POINT.LONG_FRAMES") && self.real("POINT.LONG_FRAMES")? != count as f32 {
            return Err(bad());
        }
        Ok((first, last))
    }
}
