"""Generate small TAKM wire fixtures independently of the product writer."""
import argparse
import hashlib
import io
import json
import struct
import tarfile
from pathlib import Path

BLOCK = 512
END = bytes(2 * BLOCK)
HEADER = (
    b"time,kind,comment_id,markers,frame_start,frame_end,comment_type,"
    b"comment_text,shown_a,shown_b,file_a,file_b\r\n"
)
OLD = b'2026-11-23T00:00:00+09:00,add,1,Test,1,1,,"old, note",1,,legacy|123,\r\n'
JOURNAL = (
    b"2026-11-23T00:00:00+09:00,add,2,Test,8,8,,second,1,,legacy|123,\r\n",
    b"2026-11-23T00:00:00+09:00,add,3,Test,9,9,,third,1,,legacy|123,\r\n",
)
# Raw IEEE-754 words. Keep zeros, NaN payloads, infinity and a subnormal verbatim.
SAMPLES = (
    (1, 0x80000000, 1, 0x7FC000AB),
    (2, 0x3F800000, 0x40000000, 0x40400000),
    (8, 0x7F800000, 0xFF800000, 0x7F7FFFFF),
    (9, 0xFFC000BB, 0, 0x40800000),
)
# PCo 1.1.0 standalone streams encoded from SAMPLES, lane-major within each stage.
PCO = {
    "first": "70636f210300c1040105020000002200f0ffffff4f601500f81f001a2000",
    "preview": "70636f210300c1040105020000002200e0ffff0f00f0ffffef3f00220400",
    "exact": (
        "70636f210300820104010505000000330008d1ff0f00000000004080000080bf19ac"
        "05040000000000400000c00000000200"
    ),
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def json_bytes(value):
    return json.dumps(value, separators=(",", ":")).encode()


def blobs(*payloads):
    return b"".join(struct.pack("<Q", len(payload)) + payload for payload in payloads)


def fixture_streams():
    uid = bytes([1]) * 16
    node = '{"properties":[{"name":"NodeName","value":"Test"}]}'.encode("utf-16le")
    nodes = (b"\x06\x00Marker" + struct.pack("<H", len(node) // 2) + node
             + bytes(16) + bytes.fromhex("4b7d05") + uid
             + bytes.fromhex("06a69b443c0100000000000000") + bytes(20))
    xml = (
        '<properties><property name="StartFrame" value="0"/>'
        '<property name="EndFrame" value="9"/><property name="FrameRate" value="100"/>'
        '<property name="Progress" value="4"/></properties>'
    ).encode("utf-16le")
    metadata = bytes.fromhex("610cc9700500") + struct.pack("<H", len(xml) // 2) + xml
    prefix = bytes.fromhex("f30a394c020001000000")
    record = (b"\x0f\x00Vector3fChannel\x04\x0b\x00" + "Translation".encode("utf-16le")
              + uid + bytes(12) + struct.pack("<I", len(SAMPLES)))
    channels = prefix + record + b"".join(struct.pack("<4I", *sample) for sample in SAMPLES)
    return [
        ("Nodes.dat", nodes),
        ("Calibration.dat", b"duplicate one\x00"),
        ("MetaData.dat", metadata),
        ("Channels.dat", channels),
        ("Calibration.dat", b"duplicate two\xff"),
    ], prefix, record


def legacy_body(streams):
    raw = bytearray(64)
    rows = []
    # Leave ordinal 1 for the dropped camera. Physical gaps are part of the sealed body.
    for ordinal, (name, payload) in zip((0, 2, 3, 4, 5), streams, strict=True):
        raw.extend(bytes([ordinal, 0xFD]))
        rows.append(dict(name=name, index=ordinal, offset=len(raw), size=len(payload)))
        raw.extend(payload)
    raw += b"before table"
    camera = b"synthetic camera record"
    table = json_bytes(dict(
        format="takm", layout=1, made_by="wire fixture", made_at="2026-11-23T00:00:00Z",
        source=dict(name="synthetic.tak", size=4096, sha256=sha(b"synthetic source")),
        streams=rows,
        dropped=[dict(name="DeviceData/Track 0.trk", index=1, size=len(camera), sha256=sha(camera))],
    ))
    offset = len(raw)
    struct.pack_into("<8sIIQQQ", raw, 0, b"TAKM-2\r\n", 1, 0, offset, len(table), offset + len(table))
    raw += table
    return bytes(raw) + hashlib.sha256(raw).digest()


def hybrid_parts(streams, prefix, record, legacy):
    offset, fixed = struct.unpack_from("<Q8xQ", legacy, 16)
    gaps = [bytes([i, 0xFD]) for i in (0, 2, 3, 4, 5)] + [b"before table"]
    info = dict(start=0, stop=9, first=1, preview_stride=8, records=[[4, 4, "spatial", True]],
                stream_ids=[0, 2, 3], streams=len(streams))
    manifest = blobs(json_bytes(info), streams[0][1], streams[2][1], prefix, blobs(record))
    presence = blobs(struct.pack("<4I", 1, 2, 8, 2))
    recovery = blobs(legacy[:64], legacy[offset:fixed], legacy[fixed:], blobs(*gaps),
                     streams[1][1], streams[4][1])
    return {
        "manifest": ("bin.zst", "zstd", manifest),
        "presence": ("bin.zst", "zstd", presence),
        **{stage: ("pco.parts", "pco", blobs(bytes.fromhex(pco))) for stage, pco in PCO.items()},
        "plates": ("xor.zst", "xor-zstd", b""),
        "analog": ("pco.parts", "pco", blobs(b"", b"")),
        "recovery": ("bin.zst", "zstd", recovery),
    }


def tar_member(name, payload):
    member = tarfile.TarInfo(name)
    member.mode = 0o644
    member.size = len(payload)
    return member.tobuf(format=tarfile.USTAR_FORMAT) + payload + bytes(-len(payload) % BLOCK)


def fixed_archive(parts, profile=None, expanded_override=None):
    import zstandard

    catalog = {"takm": 2, "parts": {}}
    if profile:
        catalog["profile"] = profile
    members = []
    for role, (extension, codec, raw) in parts.items():
        name = f"{role}.{extension}"
        data = raw if codec == "pco" else zstandard.ZstdCompressor(level=3).compress(raw)
        expanded = 0 if codec == "pco" else len(raw)
        if expanded_override and role == expanded_override[0]:
            expanded = expanded_override[1]
        catalog["parts"][role] = [name, codec, expanded, sha(data)]
        members.append(tar_member(name, data))
    before_seal = tar_member("takm.json", json_bytes(catalog)) + b"".join(members)
    return before_seal + tar_member("seal.sha256", hashlib.sha256(before_seal).digest())


def journal_member(ordinal, row):
    return tar_member(f"comments/{ordinal:016d}-{sha(row)}.csv", row)


def flip_at(data, offset):
    return data[:offset] + bytes([data[offset] ^ 1]) + data[offset + 1:]


def fixtures():
    streams, prefix, record = fixture_streams()
    legacy = legacy_body(streams)
    parts = hybrid_parts(streams, prefix, record, legacy)
    fixed = fixed_archive(parts)
    fixed_opaque = fixed_archive({"recovery": ("bin.zst", "zstd", legacy)}, "opaque-v1")
    base = tar_member("comments.csv", HEADER + OLD)
    first, second = (journal_member(i, row) for i, row in enumerate(JOURNAL, 1))
    rows = first + second + END
    yield "legacy", legacy + HEADER + OLD + b'cut,"old'
    yield "opaque", fixed_opaque + tar_member("comments.csv", HEADER + OLD + b'cut,"old') + END
    yield "hybrid", fixed + base + rows
    yield "fixed_truncated", fixed[:BLOCK + 7]
    yield "fixed_bad_seal", flip_at(fixed, len(fixed) - BLOCK) + base + rows
    yield "fixed_bad_packed", flip_at(fixed, fixed.index(b"manifest.bin.zst\x00") + BLOCK) + base + rows
    yield "journal_earlier_corrupt", fixed + base + flip_at(first, BLOCK) + second + END
    yield "journal_torn_header", fixed + base + first + second[:23]
    yield "journal_torn_payload", fixed + base + first + second[:BLOCK + 12]
    yield "limit_expanded_u64", fixed_archive(parts, expanded_override=("presence", 2**64 - 1)) + base + END
    yield "limit_zstd_content", fixed_archive(parts, expanded_override=("presence", 1)) + base + END
    for name, role, bad in (
        ("limit_blob_u64", "first", struct.pack("<Q", 2**64 - 1)),
        ("limit_pco_short", "first", blobs(bytes.fromhex(PCO["first"])[:9])),
        ("limit_pco_count", "first", parts["exact"][2]),
        ("limit_run_wrap", "presence", blobs(struct.pack("<2I", 0xFFFFFFFF, 4))),
        ("limit_run_overlap", "presence", blobs(struct.pack("<4I", 1, 2, 2, 2))),
    ):
        ext, codec, _ = parts[role]
        bad_parts = {**parts, role: (ext, codec, bad)}
        yield name, fixed_archive(bad_parts) + base + END

    _, _, manifest = parts["manifest"]
    info_len = struct.unpack_from("<Q", manifest)[0]
    info = json.loads(manifest[8:8 + info_len])
    info["records"][0][:2] = [2**32 - 1, 2**32 - 1]
    bad_manifest = blobs(json_bytes(info)) + manifest[8 + info_len:]
    oversized = {**parts, "manifest": ("bin.zst", "zstd", bad_manifest)}
    yield "limit_record_product", fixed_archive(oversized) + base + END


def inspection(data):
    """Exercise independent USTAR, packed SHA and, when opaque, logical recovery."""
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        members = archive.getmembers()
        payloads = {member.name: archive.extractfile(member).read() for member in members}
    assert members[0].name == "takm.json"
    assert len(payloads) == len(members)
    assert all(member.isreg() and data[member.offset + 257:member.offset + 263] == b"ustar\x00"
               for member in members)
    catalog = json.loads(payloads["takm.json"])
    assert catalog["takm"] == 2
    seal = next(member for member in members if member.name == "seal.sha256")
    assert payloads[seal.name] == hashlib.sha256(data[:seal.offset]).digest()
    assert members[members.index(seal) + 1].name == "comments.csv"
    for name, _, _, digest in catalog["parts"].values():
        assert sha(payloads[name]) == digest, name
    for member in members[members.index(seal) + 2:]:
        assert member.name.startswith("comments/")
        assert member.name.endswith(f"-{sha(payloads[member.name])}.csv")
    end = members[-1].offset_data + ((members[-1].size + BLOCK - 1) // BLOCK) * BLOCK
    assert len(data) >= end + len(END) and not any(data[end:])
    report = dict(bytes=len(data), members=list(payloads), fixed_bytes=seal.offset,
                  catalog=catalog, sha256=sha(data))
    if catalog.get("profile") == "opaque-v1":
        import zstandard

        name, _, size, _ = catalog["parts"]["recovery"]
        packed = payloads[name]
        declared = zstandard.frame_content_size(packed)
        assert declared in (size, -1, zstandard.CONTENTSIZE_UNKNOWN)
        with zstandard.ZstdDecompressor().stream_reader(io.BytesIO(packed)) as reader:
            legacy = reader.read(size + 1)
        assert len(legacy) == size
        assert hashlib.sha256(legacy[:-32]).digest() == legacy[-32:]
        offset, fixed = struct.unpack_from("<Q8xQ", legacy, 16)
        table = json.loads(legacy[offset:fixed])
        stream_hashes = [
            [row["index"], row["name"], sha(legacy[row["offset"]:row["offset"] + row["size"]])]
            for row in table["streams"]
        ]
        report.update(recovered_sha256=sha(legacy), recovered_bytes=len(legacy),
                      streams=stream_hashes, comment_sha256=sha(payloads["comments.csv"]))
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("generate", "inspect"))
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.action == "inspect":
        print(json.dumps(inspection(args.path.read_bytes()), indent=2))
        return
    args.path.mkdir(exist_ok=True)
    report = {}
    for name, data in fixtures():
        (args.path / f"{name}.takm").write_bytes(data)
        report[name] = (inspection(data) if name in ("hybrid", "opaque")
                        else dict(bytes=len(data), sha256=sha(data)))
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
