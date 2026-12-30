use super::*;
use crate::tak::fast_read::{open_local, read_count};

/// Worker-only probe. File extensions still control destination and Comment policy.
pub fn is_embedded_c3d(path: &Path) -> bool {
    read_count::scope(read_count::Tag::C3d, || {
        if !is_takm_path(path) { return false; }
        let probe = || -> Result<bool> {
            let file = open_local(path)?;
            let len = file.metadata()?.len();
            Ok(v2::is_archive(&file, len)? && v2::Archive::open(&file, len)?.motion_info()?.is_some())
        };
        probe().unwrap_or(false)
    })
}

/// Embedded C3D detection for a packed archive already opened and parsed by the caller.
pub fn is_embedded_c3d_archive(archive: &v2::Archive<'_>) -> bool {
    read_count::scope(read_count::Tag::C3d, || {
        archive.motion_info().map(|info| info.is_some()).unwrap_or(false)
    })
}

pub fn matches_source(path: &Path, original: &Path) -> Result<bool> {
    Ok(compare(path, original, true, &|| false)? == Some(true))
}

/// The same without the name: both files may have been renamed together. Every byte of `original` must
/// still be the one the TAKM was made from. None: `stop` said so.
pub fn made_from(path: &Path, original: &Path, stop: &dyn Fn() -> bool) -> Result<Option<bool>> {
    compare(path, original, false, stop)
}

fn compare(path: &Path, original: &Path, same_name: bool, stop: &dyn Fn() -> bool) -> Result<Option<bool>> {
    if stop() { return Ok(None); }
    let source = if is_embedded_c3d(path) {
        Motion::read(path)?.source
    } else {
        verify_fixed(path)?;
        read_logical_index(path)?.source
    };
    if same_name && original.file_name().and_then(|n| n.to_str()) != Some(&source.name) { return Ok(Some(false)); }
    let file = File::open(original)?;
    let stamp = file_stamp::of(&file.metadata()?);
    if stamp.0 != source.size { return Ok(Some(false)); }
    let mut hash = Sha256::new();
    let mut buf = vec![0; IO_CHUNK];
    let mut at = 0;
    while at < source.size {
        if stop() { return Ok(None); }
        let n = (source.size - at).min(IO_CHUNK as u64) as usize;
        read_exact_at(&file, &mut buf[..n], at)?;
        hash.update(&buf[..n]);
        at += n as u64;
    }
    Ok(Some(format!("{:x}", hash.finalize()) == source.sha256 && file_stamp::at(original)? == stamp))
}

#[derive(PartialEq)]
pub(crate) struct Motion {
    pub source: Source,
    pub progress: Option<i64>,
    pub image: Vec<u8>,
    pub tail: Vec<u8>,
}

impl Motion {
    pub fn read(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        Self::from_archive(&v2::Archive::open(&file, file.metadata()?.len())?)
    }

    pub fn from_archive(archive: &v2::Archive<'_>) -> Result<Self> {
        let (source, progress) = archive.motion_info()?.ok_or_else(|| TakError("C3D가 없어요.".into()))?;
        Ok(Self { source, progress, image: archive.motion()?, tail: archive.journal()?.bytes })
    }

    pub fn encode(&self, out: &mut impl Write) -> Result<v2_write::Written> {
        v2_write::motion(out, &self.image, &self.source, self.progress, &self.tail)
    }

    pub fn write_checked(&self, file: &mut File) -> Result<v2_write::Written> {
        let written = self.encode(file)?;
        file.sync_all()?;
        let archive = v2::Archive::open(file, file.metadata()?.len())?;
        if Self::from_archive(&archive)? != *self { return err("저장한 C3D나 메모가 달라요."); }
        Ok(written)
    }
}

