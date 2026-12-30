//! Save passthrough: deferred samples travel source -> bounded buffer -> output only.
use super::*;
use crate::edit::rescue::{Filled, Rescue};
use crate::edit::source::{Source, Stream, SAVE_READ_LIMIT};

pub(super) struct Data {
    pub(super) source: Source,
    /// The source file. None when every record comes from memory.
    file: Option<File>,
    streams: Vec<Stream>,
    table: Value,
    pub(super) tail: Vec<u8>,
    output_table: Option<Value>,
    output_seal: Option<[u8;32]>,
    output_form: Option<takm::v2_write::Form>,
}
pub(super) fn now()->String{
    let secs=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|d|d.as_secs() as i64);
    comments::iso_time(comments::civil_from_unix(secs),0)
}

impl Data {
    pub fn read(path:&Path,snapshot:&DocumentSnapshot,source:Source)->Result<Self,EditError>{
        let file=File::open(path).map_err(error)?;
        let mut streams=Self::kept(&source);
        Self::put_markers(&mut streams,snapshot)?;
        #[cfg(test)]
        super::tests::after_source_read();
        let tail = source.comment_bytes(path, Some(&file))?;
        let table=if let Some(table)=&source.table {
            table.clone()
        }else{
            let mut dropped=Vec::new();
            for s in source.streams.iter().filter(|s|s.name==takm::CAMERA_STREAM){
                let mut h=Sha256::new();
                for (off,n) in s.map.pieces(0,s.map.len){let mut b=vec![0;n];tak::fast_read::read_exact_at(&file,&mut b,off).map_err(error)?;h.update(b);}
                dropped.push(json!({"name":s.name,"index":s.index,"size":s.map.len,"sha256":format!("{:x}",h.finalize())}));
            }
            let secs=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|d|d.as_secs() as i64);
            // The complete source hash is filled while staging deferred bytes during save.
            json!({"format":"takm","layout":takm::LAYOUT,"made_by":format!("tak_viewer {}",env!("CARGO_PKG_VERSION")),
                "made_at":comments::iso_time(comments::civil_from_unix(secs),0),
                "source":{"name":path.file_name().unwrap_or_default().to_string_lossy(),"size":source.len,"sha256":"0".repeat(64)},
                "streams":[],"dropped":dropped})
        };
        Ok(Self{source,file:Some(file),streams,table,tail,output_table:None,output_seal:None,output_form:None})
    }

    /// The same document with nothing read from disk: the opened file is gone or not it anymore.
    pub fn from_memory(rescue:&Rescue,list:&[comments::Comment],snapshot:&DocumentSnapshot)->Result<Self,EditError>{
        if let Some(what)=rescue.missing(){
            return Err(error(format!("원본이 바뀌기 전에 {what}을 다 읽지 못해서, 빠진 것 없는 파일을 만들 수 없어요. 원본을 원래 이름과 내용으로 돌려놓으면 저장할 수 있어요.")));
        }
        let old=&rescue.source;
        let filled=rescue.filled.get();
        let mut original=old.streams.clone();
        let mut samples=filled.into_iter().flat_map(|f|&f.samples);
        for s in &mut original {
            match s.name.as_str() {
                "Nodes.dat"=>s.bytes=rescue.creation.nodes().to_vec(),
                "Channels.dat"=>s.bytes=rescue.creation.channels().to_vec(),
                _=>{}
            }
            for (a,b) in std::mem::take(&mut s.deferred) {
                let from=samples.next().filter(|f|f.len() as u64==b-a).ok_or(EditError::UnsupportedLayout)?;
                s.bytes.get_mut(a as usize..b as usize).ok_or(EditError::UnsupportedLayout)?.copy_from_slice(from);
            }
        }
        let source=Source{streams:original,table:old.table.clone(),header:old.header.clone(),table_bytes:old.table_bytes.clone(),
            seal:old.seal,archive_digest:old.archive_digest,tail_start:old.tail_start,v2_tail:None,journal_guard:None,len:old.len,first_points:old.first_points,compact:old.compact.clone()};
        let mut streams=Self::kept(&source);
        Self::put_markers(&mut streams,snapshot)?;
        let now=now();
        let table=match (&source.table,filled) {
            (Some(table),_)=>table.clone(),
            (None,Some(filled))=>json!({"format":"takm","layout":takm::LAYOUT,"made_by":format!("tak_viewer {}",env!("CARGO_PKG_VERSION")),
                "made_at":now,"source":{"name":rescue.name,"size":source.len,"sha256":filled.source_sha},"streams":[],
                "dropped":filled.dropped.iter().map(|(name,index,size,sha)|json!({"name":name,"index":index,"size":size,"sha256":sha})).collect::<Vec<_>>()}),
            (None,None)=>return Err(EditError::UnsupportedLayout),
        };
        Ok(Self{tail:rescue.comment_tail(rescue.tail.clone(),list,&now),source,file:None,streams,table,output_table:None,output_seal:None,output_form:None})
    }

    pub fn add_comments(&mut self,events:&[comments::Event]){
        if events.is_empty() {return;}
        let history = comments::OperationHistory::at_batch_start(&self.tail);
        if !self.tail.is_empty() && !self.tail.ends_with(b"\n") {self.tail.extend_from_slice(b"\r\n");}
        for event in events.iter().filter(|e| history.pending(e)) {
            self.tail.extend_from_slice(comments::encode(event).as_bytes());
        }
    }

    fn kept(source:&Source)->Vec<Stream>{
        source.streams.iter().filter(|s|s.name!=takm::CAMERA_STREAM || source.seal.is_some()).cloned().collect()
    }

    fn put_markers(streams:&mut [Stream],snapshot:&DocumentSnapshot)->Result<(),EditError>{
        let ni=streams.iter().position(|s|s.name=="Nodes.dat").ok_or(EditError::UnsupportedLayout)?;
        let ci=streams.iter().position(|s|s.name=="Channels.dat").ok_or(EditError::UnsupportedLayout)?;
        let (nodes,channels)=serialize_markers(snapshot,&streams[ni].bytes,&streams[ci].bytes)?;
        // Analog records stay in order. Their new positions may move after marker edits.
        let old=tak::channels::iter_channel_inventory(&streams[ci].bytes).map_err(error)?;
        let new=tak::channels::iter_channel_inventory(&channels).map_err(error)?;
        let mut moved=Vec::new();
        for &(a,b) in &streams[ci].deferred {
            let rec=old.iter().find(|r|r.data_start as u64==a && r.data_end as u64==b).ok_or(EditError::UnsupportedLayout)?;
            let occurrence=old.iter().take_while(|r|r.start!=rec.start).filter(|r|r.uid==rec.uid && r.name==rec.name && r.kind==rec.kind).count();
            let other=new.iter().filter(|r|r.uid==rec.uid && r.name==rec.name && r.kind==rec.kind).nth(occurrence).ok_or(EditError::UnsupportedLayout)?;
            if other.data_end-other.data_start != (b-a) as usize {return Err(EditError::UnsupportedLayout);}
            moved.push((other.data_start as u64,other.data_end as u64));
        }
        streams[ni].bytes=nodes;streams[ci].bytes=channels;streams[ci].deferred=moved;
        Ok(())
    }
    pub fn write(
        &mut self, file: &mut File, save_v2: bool,
        inject: &mut impl FnMut(&str) -> Result<(), EditError>,
    ) -> Result<u64, EditError> {
        if !save_v2 {
            let fixed = self.write_logical(file, false, inject)?;
            inject("before_sync")?;
            file.sync_all().map_err(error)?;
            return Ok(fixed);
        }
        let mut image = std::io::Cursor::new(Vec::new());
        self.write_logical(&mut image, true, inject)?;
        let logical = image.into_inner();
        if self.source.compact.is_some() {
            let written = self.write_compact_save(file, &logical)?;
            if file.metadata().map_err(error)?.len() != written.size { return Err(EditError::UnsupportedLayout); }
            inject("before_sync")?;
            file.sync_all().map_err(error)?;
            return Ok(written.fixed_identity);
        }
        if self.source.table.is_none() && self.source.archive_digest.is_none() && self.source.seal.is_none() {
            let converted = takm::v2_write::write_conversion(file, &logical, &self.tail).map_err(error)?;
            if file.metadata().map_err(error)?.len() != converted.written.size { return Err(EditError::UnsupportedLayout); }
            self.output_form = Some(converted.form);
            inject("before_sync")?;
            file.sync_all().map_err(error)?;
            return Ok(converted.written.fixed_identity);
        }
        let devices = match (&self.file, self.source.archive_digest) {
            (Some(input), Some(digest)) if self.source.len <= SAVE_READ_LIMIT => {
                let len = input.metadata().map_err(error)?.len();
                takm::v2::Archive::open(input, len).and_then(|archive| archive.device_parts(digest))
                    .map_err(|_| conflict())?
            }
            _ => None,
        };
        let written = takm::v2_write::archive_with_devices(file, &logical, &self.tail, devices).map_err(error)?;
        if file.metadata().map_err(error)?.len() != written.size { return Err(EditError::UnsupportedLayout); }
        self.output_form = Some(takm::v2_write::Form::Ordinary);
        inject("before_sync")?;
        file.sync_all().map_err(error)?;
        Ok(written.fixed_identity)
    }

    fn write_compact_save(
        &mut self, file: &mut File, logical: &[u8],
    ) -> Result<takm::v2_write::Written, EditError> {
        let old = self.source.compact.as_ref().ok_or(EditError::UnsupportedLayout)?;
        if !old.first_points_valid { return Err(first_points_error()); }
        let old_origin = old.origin.ok_or_else(first_points_error)?;
        let old_fixed = self.source.logical_fixed()?;
        let old_present = takm::v2_write::compact_parts(&old_fixed)
            .map_err(|_| first_points_error())?
            .present().map_err(|_| first_points_error())?;
        let new_parts = takm::v2_write::compact_parts(logical).map_err(|_| first_points_error())?;
        let new_present = new_parts.present().map_err(|_| first_points_error())?;
        let (first, first_points) = takm::compact::rebase_with_first(&old.first_points, &old_present, &new_present)
            .map_err(|_| first_points_error())?;
        let origin = match old_origin {
            takm::FirstPointsOrigin::Recorded => takm::compact::Origin::Recorded,
            takm::FirstPointsOrigin::Imported => takm::compact::Origin::Imported,
        };
        let tail = if self.tail == old.logical_tail {
            old.physical_tail.clone()
        } else {
            takm::v2_write::compact_tail(&self.tail).map_err(error)?
        };
        let doc = takm::compact::Document {
            manifest: new_parts.manifest,
            presence: new_parts.presence,
            recovery: new_parts.recovery,
            channels: new_parts.channels,
            tail,
            first,
            origin,
        };
        let reuse = takm::compact::Reuse {
            first_points: Some(&first_points),
            plates: Some(&old.plates),
            analog: Some(&old.analog),
            ..Default::default()
        };
        let encoded = takm::compact::encode_with(&doc, &reuse).map_err(|_| first_points_error())?;
        file.set_len(0).map_err(error)?;
        file.seek(SeekFrom::Start(0)).map_err(error)?;
        file.write_all(&encoded.bytes).map_err(error)?;
        self.output_form = Some(takm::v2_write::Form::Compact);
        Ok(takm::v2_write::Written {
            size: encoded.bytes.len() as u64,
            fixed_identity: encoded.fixed_identity,
        })
    }

    fn write_logical(
        &mut self, file: &mut (impl Read + Write + Seek), save_v2: bool,
        inject: &mut impl FnMut(&str) -> Result<(), EditError>,
    ) -> Result<u64, EditError> {
        let mut offset=takm::HEADER_LEN;
        let mut entries=Vec::new();
        for (i, s) in self.streams.iter().enumerate() {
            let ordinal = self.source.table.as_ref().map_or_else(
                || json!(s.index), |table| table["streams"][i]["index"].clone(),
            );
            entries.push(json!({"name":s.name,"index":ordinal,"offset":offset,"size":s.bytes.len(),"sha256":"0".repeat(64)}));
            offset=offset.checked_add(s.bytes.len() as u64).ok_or(EditError::UnsupportedLayout)?;
        }
        // Stage deferred samples directly into their final output positions while hashing
        // the source once in physical file order. This preserves the complete TAK provenance
        // hash even for fragmented sector chains, with bounded memory and one source sample
        // read. Final sequential emission reuses these staged bytes for hashes/sealing.
        let mut copies=Vec::new();
        for (i,stream) in self.streams.iter().enumerate() {
            let base=self.source.streams.iter().find(|o|o.index==stream.index && o.name==stream.name).ok_or(EditError::UnsupportedLayout)?;
            let output_base=entries[i]["offset"].as_u64().ok_or(EditError::UnsupportedLayout)?;
            for (&(a,b),&(new_a,new_b)) in base.deferred.iter().zip(&stream.deferred) {
                if b-a!=new_b-new_a{return Err(EditError::UnsupportedLayout);}
                let mut output_at=output_base+new_a;
                for (input_at,len) in base.map.pieces(a,b){copies.push((input_at,input_at+len as u64,output_at));output_at+=len as u64;}
            }
        }
        copies.sort_unstable();
        if let Some(from)=&self.file {
        let before=from.metadata().map_err(error)?;
        let mut hash=Sha256::new();let mut buffer=vec![0;64*1024];let mut off=0;let mut first=0;
        while (self.source.table.is_none() || !copies.is_empty()) && off<self.source.len {
            let n=(self.source.len-off).min(buffer.len() as u64) as usize;let chunk=&mut buffer[..n];
            tak::fast_read::read_exact_at(from,chunk,off).map_err(error)?;hash.update(&*chunk);
            while first<copies.len() && copies[first].1<=off {first+=1;}
            for &(a,b,dest) in copies[first..].iter().take_while(|c|c.0<off+n as u64){
                let lo=a.max(off);let hi=b.min(off+n as u64);
                if lo<hi {file.seek(SeekFrom::Start(dest+lo-a)).map_err(error)?;file.write_all(&chunk[(lo-off) as usize..(hi-off) as usize]).map_err(error)?;}
            }
            off+=n as u64;
        }
        let after=from.metadata().map_err(error)?;
        if (before.len(),before.modified().ok())!=(after.len(),after.modified().ok()){return Err(conflict());}
        if self.source.table.is_none(){self.table["source"]["sha256"]=format!("{:x}",hash.finalize()).into();}
        }
        file.seek(SeekFrom::Start(0)).map_err(error)?;
        self.table["streams"]=entries.into();
        let template=serde_json::to_vec(&self.table).map_err(error)?;
        let fixed=offset.checked_add(template.len() as u64).ok_or(EditError::UnsupportedLayout)?;
        if save_v2 && fixed > takm::v2_write::MAX_LOGICAL as u64 - takm::SEAL_LEN {
            return Err(EditError::UnsupportedLayout);
        }
        let mut header=[0;takm::HEADER_LEN as usize];
        header[..8].copy_from_slice(&takm::MAGIC);header[8..12].copy_from_slice(&takm::LAYOUT.to_le_bytes());
        header[16..24].copy_from_slice(&offset.to_le_bytes());header[24..32].copy_from_slice(&(template.len() as u64).to_le_bytes());header[32..40].copy_from_slice(&fixed.to_le_bytes());
        let mut output=Sha256::new();file.write_all(&header).map_err(error)?;output.update(header);inject("during_write")?;
        if self.source.seal.is_some() && (1 << 20..=SAVE_READ_LIMIT).contains(&fixed)
            && self.source.streams.iter().chain(&self.streams).all(|s| s.deferred.is_empty()) {
            self.write_resident(file, &mut output)?;
        } else {
            self.write_staged(file, &mut output)?;
        }
        let table=serde_json::to_vec(&self.table).map_err(error)?;
        if table.len()!=template.len(){return Err(EditError::UnsupportedLayout);}
        file.write_all(&table).map_err(error)?;output.update(&table);
        let seal:[u8;32]=output.finalize().into();file.write_all(&seal).map_err(error)?;
        if !save_v2 { file.write_all(&self.tail).map_err(error)?; }
        self.output_table=Some(self.table.clone());self.output_seal=Some(seal);Ok(fixed)
    }

    // The four hashes have different boundaries. Run them on the immutable
    // slices concurrently, retaining the original byte order in each hash.
    fn write_resident(&mut self, file: &mut impl Write, output: &mut Sha256) -> Result<(), EditError> {
        let source = &self.source;
        let streams = &self.streams;
        let table = &mut self.table;
        std::thread::scope(|scope| {
            let verify = scope.spawn(|| source.verify_resident());
            let old = scope.spawn(|| {
                for (i, stream) in source.streams.iter().enumerate() {
                    if let Some(expected) = source.table.as_ref().and_then(|t| t["streams"][i]["sha256"].as_str()) {
                        if expected != format!("{:x}", Sha256::digest(&stream.bytes)) { return Err(conflict()); }
                    }
                }
                Ok(())
            });
            let new = scope.spawn(|| {
                for (i, stream) in streams.iter().enumerate() {
                    table["streams"][i]["sha256"] = format!("{:x}", Sha256::digest(&stream.bytes)).into();
                }
            });
            for stream in streams {
                file.write_all(&stream.bytes).map_err(error)?;
                output.update(&stream.bytes);
            }
            verify.join().map_err(|_| conflict())??;
            old.join().map_err(|_| conflict())??;
            new.join().map_err(|_| conflict())
        })
    }

    fn write_staged(&mut self, file: &mut (impl Read + Write + Seek), output: &mut Sha256) -> Result<(), EditError> {
        let mut original=Sha256::new();original.update(&self.source.header);
        let mut buffer=vec![0;64*1024];
        for (i,s) in self.streams.iter().enumerate(){
            let base=self.source.streams.iter().find(|o|o.index==s.index && o.name==s.name).ok_or(EditError::UnsupportedLayout)?;
            let mut old=Sha256::new();let mut new=Sha256::new();let mut a=0usize;let mut prev=0usize;
            if base.deferred.len()!=s.deferred.len(){return Err(EditError::UnsupportedLayout);}
            for (&(start,end),&(new_start,new_end)) in base.deferred.iter().zip(&s.deferred){
                if new_end-new_start!=end-start{return Err(EditError::UnsupportedLayout);}
                let before=&base.bytes[prev..start as usize];original.update(before);old.update(before);
                let before=&s.bytes[a..new_start as usize];file.write_all(before).map_err(error)?;output.update(before);new.update(before);
                let stage_at=entries_offset(&self.table,i)?+new_start;
                let mut done=0u64;
                while done<end-start {
                    let size=(end-start-done).min(buffer.len() as u64) as usize;let b=&mut buffer[..size];
                    file.seek(SeekFrom::Start(stage_at+done)).map_err(error)?;
                    file.read_exact(b).map_err(error)?;
                    file.seek(SeekFrom::Start(stage_at+done)).map_err(error)?;
                    file.write_all(b).map_err(error)?;output.update(&*b);new.update(&*b);original.update(&*b);old.update(&*b);done+=size as u64;
                }
                prev=end as usize;a=new_end as usize;
            }
            let bytes=&base.bytes[prev..];original.update(bytes);old.update(bytes);
            let bytes=&s.bytes[a..];file.write_all(bytes).map_err(error)?;output.update(bytes);new.update(bytes);
            let old_digest=format!("{:x}",old.finalize());
            if let Some(expected)=self.source.table.as_ref().and_then(|t|t["streams"][i]["sha256"].as_str()){
                if expected!=old_digest{return Err(conflict());}
            }
            self.table["streams"][i]["sha256"]=format!("{:x}",new.finalize()).into();
        }
        if let Some(seal)=self.source.seal{original.update(&self.source.table_bytes);if <[u8;32]>::from(original.finalize())!=seal{return Err(conflict());}}
        Ok(())
    }
    pub fn validate(&self,path:&Path,snapshot:&DocumentSnapshot)->Result<(Source, Option<Filled>),EditError>{
        let mut actual=Source::read_for_save(path)?;
        let complete = actual.archive_digest.is_some() || actual.len <= SAVE_READ_LIMIT;
        if !complete {
            // The selective reader leaves analog samples deferred. Include them in the seal.
            let mut file = File::open(path).map_err(error)?;
            let mut hash = Sha256::new();
            let count = actual.tail_start - takm::SEAL_LEN;
            if std::io::copy(&mut std::io::BufReader::with_capacity(2 << 20, Read::take(&mut file, count)), &mut HashWriter(&mut hash)).map_err(error)? != count
                || Some(<[u8;32]>::from(hash.finalize())) != actual.seal { return Err(conflict()); }
        }
        if actual.table.as_ref()!=self.output_table.as_ref() || actual.seal!=self.output_seal || actual.streams.len()!=self.streams.len(){return Err(EditError::UnsupportedLayout);}
        for (a,b) in actual.streams.iter().zip(&self.streams){
            if a.index != b.index || a.name != b.name || a.bytes.len() != b.bytes.len() {
                return Err(EditError::UnsupportedLayout);
            }
            if complete || b.deferred.is_empty() {
                let mut cursor = 0;
                let skip = if complete { &b.deferred } else { &a.deferred };
                for &(start, end) in skip {
                    if a.bytes[cursor..start as usize] != b.bytes[cursor..start as usize] {
                        return Err(EditError::UnsupportedLayout);
                    }
                    cursor = end as usize;
                }
                if a.bytes[cursor..] != b.bytes[cursor..] {
                    return Err(EditError::UnsupportedLayout);
                }
            } else if a.bytes != b.bytes || a.deferred != b.deferred {
                return Err(EditError::UnsupportedLayout);
            }
        }
        let tail = actual.comment_bytes(path, None)?;
        if tail!=self.tail{return Err(EditError::UnsupportedLayout);}
        let compact_output = self.output_form == Some(takm::v2_write::Form::Compact);
        if compact_output != actual.compact.is_some() { return Err(EditError::UnsupportedLayout); }
        if compact_output {
            let now = actual.compact.as_ref().ok_or(EditError::UnsupportedLayout)?;
            if !now.first_points_valid { return Err(first_points_error()); }
            let now_origin = now.origin.ok_or_else(first_points_error)?;
            let new_fixed = actual.logical_fixed()?;
            let new_present = takm::v2_write::compact_parts(&new_fixed)
                .map_err(|_| first_points_error())?
                .present().map_err(|_| first_points_error())?;
            let first = takm::compact::decode_first(&now.first_points, &new_present)
                .map_err(|_| first_points_error())?;
            match &self.source.compact {
                Some(old) => {
                    let old_origin = old.origin.ok_or_else(first_points_error)?;
                    if now_origin != old_origin { return Err(first_points_error()); }
                    if now.first_points.get(72..104) != old.first_points.get(72..104) {
                        return Err(first_points_error());
                    }
                    if now.plates != old.plates || now.analog != old.analog {
                        return Err(EditError::UnsupportedLayout);
                    }
                    let expected_tail = if self.tail == old.logical_tail {
                        old.physical_tail.clone()
                    } else {
                        takm::v2_write::compact_tail(&self.tail).map_err(error)?
                    };
                    if now.physical_tail != expected_tail {
                        return Err(EditError::UnsupportedLayout);
                    }
                }
                None => {
                    if now_origin != takm::FirstPointsOrigin::Imported { return Err(first_points_error()); }
                    if now.first_points.get(72..104) != now.first_points.get(104..136) {
                        return Err(first_points_error());
                    }
                    let expected_tail = takm::v2_write::compact_tail(&self.tail).map_err(error)?;
                    if now.physical_tail != expected_tail { return Err(EditError::UnsupportedLayout); }
                    if takm::compact::fingerprint(&first).map_err(|_| first_points_error())?
                        != takm::compact::fingerprint(&new_present).map_err(|_| first_points_error())?
                    {
                        return Err(first_points_error());
                    }
                }
            }
        }
        let samples = Rescue::validated_samples(&mut actual)?;
        let (prepared,_)=PreparedInput::from_source(path, &actual)?;
        prepared.verify_saved_markers(snapshot)?;
        Ok((actual, samples))
    }
}

