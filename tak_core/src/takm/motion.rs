use super::*;

/// Worker-only probe. File extensions still control destination and Comment policy.
pub fn is_embedded_c3d(path: &Path) -> bool {
    if !is_takm_path(path) { return false; }
    let probe = || -> Result<bool> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(v2::is_archive(&file, len)? && v2::Archive::open(&file, len)?.motion_info()?.is_some())
    };
    probe().unwrap_or(false)
}

pub fn matches_source(path: &Path, original: &Path) -> Result<bool> {
    let source = if is_embedded_c3d(path) {
        Motion::read(path)?.source
    } else {
        verify_fixed(path)?;
        read_logical_index(path)?.source
    };
    if original.file_name().and_then(|n| n.to_str()) != Some(&source.name) { return Ok(false); }
    let file = File::open(original)?;
    let stamp = file_stamp::of(&file.metadata()?);
    if stamp.0 != source.size { return Ok(false); }
    let digest = hash_file_prefix(&file, source.size, &mut vec![0; IO_CHUNK])?;
    Ok(format!("{digest:x}") == source.sha256 && file_stamp::at(original)? == stamp)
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
