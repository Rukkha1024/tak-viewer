//! Selective original-stream access shared by edit preparation, creation and conflict checks.
//! Layout 2 edits use the verified logical archive streams.
use super::EditError;
use super::rescue::Rescue;
use super::source_check::NativeLayout;
use crate::{tak, takm};
use tak::container::{follow, sparse_fat, u32_at, words, Container};
use tak::fast_read::{StreamMap, read_exact_at};
use std::{fs::File, path::Path};
use sha2::{Digest, Sha256};

/// Older TAKM saves read complete channel bytes only within this bound.
pub(super) const SAVE_READ_LIMIT: u64 = 128 << 20;

fn error(e: impl std::fmt::Display) -> EditError { EditError::Other(e.to_string()) }
#[derive(Clone)]
pub(super) struct Stream {
    pub name: String,
    pub index: usize,
    pub map: StreamMap,
    pub bytes: Vec<u8>,
    pub deferred: Vec<(u64,u64)>,
}
#[derive(Clone)]
pub(super) struct Source {
    pub streams: Vec<Stream>,
    pub table: Option<serde_json::Value>,
    pub header: Vec<u8>,
    pub table_bytes: Vec<u8>,
    pub seal: Option<[u8;32]>,
    pub archive_digest: Option<[u8;32]>,
    pub tail_start: u64,
    pub v2_tail: Option<Vec<u8>>,
    pub journal_guard: Option<[u8;32]>,
    pub len: u64,
    pub first_points: Option<crate::takm::FirstPoints>,
    pub(super) compact: Option<CompactSource>,
}

/// Packed compact payloads and journal that a marker save must keep.
#[derive(Clone)]
pub(super) struct CompactSource {
    pub(super) first_points: Vec<u8>,
    pub(super) first_points_valid: bool,
    pub(super) origin: Option<crate::takm::FirstPointsOrigin>,
    pub(super) plates: Vec<u8>,
    pub(super) analog: Vec<u8>,
    pub(super) logical_tail: Vec<u8>,
    pub(super) physical_tail: Vec<u8>,
}
fn fill(file: &File, img: &mut [u8], unit: u64, sectors: &[u32]) -> Result<(),EditError> {
    for &sector in sectors {
        let off = (sector as u64 + 1) * unit;
        let end = off.checked_add(unit).ok_or(EditError::UnsupportedLayout)?.min(img.len() as u64);
        let buf = img.get_mut(off as usize..end as usize).ok_or(EditError::UnsupportedLayout)?;
        read_exact_at(file, buf, off).map_err(error)?;
    }
    Ok(())
}
impl Source {
    /// Rebuild the logical layout-1 body from the decoded streams.
    pub(super) fn logical_fixed(&self) -> Result<Vec<u8>, EditError> {
        let mut fixed = Vec::new();
        fixed.extend_from_slice(&self.header);
        for stream in &self.streams {
            fixed.extend_from_slice(&stream.bytes);
        }
        fixed.extend_from_slice(&self.table_bytes);
        if let Some(seal) = &self.seal {
            fixed.extend_from_slice(seal);
        }
        Ok(fixed)
    }

    /// Keep the captured archive journal or read the entire legacy tail, even a torn suffix.
    pub(super) fn comment_bytes(&self, path: &Path, input: Option<&File>) -> Result<Vec<u8>, EditError> {
        use std::io::{Read, Seek, SeekFrom};
        if let Some(raw) = &self.v2_tail { return Ok(raw.clone()); }
        if self.seal.is_some() {
            let mut file = input.map_or_else(|| File::open(path), File::try_clone).map_err(error)?;
            file.seek(SeekFrom::Start(self.tail_start)).map_err(error)?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(error)?;
            return Ok(bytes);
        }
        let mut bytes = crate::comments::header_line().into_bytes();
        if let Some(parsed) = crate::comments::read(&crate::comments::path_for(path)).map_err(error)? {
            for event in parsed.events { bytes.extend_from_slice(crate::comments::encode(&event).as_bytes()); }
        }
        Ok(bytes)
    }