fn entries_offset(table:&Value,index:usize)->Result<u64,EditError>{table["streams"][index]["offset"].as_u64().ok_or(EditError::UnsupportedLayout)}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn save_resident_hashes_match_streaming_and_reject_inconsistent_records() {
        let dir = TempDir::new("resident_hashes");
        let path = dir.join("source.takm");
        takm::write(&mut File::create(&path).unwrap(), &crate::sample_tak::sample_tak_with_devices(),
                    "synthetic.tak", "test").unwrap();
        let (input, _) = PreparedInput::read_from_path(&path).unwrap();
        let mut doc = crate::edit::EditDocument::unloaded(path.clone());
        doc.install_prepared(doc.revision(), input).unwrap();
        crate::edit::shift_first_sample(&mut doc, 1.);
        let mut source = Source::read_for_save(&path).unwrap();
        for stream in &mut source.streams { stream.deferred.clear(); }
        let mut data = Data::read(&path, &doc.snapshot(), source).unwrap();
        let mut serial = std::io::Cursor::new(Vec::new());
        let mut a = Sha256::new();
        data.write_staged(&mut serial, &mut a).unwrap();
        let expected = data.table.clone();
        for row in data.table["streams"].as_array_mut().unwrap() { row["sha256"] = Value::Null; }
        let mut bytes = Vec::new();
        let mut b = Sha256::new();
        data.write_resident(&mut bytes, &mut b).unwrap();
        assert_eq!(serial.into_inner(), bytes);
        assert_eq!(a.finalize(), b.finalize());
        assert_eq!(data.table, expected);
        data.source.table.as_mut().unwrap()["streams"][0]["sha256"] = "incorrect".into();
        assert_eq!(data.write_resident(&mut Vec::new(), &mut Sha256::new()), Err(conflict()));
    }
}
