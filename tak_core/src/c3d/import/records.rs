//! Build native marker streams only when editing. Use the same verifier as TAKM.
use super::*;
use crate::edit::{label::CreationStreams, PreparedInput, RawSample, StreamRef};
use tak::{channels, nodes};
fn text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.encode_utf16().count() as u16).to_le_bytes());
    out.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
}
fn properties(out: &mut Vec<u8>, s: &str) {
    text(
        out,
        &serde_json::json!({"properties":[{"name":"NodeName","value":s},{"name":"NodeVisible","value":"true"}]})
            .to_string(),
    );
}
impl Opened {
    pub fn prepare(&self) -> Result<(PreparedInput, CreationStreams)> {
        let take = self.take();
        let mut nodes = vec![2];
        nodes.extend(((take.trajectories.len() + 1) as u32).to_le_bytes());
        nodes.extend(b"\x0a\x00LabelGroup");
        properties(&mut nodes, "C3D");
        nodes.extend([0; 16]);
        nodes.push(8);
        nodes.extend(GROUP);
        nodes.extend([0; 4]);
        text(&mut nodes, "C3D");
        let group = &take.label_groups[0];
        let count = (group.labels.len() as u32).to_le_bytes();
        nodes.extend(count);
        for (name, slot) in &group.labels {
            text(&mut nodes, name);
            nodes.extend(slot.to_le_bytes())
        }
        nodes.extend([1, 0, 0, 0, 0]);
        nodes.extend(count);
        for (slot, rgb) in &group.member_rgb {
            nodes.extend(GROUP);
            nodes.extend(slot.to_le_bytes());
            nodes.extend(rgb.iter().flat_map(|x| x.to_le_bytes()));
        }
        let mut channels = channels::CHANNELS_HEADER.to_vec();
        channels.extend((take.trajectories.len() as u32).to_le_bytes());
        for t in &take.trajectories {
            nodes.extend(b"\x06\x00Marker");
            properties(&mut nodes, &t.name);
            nodes.extend(nodes::MARKER_PREFIX);
            nodes.extend(t.uid);
            nodes.extend(nodes::MARKER_MIDDLE);
            nodes.extend(t.parent_uid.unwrap_or_default());
            nodes.extend(t.slot_raw.unwrap_or_default().to_le_bytes());
            channels.extend(channels::TRANSLATION);
            channels.extend(t.uid);
            channels.extend([0; 12]);
            channels.extend((t.frames.len() as u32).to_le_bytes());
            for (&frame, &xyz) in t.frames.iter().zip(&t.xyz) {
                channels.extend(RawSample::new(frame, xyz).0)
            }
        }
        let mut meta = vec![0; 6];
        let mut xml = String::from("<properties>");
        for (key, value) in &take.metadata {
            xml.push_str(&format!(
                "<property><name>{key}</name><value>{value}</value></property>"
            ))
        }
        xml.push_str("</properties>");
        meta.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        let streams = ["Nodes.dat", "Channels.dat", "MetaData.dat"]
            .iter()
            .enumerate()
            .map(|(index, name)| StreamRef {
                index,
                name: name.to_string(),
            })
            .collect();
        let (input, _) =
            PreparedInput::read_from_streams(&take.path, self.original.len(), &nodes, &channels, &meta, streams)
                .map_err(|e| TakError(format!("편집할 마커를 확인하지 못했어요. ({e})")))?;
        if !input.matches_shown_take(take) {
            return err("화면과 편집할 마커가 달라요.");
        }
        Ok((input, CreationStreams::from_streams(nodes, channels)))
    }
}