    // Editing requires a contiguous body. General TAKM readers may accept physical gaps.
    fn flat_streams(index: &takm::Index, table: u64, bytes: impl Fn(&takm::Stream) -> Vec<u8>) -> Result<Vec<Stream>, EditError> {
        let mut streams = Vec::with_capacity(index.streams.len());
        let mut offset = takm::HEADER_LEN;
        for row in &index.streams {
            if row.offset != offset { return Err(EditError::UnsupportedLayout); }
            offset = offset.checked_add(row.size).ok_or(EditError::UnsupportedLayout)?;
            streams.push(Stream {
                name: row.name.clone(), index: row.index,
                map: StreamMap { sector: 0, chain: vec![], len: row.size, flat: Some(row.offset) },
                bytes: bytes(row), deferred: vec![],
            });
        }
        if offset != table { return Err(EditError::UnsupportedLayout); }
        Ok(streams)
    }
    /// Check a complete logical image in file order, including device samples.
    pub(super) fn verify_resident(&self) -> Result<(), EditError> {
        let mut hash = Sha256::new();
        hash.update(&self.header);
        for stream in &self.streams { hash.update(&stream.bytes); }
        hash.update(&self.table_bytes);
        if Some(<[u8; 32]>::from(hash.finalize())) != self.seal { return Err(EditError::FileChangedOnDisk); }
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self,EditError> {
        Self::read_with_layout(path, None)
    }

    pub(super) fn read_with_layout(path: &Path, layout: Option<&mut Option<NativeLayout>>) -> Result<Self,EditError> {
        Self::load(path, layout, false, None)
    }

    pub(super) fn read_for_save(path: &Path) -> Result<Self,EditError> {
        Self::load(path, None, true, None)
    }

    pub(super) fn read_prepared_archive(path: &Path, prepared: &Rescue) -> Result<Self, EditError> {
        Self::load(path, None, true, Some(prepared))
    }

    fn load(path: &Path, layout: Option<&mut Option<NativeLayout>>, save: bool, prepared: Option<&Rescue>) -> Result<Self,EditError> {
        Self::load_open(&File::open(path).map_err(error)?, layout, save, prepared)
    }

    pub(super) fn load_open(file: &File, layout: Option<&mut Option<NativeLayout>>, save: bool, prepared: Option<&Rescue>) -> Result<Self,EditError> {
        let metadata = file.metadata().map_err(error)?;
        let stamp = (metadata.len(), metadata.modified().ok());
        let len = metadata.len();
        let mut streams = Vec::new();
        let mut magic = [0;8]; read_exact_at(&file,&mut magic,0).map_err(error)?;
        if takm::v2::is_archive(&file, len).map_err(error)? {
            let mut archive = takm::v2::Archive::open(&file, len).map_err(error)?;
            let first_points = archive.first_points_facts().map_err(error)?;
            let compact_profile = takm::v2::is_compact_catalog(archive.catalog_bytes());
            let (identity, archive_digest) = if save && prepared.is_none() {
                archive.verify_for_save()
            } else {
                archive.verify_seal()
            }.map_err(error)?;
            if save { super::save::journal_start(len, identity)?; }
            let mut source = if let Some(copy) = prepared {
                if copy.source.archive_digest != Some(archive_digest) || copy.fixed_len() != identity {
                    return Err(EditError::FileChangedOnDisk);
                }
                copy.archive_body()?
            } else {
                Self::decode_archive(&archive)?
            };
            // A prepared archive body (cloned from its rescue) already carries the
            // packed device and first-points slices for the verified fixed body.
            let reused_compact = if compact_profile { source.compact.take() } else { None };
            let parts = if compact_profile && reused_compact.is_none() {
                archive.compact_source_parts().map_err(error)?
            } else {
                None
            };
            let mut journal_guard = None;
            let (tail, physical_tail) = if compact_profile {
                let (journal, raw) = archive.read_journal_raw(|bytes| {
                    if save { journal_guard = Some(Sha256::new().chain_update(archive_digest).chain_update(bytes).finalize().into()); }
                }).map_err(error)?;
                (journal.bytes, Some(raw))
            } else {
                let journal = archive.read_journal(|bytes| {
                    if save { journal_guard = Some(Sha256::new().chain_update(archive_digest).chain_update(bytes).finalize().into()); }
                }).map_err(error)?;
                (journal.bytes, None)
            };
            let after = file.metadata().map_err(error)?;
            if stamp != (after.len(), after.modified().ok()) { return Err(EditError::FileChangedOnDisk); }
            source.archive_digest = Some(archive_digest);
            source.tail_start = takm::v2_write::comment_header(identity);
            source.v2_tail = Some(tail);
            source.journal_guard = journal_guard;
            source.len = len;
            source.first_points = first_points;
            let logical_tail = source.v2_tail.clone().unwrap_or_default();
            let physical_tail = physical_tail.unwrap_or_default();
            source.compact = match (reused_compact, parts) {
                (Some(mut compact), _) => {
                    compact.logical_tail = logical_tail;
                    compact.physical_tail = physical_tail;
                    Some(compact)
                }
                (None, Some(parts)) => Some(CompactSource {
                    first_points: parts.first_points,
                    first_points_valid: parts.first_points_valid,
                    origin: parts.origin,
                    plates: parts.plates,
                    analog: parts.analog,
                    logical_tail,
                    physical_tail,
                }),
                (None, None) => None,
            };
            return Ok(source);
        }
        if prepared.is_some() { return Err(EditError::FileChangedOnDisk); }
        let (table, header, table_bytes, seal, tail_start) = if magic == takm::MAGIC {
            let idx = takm::read_index(&file,len).map_err(error)?;
            let mut head = vec![0; takm::HEADER_LEN as usize];
            read_exact_at(&file,&mut head,0).map_err(error)?;
            let table_at = u64::from_le_bytes(head[16..24].try_into().unwrap());
            let mut table_bytes = vec![0; (idx.fixed_len-table_at) as usize];
            read_exact_at(&file,&mut table_bytes,table_at).map_err(error)?;
            let table = serde_json::from_slice(&table_bytes).map_err(error)?;
            let mut seal = [0;32]; read_exact_at(&file,&mut seal,idx.fixed_len).map_err(error)?;
            streams = Self::flat_streams(&idx, table_at, |_| Vec::new())?;
            (Some(table),head,table_bytes,Some(seal),idx.tail_start())
        } else {
            if len < 512 { return Err(EditError::UnsupportedLayout); }
            let mut img=vec![0;usize::try_from(len).map_err(error)?];
            read_exact_at(&file,&mut img[..512],0).map_err(error)?;
            let (unit, sectors) = sparse_fat(&img).map_err(|_| EditError::UnsupportedLayout)?;
            fill(&file,&mut img,unit,&sectors)?;
            let mut fat=Vec::new();
            for &sector in &sectors {
                let off=(sector as u64+1)*unit;
                let bytes=img.get(off as usize..(off+unit) as usize).ok_or(EditError::UnsupportedLayout)?;
                fat.extend(words(bytes));
            }
            let dir=follow(&fat,u32_at(&img,48).map_err(error)?);
            fill(&file,&mut img,unit,&dir)?;
            let mini=follow(&fat,u32_at(&img,60).map_err(error)?);
            fill(&file,&mut img,unit,&mini)?;
            let c=Container::parse(&img).map_err(error)?;
            for (index,(name,entry)) in c.streams().map_err(error)?.into_iter().enumerate() {
                let (sector,offsets)=c.physical_sectors(entry).map_err(error)?;
                let chain=offsets.into_iter().map(|off|u32::try_from(off/sector-1).map_err(error)).collect::<Result<Vec<_>,_>>()?;
                streams.push(Stream {name,index,map:StreamMap {sector,chain,len:c.entries[entry].size,flat:None},bytes:vec![],deferred:vec![]});
            }
            if let Some(layout) = layout {
                let mut offsets: Vec<_> = sectors.into_iter().chain(dir).chain(mini)
                    .map(|sector| (u64::from(sector) + 1) * unit).collect();
                offsets.sort_unstable();
                offsets.dedup();
                let mut pieces = vec![(0, img[..512].to_vec())];
                pieces.extend(offsets.into_iter().map(|offset| {
                    (offset, img[offset as usize..(offset + unit).min(len) as usize].to_vec())
                }));
                *layout = Some(pieces);
            }
            (None,vec![],vec![],None,len)
        };
        let ni = Self::unique_at(&streams, "Nodes.dat")?;
        let ci = Self::unique_at(&streams, "Channels.dat")?;
        Self::unique_at(&streams, "MetaData.dat")?;
        let nodes=streams[ni].map.read(&file,0,streams[ni].map.len).map_err(error)?;
        let (channels,deferred) = if save && seal.is_some() && len <= SAVE_READ_LIMIT {
            // A full save needs the device bytes too. Retain their ranges for the
            // same selective version fingerprint used when preparing an edit.
            let map = &streams[ci].map;
            let bytes = map.read(&file,0,map.len).map_err(error)?;
            let typed = tak::nodes::analog_device_nodes(&nodes).unwrap_or_default();
            let markers: std::collections::HashSet<_> = tak::nodes::property_records(&nodes, &tak::nodes::MARKER_SIGNATURES)
                .map_err(error)?.iter().map(|r|r.uid).collect();
            let ranges = tak::channels::iter_channel_inventory(&bytes).map_err(error)?.into_iter()
                .filter(|r| r.data_start < r.data_end
                    && !(markers.contains(&r.uid) && r.kind == "Vector3fChannel" && r.name == "Translation")
                    && !typed.iter().any(|n| n.uid == r.uid && n.forceplate))
                .map(|r| (r.data_start as u64, r.data_end as u64)).collect();
            (bytes, ranges)
        } else { tak::fast_read::edit_channels(&file,&streams[ci].map,&nodes).map_err(error)? };
        streams[ni].bytes=nodes; streams[ci].bytes=channels; streams[ci].deferred=deferred;
        for (i,s) in streams.iter_mut().enumerate() {
            if i!=ni && i!=ci && s.name!=takm::CAMERA_STREAM {s.bytes=s.map.read(&file,0,s.map.len).map_err(error)?;}
        }
        let after=file.metadata().map_err(error)?;
        if stamp!=(after.len(),after.modified().ok()){return Err(EditError::FileChangedOnDisk);}
        Ok(Self {streams,table,header,table_bytes,seal,archive_digest:None,tail_start,v2_tail:None,journal_guard:None,len,first_points:None,compact:None})
    }
    fn decode_archive(archive: &takm::v2::Archive<'_>) -> Result<Self, EditError> {
        let fixed = archive.restore_logical().map_err(error)?;
        let logical = takm::v2_write::Logical::parse(&fixed).map_err(error)?;
        let streams = Self::flat_streams(&logical.index, logical.table_at as u64, |row| logical.stream(row).to_vec())?;
        Ok(Self {
            streams,
            table: Some(logical.table),
            header: fixed[..takm::HEADER_LEN as usize].to_vec(),
            table_bytes: fixed[logical.table_at..logical.table_end].to_vec(),
            seal: Some(fixed[logical.table_end..].try_into().map_err(error)?),
            archive_digest: None, tail_start: 0, v2_tail: None, journal_guard: None, len: 0,
            first_points: None, compact: None,
        })
    }
    fn unique_at(streams: &[Stream], name: &str) -> Result<usize, EditError> {
        let mut hits = streams.iter().enumerate().filter(|(_, s)| s.name == name);
        let (index, _) = hits.next().ok_or(EditError::UnsupportedLayout)?;
        if hits.next().is_some() { return Err(EditError::UnsupportedLayout); }
        Ok(index)
    }
    pub fn unique(&self, name: &str) -> Result<&Stream, EditError> {
        Ok(&self.streams[Self::unique_at(&self.streams, name)?])
    }
    pub fn digest(&self,path:&Path)->Result<[u8;32],EditError>{
        self.digest_using(|| std::fs::metadata(path))
    }

    pub(super) fn digest_using(&self, metadata: impl FnOnce() -> std::io::Result<std::fs::Metadata>) -> Result<[u8;32], EditError> {
        let mut h=Sha256::new();
        h.update(&self.header);h.update(&self.table_bytes);
        if let Some(seal)=self.seal {h.update(seal);}
        for s in &self.streams {
            h.update((s.index as u64).to_le_bytes());h.update((s.name.len() as u64).to_le_bytes());h.update(s.name.as_bytes());
            h.update(s.map.len.to_le_bytes());
            for (off,n) in s.map.pieces(0,s.map.len) {h.update(off.to_le_bytes());h.update((n as u64).to_le_bytes());}
            let mut prev=0;
            for &(a,b) in &s.deferred {
                h.update(a.to_le_bytes());h.update(b.to_le_bytes());
                h.update(&s.bytes[prev..a as usize]);prev=b as usize;
            }
            h.update(&s.bytes[prev..]); // hash actual reads only, excluding deferred placeholders.
        }
        if self.seal.is_none() {
            let m=metadata().map_err(error)?;h.update(m.len().to_le_bytes());
            if let Some(t)=m.modified().ok().and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok()){h.update(t.as_nanos().to_le_bytes());}
        }
        Ok(h.finalize().into())
    }
}