/// Every byte counts, the name does not. It stops between two blocks.
#[test]
fn made_from_compares_all_bytes_and_stops() {
    let dir = crate::test_support::TempDir::new("made_from");
    let tak = dir.join("walk.tak");
    // Longer than a few blocks. What follows the compound file belongs to the TAK.
    let mut raw = crate::sample_tak::sample_tak_for_label_walk();
    raw.resize(5 * IO_CHUNK + 7, 3);
    std::fs::write(&tak, &raw).unwrap();
    let takm = dir.join("walk.takm");
    super::write(&mut File::create(&takm).unwrap(), &raw, "walk.tak", "").unwrap();
    let renamed = dir.join("new name.tak");
    std::fs::rename(&tak, &renamed).unwrap();
    let ask = |path: &Path| made_from(&takm, path, &|| false).unwrap();
    assert_eq!(ask(&renamed), Some(true));
    assert!(!matches_source(&takm, &renamed).unwrap());
    // The right name and size, one other byte.
    for at in [100, raw.len() / 2, raw.len() - 1] {
        let mut other = raw.clone();
        other[at] ^= 1;
        std::fs::write(&tak, &other).unwrap();
        assert_eq!(ask(&tak), Some(false), "byte {at}");
    }
    std::fs::write(&tak, &raw[1..]).unwrap();
    assert_eq!(ask(&tak), Some(false));
    for last in 0..6 {
        let asked = std::cell::Cell::new(0);
        let stop = || { asked.set(asked.get() + 1); asked.get() > last };
        assert_eq!(made_from(&takm, &renamed, &stop).unwrap(), None);
        assert_eq!(asked.get(), last + 1, "not one block more");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(dir: &crate::test_support::TempDir, name: &str, raw: &[u8]) -> PathBuf {
        let path = dir.join(name);
        let mut legacy = Vec::new();
        super::super::write(&mut legacy, raw, "fixture.tak", "test").unwrap();
        let mut packed = Vec::new();
        super::super::write_v2_from_v1(&mut packed, &legacy).unwrap();
        std::fs::write(&path, packed).unwrap();
        path
    }

    #[test]
    fn is_embedded_c3d_archive_matches_path_probe() {
        let dir = crate::test_support::TempDir::new("embedded_c3d_archive");
        let hybrid = packed(&dir, "hybrid.takm", &crate::sample_tak::reversed_plate_take(false));
        let c3d = dir.join("motion.takm");
        let source = Source {
            name: "sample.c3d".into(),
            size: 3,
            sha256: crate::tak::container::sha256_hex(b"abc"),
        };
        let motion = Motion { source, progress: None, image: b"abc".to_vec(), tail: Vec::new() };
        let mut bytes = Vec::new();
        motion.encode(&mut bytes).unwrap();
        std::fs::write(&c3d, bytes).unwrap();
        for path in [&hybrid, &c3d] {
            let file = File::open(path).unwrap();
            let len = file.metadata().unwrap().len();
            let archive = v2::Archive::open(&file, len).unwrap();
            assert_eq!(is_embedded_c3d_archive(&archive), is_embedded_c3d(path), "{path:?}");
        }
        assert!(!is_embedded_c3d(&hybrid));
        assert!(is_embedded_c3d(&c3d));
    }

    #[test]
    fn compact_archive_source_check_and_c3d_probe() {
        let dir = crate::test_support::TempDir::new("compact_motion");
        let raw = crate::takm::v2::compact_pair_take(30);
        let source = dir.join("sample.tak");
        std::fs::write(&source, &raw).unwrap();
        let compact = dir.join("sample.takm");
        std::fs::write(&compact, crate::takm::v2::compact_pair_archive(30)).unwrap();
        assert!(!is_embedded_c3d(&compact));
        assert!(matches_source(&compact, &source).unwrap());
        assert_eq!(made_from(&compact, &source, &|| false).unwrap(), Some(true));
        let renamed = dir.join("other name.tak");
        std::fs::rename(&source, &renamed).unwrap();
        assert!(!matches_source(&compact, &renamed).unwrap());
        assert_eq!(made_from(&compact, &renamed, &|| false).unwrap(), Some(true));
        let mut other = raw;
        other[0] ^= 1;
        let changed = dir.join("changed.tak");
        std::fs::write(&changed, &other).unwrap();
        assert_eq!(made_from(&compact, &changed, &|| false).unwrap(), Some(false));
    }

}
