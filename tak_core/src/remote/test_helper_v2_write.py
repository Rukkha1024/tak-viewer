"""Guarded v2 write coverage using local, synthetic TAK and TAKM fixtures."""

import hashlib
import io
import json
import os
from pathlib import Path
import struct
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
import helper
from test_helper import channel, channels, compound, device_node
from test_helper_v2 import (build_compact, compact_first_points, compact_slices,
                            compact_tail_members, repair_compact_seal)


MARKER = bytes(range(16))
PLATE = bytes(range(16, 32))
OTHER = bytes(range(32, 48))
COMMENT = b"t,add,1,M,0,1,,first,1,,file,,operation=event-one\r\n"
MAXIMUM = 1 << 20


def metadata(progress):
    return (f'<properties><property name="StartFrame" value="2"/><property name="EndFrame" value="28"/>'
            f'<property name="Progress" value="{progress}"/></properties>').encode()


def marker_node():
    properties = dict(properties=[dict(name="NodeName", value="M")])
    raw = json.dumps(properties).encode("utf-16le")
    return b"\x06\x00Marker" + struct.pack("<H", len(raw) // 2) + raw + bytes(19) + MARKER + bytes(33)


def translation(change=0):
    name = "Translation".encode("utf-16le")
    head = (b"\x0f\0Vector3fChannel\x04" + struct.pack("<H", len(name) // 2)
            + name + MARKER + bytes(12) + struct.pack("<I", 5))
    return head + b"".join(struct.pack("<IIII", f, value ^ change, 0x7F812345, 0x80000000)
                           for f, value in zip((3, 4, 10, 18, 28), (1, 0x7FC12345, 0, 0x00800000, 0xff800000)))


def fixture():
    return {"Nodes.dat": marker_node() + device_node(PLATE, 2) + device_node(OTHER, 1),
            "MetaData.dat": metadata(4),
            "Channels.dat": channels([channel("AnalogChannel0", [2, 3], PLATE), translation(),
                                     channel("AnalogChannel0", [7, 99], OTHER)])}


def logical_with_gaps(streams, tails):
    raw = bytearray(64)
    rows = []
    for name, data in streams:
        raw.extend(b"\x81gap\x00")
        rows.append(dict(name=name, index=len(rows), offset=len(raw), size=len(data)))
        raw.extend(data)
    # Directory order and physical order differ, including duplicate names.
    kept = list(reversed(rows[1:]))
    kept.insert(1, rows[0])
    raw.extend(b"trailing-gap")
    offset = len(raw)
    table = json.dumps(dict(streams=kept, dropped=[], source=dict(size=5, sha256="0" * 64, name="x.tak"),
                            made_at="now", made_by="test")).encode()
    raw.extend(table)
    struct.pack_into("<8sIIQQQ", raw, 0, b"TAKM-2\r\n", 1, 0, offset, len(table), len(raw))
    raw[41] = 91
    return bytes(raw) + hashlib.sha256(raw).digest() + tails


class WriteV2Tests(unittest.TestCase):
    def setUp(self):
        directory = Path(os.environ["TAK_SSH_TEST_DIR"])
        self.temp = tempfile.TemporaryDirectory(prefix="tak_ssh_v2_", dir=directory)
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        self.source = self.directory / "테스트.tak"
        self.streams = fixture()
        self.source.write_bytes(compound(self.streams))
        self.output = self.source.with_suffix(".takm")

    def request(self, operation, path, **fields):
        return self.server.dispatch(dict(op=operation, path=str(path), max_bytes=MAXIMUM, **fields))[0]

    def version(self, path):
        return self.request("stat", path)["identity"]

    def convert(self):
        return self.request("takm_convert", self.source, takm_layout=2,
                            expected_identity=self.version(self.source))

    def upload(self, path, expected, parts):
        self.request("patch_begin", path, expected_identity=expected, part_lengths=list(map(len, parts)))
        for i, block in enumerate(parts):
            if block:
                self.request("patch_chunk", path, expected_identity=expected, part=i, offset=0, hex=block.hex())

    def append(self, event):
        identity = self.version(self.output)
        self.upload(self.output, identity, (b"", b"", event))
        return self.request("takm_append", self.output, expected_identity=identity)

    def read(self):
        with self.output.open("rb") as stream:
            archive = helper.V2Archive(helper.Reader(stream, self.output.stat().st_size))
            raw = helper.restore_v2(archive, MAXIMUM)
            tail, offset, ordinal = archive.journal(MAXIMUM)
            return raw, tail, offset, ordinal, archive.fixed_len, archive.profile

    def test_convert_and_patch_preserve_original_and_analog(self):
        before = self.source.stat()
        original = self.source.read_bytes()
        result = self.convert()
        raw, tail, _, _, fixed, profile = self.read()
        self.assertEqual(profile, "hybrid")
        self.assertEqual(fixed, result["fixed_len"])
        self.assertEqual(tail, helper.COMMENT_HEADER)
        _, _, _, _, rows, _ = helper.v2_legacy(raw, MAXIMUM)
        self.assertEqual({row["name"]: raw[row["offset"]:row["offset"] + row["size"]] for row in rows}, self.streams)
        with tarfile.open(self.output, "r:") as tar:
            self.assertEqual(tar.getnames(), ["takm.json", *(name for name, _ in helper.V2_PARTS.values()),
                                             "seal.sha256", "comments.csv"])
        identity = self.version(self.output)
        self.upload(self.output, identity, (self.streams["Nodes.dat"], channels([translation(1)]), COMMENT))
        self.request("takm_save_patch", self.output, expected_identity=identity)
        after, tail, _, _, _, _ = self.read()
        _, _, _, _, rows, _ = helper.v2_legacy(after, MAXIMUM)
        found = {r["name"]: after[r["offset"]:r["offset"] + r["size"]] for r in rows}
        self.assertEqual(found["Nodes.dat"], self.streams["Nodes.dat"])
        self.assertEqual(found["MetaData.dat"], metadata(4))
        self.assertEqual(found["Channels.dat"], channels([channel("AnalogChannel0", [2, 3], PLATE),
                                                         translation(1), channel("AnalogChannel0", [7, 99], OTHER)]))
        self.assertEqual(tail, helper.COMMENT_HEADER + COMMENT)
        self.assertEqual(self.source.read_bytes(), original)
        self.assertEqual((self.source.stat().st_size, self.source.stat().st_mtime_ns),
                         (before.st_size, before.st_mtime_ns))

    def batch_fixture(self, layout):
        self.source = self.directory / f"batch{layout}.tak"
        self.source.write_bytes(compound(self.streams))
        self.output = self.source.with_suffix(".takm")
        self.request("takm_convert", self.source, takm_layout=layout,
                     expected_identity=self.version(self.source))

    def test_comment_append_keeps_open_writer_on_same_file(self):
        second = COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        for layout in (1, 2):
            with self.subTest(layout=layout):
                self.batch_fixture(layout)
                with self.output.open("r+b") as held:
                    self.assertTrue(self.append(COMMENT)["verified"])
                    self.assertTrue(os.path.samestat(os.fstat(held.fileno()), self.output.stat()))
                    held.seek(0)
                    self.assertEqual(held.read(), self.output.read_bytes())
                    if layout == 2:
                        _, _, offset, ordinal, _, _ = self.read()
                        held.seek(offset)
                        name = f"comments/{ordinal:016d}-{hashlib.sha256(second).hexdigest()}.csv"
                        helper.v2_write_member(held, name, second)
                        held.write(bytes(1024))
                    else:
                        held.seek(0, os.SEEK_END)
                        held.write(second)
                    held.flush()
                    os.fsync(held.fileno())
                tail = self.read()[1] if layout == 2 else self.output.read_bytes()
                self.assertTrue(tail.endswith(COMMENT + second))

    def test_comment_append_never_needs_delete_sharing(self):
        for layout in (1, 2):
            with self.subTest(layout=layout):
                self.batch_fixture(layout)
                with self.output.open("rb") as reader, patch.object(
                    os, "replace", side_effect=PermissionError("no delete sharing")
                ), patch.object(tempfile, "mkstemp", side_effect=AssertionError("unexpected staging")):
                    self.assertTrue(self.append(COMMENT)["verified"])
                    self.assertEqual(reader.read(), self.output.read_bytes())

    def test_interrupted_in_place_flush_preserves_batch_and_retry(self):
        events = COMMENT + COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        for layout in (1, 2):
            with self.subTest(layout=layout):
                self.batch_fixture(layout)
                with patch.object(os, "fsync", side_effect=BrokenPipeError("lost reply")):
                    with self.assertRaisesRegex(BrokenPipeError, "lost reply"):
                        self.append(events)
                written = self.output.read_bytes()
                tail = self.read()[1] if layout == 2 else written
                self.assertTrue(tail.endswith(events))
                self.append(events)
                self.assertEqual(written, self.output.read_bytes())

    def test_input_refused_before_lock_or_upload(self):
        self.convert()
        protected = self.directory / "Input" / "nested"
        protected.mkdir(parents=True)
        for src in (self.source, self.output):
            path = protected / src.name
            before = src.read_bytes()
            path.write_bytes(before)
            for op in ("patch_begin", "takm_convert", "takm_save_patch", "takm_append"):
                with self.assertRaisesRegex(helper.Failure, "under input/"):
                    self.request(op, path, expected_identity=self.version(path), part_lengths=[0, 0, 0])
                self.assertEqual(path.read_bytes(), before)
                self.assertFalse(list(protected.glob("*.tak-viewer-lock")))
                self.assertFalse(list(protected.glob("*.part")))

    def test_v2_journal_repair_and_retry_keep_fixed_body(self):
        self.convert()
        self.append(COMMENT)
        _, tail, at, ordinal, fixed, _ = self.read()
        self.assertEqual(ordinal, 2)
        previous = self.output.read_bytes()
        second = COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        name = "comments/0000000000000002-" + hashlib.sha256(second).hexdigest() + ".csv"
        self.output.write_bytes(previous[:at] + helper.v2_tar_header(name, len(second)) + second[:20])
        self.assertEqual(self.read()[1], tail)
        self.assertEqual(self.append(second)["fixed_len"], fixed)
        self.assertEqual(self.read()[1], tail + second)
        repaired = self.output.read_bytes()
        self.assertEqual(repaired[:at], previous[:at])
        self.append(second)
        self.assertEqual(self.output.read_bytes(), repaired)

    def test_append_refuses_fixed_or_earlier_journal_damage(self):
        self.convert()
        _, _, first, _, fixed, _ = self.read()
        self.append(COMMENT)
        second = COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        self.append(second)
        raw = self.output.read_bytes()
        for at in (first + 512, fixed - 1):
            with self.subTest(offset=at):
                damaged = raw[:at] + bytes([raw[at] ^ 1]) + raw[at + 1:]
                self.output.write_bytes(damaged)
                with self.assertRaises((ValueError, helper.Failure)):
                    self.append(second)
                self.assertEqual(self.output.read_bytes(), damaged)

    def test_append_checks_packed_sha_before_opening_for_write(self):
        self.convert()
        healthy = self.output.read_bytes()
        _, _, append_at, _, _, _ = self.read()
        with tarfile.open(self.output, "r:") as tar:
            preview = tar.getmember("preview.pco.parts")
            seal = tar.getmember("seal.sha256")
        damaged = bytearray(healthy)
        damaged[preview.offset_data + 5] ^= 0x40
        damaged[seal.offset_data:seal.offset_data + 32] = hashlib.sha256(damaged[:seal.offset]).digest()
        self.output.write_bytes(damaged)
        with patch("builtins.open", wraps=open) as access:
            with self.assertRaisesRegex(helper.Failure, r"packed SHA-256 mismatch \(preview\.pco\.parts\)") as failure:
                self.append(COMMENT)
        self.assertEqual(failure.exception.code, "invalid_file")
        self.assertTrue(all(call.args[1] == "rb" for call in access.call_args_list))
        self.assertEqual(self.output.read_bytes(), damaged)

        self.output.write_bytes(healthy)
        self.append(COMMENT)
        appended = self.output.read_bytes()
        self.assertEqual(appended[:append_at], healthy[:append_at])
        self.assertTrue(appended.endswith(bytes(1024)))
        self.assertEqual(self.read()[1], helper.COMMENT_HEADER + COMMENT)
        self.append(COMMENT)
        self.assertEqual(self.output.read_bytes(), appended)

    def test_progress_preserves_duplicate_streams_gaps_and_comments(self):
        streams = [("Nodes.dat", b"an older duplicate"), *self.streams.items(), ("Opaque", b"\xff\xc3")]
        legacy = logical_with_gaps(streams, helper.COMMENT_HEADER + COMMENT)
        with self.output.open("w+b") as output:
            helper.write_v2(legacy, output, MAXIMUM)
        raw, tail, _, _, _, profile = self.read()
        self.assertEqual(profile, "hybrid")
        self.assertEqual(raw + tail, legacy)
        identity = self.version(self.output)
        result, _ = self.server.dispatch(dict(op="progress_batch", paths=[str(self.output)]))
        self.assertEqual(result["rows"][0]["value"], 4)
        with patch.object(helper, "write_v2", side_effect=OSError("write failure fixture")):
            before = self.output.read_bytes()
            with self.assertRaisesRegex(OSError, "write failure fixture"):
                self.request("takm_progress", self.output, expected_identity=identity, before=4, after=18)
            self.assertEqual(self.output.read_bytes(), before)
        self.request("takm_progress", self.output, expected_identity=identity, before=4, after=18)
        changed, after_tail, _, _, _, _ = self.read()
        _, _, _, _, rows, order = helper.v2_legacy(changed, MAXIMUM)
        self.assertEqual(after_tail, tail)
        self.assertEqual(changed[:16], raw[:16])
        self.assertEqual(changed[40:64], raw[40:64])
        got = [(rows[i]["name"], changed[rows[i]["offset"]:rows[i]["offset"] + rows[i]["size"]]) for i in order]
        want = [(name, metadata(18) if name == "MetaData.dat" else content) for name, content in streams]
        self.assertEqual(got, want)
        self.assertEqual(changed.count(b"\x81gap\x00"), len(streams))
        ids = self.request("comment_ids", self.output, expected_identity=self.version(self.output))
        self.assertEqual(ids["next_comment_id"], 2)

    def test_opaque_roundtrip_survives_unsupported_channel_bytes(self):
        self.streams["Channels.dat"] = b"unknown-channel-version"
        self.source.write_bytes(compound(self.streams))
        self.convert()
        raw, _, _, _, _, profile = self.read()
        self.assertEqual(profile, "opaque-v1")
        _, _, _, _, rows, _ = helper.v2_legacy(raw, MAXIMUM)
        self.assertEqual({row["name"]: raw[row["offset"]:row["offset"] + row["size"]] for row in rows}, self.streams)

    def test_codecs_missing_never_publish_a_partial_v2(self):
        with patch.object(helper, "v2_numeric", side_effect=helper.Failure("codec_unavailable", "test dependency")):
            with self.assertRaisesRegex(helper.Failure, "test dependency"):
                self.convert()
        self.assertFalse(self.output.exists())
        self.assertEqual(list(self.directory.glob("*.part")), [])


class CompactWriteV2Tests(unittest.TestCase):
    def setUp(self):
        directory = Path(os.environ["TAK_SSH_TEST_DIR"])
        self.temp = tempfile.TemporaryDirectory(prefix="tak_ssh_compact_", dir=directory)
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        self.base = helper.COMMENT_HEADER
        self.enterContext(patch.object(helper, "v2_zstd", side_effect=AssertionError("zstandard must not be imported")))
        self.enterContext(patch.object(helper, "v2_numeric", side_effect=AssertionError("numpy/pcodec must not be imported")))

    def source(self, name="compact.takm", slices=None, appends=(), **kwargs):
        path = self.directory / name
        path.write_bytes(build_compact(slices if slices is not None else compact_slices(2),
                                       base=self.base, appends=appends, **kwargs))
        return path

    @staticmethod
    def legacy_v1():
        streams = [("Nodes.dat", b"nodes"), ("MetaData.dat", b"meta"),
                   ("Channels.dat", helper.CHANNELS_HEADER + bytes(4))]
        raw = bytearray(64)
        rows = []
        for index, (name, data) in enumerate(streams):
            rows.append(dict(name=name, index=index, offset=len(raw), size=len(data)))
            raw.extend(data)
        table = json.dumps(dict(format="takm", layout=1, made_by="test", made_at="now",
                                source=dict(name="x.tak", size=1, sha256="0" * 64),
                                streams=rows, dropped=[]), separators=(",", ":")).encode()
        table_at = len(raw)
        raw.extend(table)
        fixed = len(raw)
        struct.pack_into("<8sIIQQQ", raw, 0, b"TAKM-2\r\n", 1, 0, table_at, len(table), fixed)
        raw.extend(hashlib.sha256(raw).digest())
        raw.extend(helper.COMMENT_HEADER)
        return bytes(raw)

    @staticmethod
    def hybrid_v2():
        parts = {kind: kind.encode() * 23 for kind in helper.V2_PARTS}
        catalog = json.dumps({"takm": 2, "parts": {
            kind: [name, codec, 64 if codec != "pco" else 0,
                   hashlib.sha256(parts[kind]).hexdigest()]
            for kind, (name, codec) in helper.V2_PARTS.items()
        }}).encode()
        output = io.BytesIO()
        digest = hashlib.sha256()
        helper.v2_write_member(output, "takm.json", catalog, digest)
        for kind, (name, _) in helper.V2_PARTS.items():
            helper.v2_write_member(output, name, parts[kind], digest)
        helper.v2_write_member(output, "seal.sha256", digest.digest())
        helper.v2_write_member(output, "comments.csv", helper.COMMENT_HEADER)
        output.write(bytes(1024))
        return output.getvalue()

    def identity(self, path):
        with open(path, "rb") as file:
            return helper.identity(file, str(path))

    def request(self, operation, path, **fields):
        return self.server.dispatch(dict(op=operation, path=str(path), max_bytes=MAXIMUM,
                                         archive_ranges=3, **fields))[0]

    def begin(self, path, expected, changed, events=b"", destination=None, digests=None,
              lengths=None, max_bytes=MAXIMUM, archive_ranges=3):
        parts = []
        for key, data, codec, expanded in changed:
            parts.append([key, (lengths or {}).get(key, len(data)), codec, expanded,
                          (digests or {}).get(key, hashlib.sha256(data).hexdigest())])
        request = {"op": "compact_begin", "archive_ranges": archive_ranges, "path": str(path),
                   "expected_identity": expected, "max_bytes": max_bytes, "parts": parts,
                   "events_length": len(events)}
        if destination is not None:
            request["destination"] = str(destination)
        return self.server.dispatch(request)

    def upload(self, path, expected, changed, events=b"", destination=None, digests=None,
               max_bytes=MAXIMUM):
        self.begin(path, expected, changed, events, destination, digests, max_bytes=max_bytes)
        payload = [data for _, data, _, _ in changed] + ([events] if events else [])
        for part, data in enumerate(payload):
            for offset in range(0, len(data), 131072):
                chunk = data[offset:offset + 131072]
                self.server.dispatch({"op": "compact_chunk", "archive_ranges": 3,
                                      "path": str(path), "expected_identity": expected,
                                      "max_bytes": max_bytes, "part": part,
                                      "offset": offset, "hex": chunk.hex()})

    def save(self, path, expected, destination=None, verify_published=None, max_bytes=MAXIMUM):
        request = {"op": "compact_save", "archive_ranges": 3, "path": str(path),
                   "expected_identity": expected, "max_bytes": max_bytes}
        if destination is not None:
            request["destination"] = str(destination)
        if verify_published is not None:
            request["verify_published"] = verify_published
        return self.server.dispatch(request)[0]

    def append(self, path, event):
        ident = self.identity(path)
        self.server.dispatch({"op": "patch_begin", "path": str(path), "expected_identity": ident,
                              "max_bytes": MAXIMUM, "part_lengths": [0, 0, len(event)]})
        self.server.dispatch({"op": "patch_chunk", "path": str(path), "expected_identity": ident,
                              "max_bytes": MAXIMUM, "part": 2, "offset": 0, "hex": event.hex()})
        return self.server.dispatch({"op": "takm_append", "path": str(path),
                                     "expected_identity": ident, "max_bytes": MAXIMUM})[0]

    def read(self, path):
        raw = path.read_bytes()
        archive = helper.V2Archive(helper.Reader(io.BytesIO(raw), len(raw)))
        slices = {key: archive.read_part(key, MAXIMUM) for key in helper.V2_COMPACT_KEYS}
        csv, append_at, ordinal = archive.journal(MAXIMUM)
        archive.verify_fixed(verify_packed=True)
        return dict(archive=archive, raw=raw, slices=slices, csv=csv, append_at=append_at,
                    ordinal=ordinal, tail=raw[archive.comments_at:], fixed_len=archive.fixed_len,
                    base_size=archive.base_size, catalog=archive.catalog)

    def test_compact_parts_returns_requested_slices_and_refuses_bad_input(self):
        path = self.source(appends=(COMMENT,))
        old = self.read(path)
        ident = self.identity(path)
        kinds = ["first_points", "plates", "analog", "manifest"]
        header, blocks = self.server.dispatch({
            "op": "compact_parts", "archive_ranges": 3, "path": str(path),
            "expected_identity": ident, "max_bytes": MAXIMUM, "kinds": kinds})
        self.assertEqual(header["compact"], True)
        self.assertEqual(header["ok"], True)
        self.assertEqual(header["identity"], ident)
        self.assertEqual(header["file_size"], len(old["raw"]))
        self.assertEqual(header["fixed_len"], old["fixed_len"])
        self.assertEqual(header["lengths"],
                         [len(old["catalog"])] + [len(old["slices"][key]) for key in kinds])
        self.assertEqual(blocks, [old["catalog"], *(old["slices"][key] for key in kinds)])
        with self.assertRaises(helper.Failure) as failure:
            self.server.dispatch({"op": "compact_parts", "archive_ranges": 2, "path": str(path),
                                  "expected_identity": ident, "max_bytes": MAXIMUM, "kinds": []})
        self.assertEqual((failure.exception.code, str(failure.exception)),
                         ("unsupported_format", helper.V2_COMPACT_OLD_CLIENT))
        with self.assertRaisesRegex(helper.Failure, "archive ranges"):
            self.server.dispatch({"op": "compact_parts", "path": str(path),
                                  "expected_identity": ident, "max_bytes": MAXIMUM, "kinds": []})
        for bad in (["nope"], ["plates", "plates"], "plates"):
            with self.subTest(kinds=bad), self.assertRaisesRegex(helper.Failure, "part keys"):
                self.server.dispatch({"op": "compact_parts", "archive_ranges": 3,
                                      "path": str(path), "expected_identity": ident,
                                      "max_bytes": MAXIMUM, "kinds": bad})
        with self.assertRaisesRegex(helper.Failure, "exceeds max_bytes"):
            self.server.dispatch({"op": "compact_parts", "archive_ranges": 3, "path": str(path),
                                  "expected_identity": ident,
                                  "max_bytes": len(old["catalog"]) + len(old["slices"]["plates"]) - 1,
                                  "kinds": ["plates"]})
        other = list(ident)
        other[2] += 1
        with self.assertRaisesRegex(helper.Failure, "Source changed"):
            self.server.dispatch({"op": "compact_parts", "archive_ranges": 3, "path": str(path),
                                  "expected_identity": other, "max_bytes": MAXIMUM, "kinds": []})
        offset, _ = old["archive"].ranges["preview"]
        damaged = bytearray(old["raw"])
        damaged[offset + 1] ^= 1
        path.write_bytes(repair_compact_seal(damaged))
        damaged_ident = self.identity(path)
        with self.assertRaisesRegex(helper.Failure, r"packed SHA-256 mismatch \(preview\)"):
            self.server.dispatch({"op": "compact_parts", "archive_ranges": 3, "path": str(path),
                                  "expected_identity": damaged_ident, "max_bytes": MAXIMUM,
                                  "kinds": []})
        tak = self.directory / "plain.tak"
        tak.write_bytes(compound(fixture()))
        with self.assertRaisesRegex(helper.Failure, "compact TAKM"):
            self.server.dispatch({"op": "compact_parts", "archive_ranges": 3, "path": str(tak),
                                  "expected_identity": self.identity(tak), "max_bytes": MAXIMUM,
                                  "kinds": []})

    def test_compact_save_marker_rewrites_changed_slices_and_preserves_tail(self):
        path = self.source(appends=(COMMENT,))
        old = self.read(path)
        ident = self.identity(path)
        changed = [
            ("manifest", b"manifest-v2" * 20, "zstd", 777),
            ("presence", b"presence-v2" * 11, "zstd", 888),
            ("first", b"first-v2" * 9, "pco", 0),
            ("preview", b"preview-v2" * 7, "axis", 0),
            ("exact", b"exact-v2" * 13, "g3", 0),
            ("recovery", b"recovery-v2" * 17, "zstd", 999),
            ("first_points", compact_first_points(2, b"\x11" * 32, b"\x33" * 32), "fp2", 0),
        ]
        with patch.object(helper, "v2_zstd", side_effect=AssertionError("zstd")), \
                patch.object(helper, "v2_numeric", side_effect=AssertionError("numeric")):
            self.upload(path, ident, changed)
            header = self.save(path, ident, verify_published=True)
        self.assertEqual(header["verified"], True)
        self.assertEqual(header["compact"], True)
        self.assertEqual(header["existing"], False)
        self.assertEqual(header["path"], str(path))
        self.assertEqual(header["source_bytes"], ident[2])
        new = self.read(path)
        self.assertEqual(new["fixed_len"], header["fixed_len"])
        self.assertEqual(new["archive"].origin, 2)
        self.assertEqual(new["archive"].first_points_origin, 2)
        for key, data, _, _ in changed:
            self.assertEqual(new["slices"][key], data)
        for key in ("plates", "analog"):
            self.assertEqual(new["slices"][key], old["slices"][key])
        self.assertEqual(new["slices"]["first_points"][10], 2)
        self.assertEqual(new["slices"]["first_points"][72:104], b"\x11" * 32)
        self.assertEqual(new["slices"]["first_points"][104:136], b"\x33" * 32)
        self.assertEqual(new["tail"], old["tail"])
        self.assertEqual(new["csv"], old["csv"])
        self.assertEqual(new["base_size"], old["base_size"])
        self.assertEqual(self.identity(path), header["identity"])
        self.assertEqual(list(self.directory.glob("*.part")), [])

    def test_compact_save_progress_only_manifest_recovery_and_ordinary_refusal(self):
        path = self.source(appends=(COMMENT,))
        old = self.read(path)
        ident = self.identity(path)
        changed = [("manifest", b"progress-manifest" * 9, "zstd", 512),
                   ("recovery", b"progress-recovery" * 8, "zstd", 640)]
        with patch.object(helper, "v2_zstd", side_effect=AssertionError("zstd")), \
                patch.object(helper, "v2_numeric", side_effect=AssertionError("numeric")):
            self.upload(path, ident, changed)
            header = self.save(path, ident)
            self.server.close()
            self.server = helper.Server()
            self.addCleanup(self.server.close)
            result, _ = self.server.dispatch({"op": "progress_batch", "paths": [str(path)]})
        self.assertEqual(result["rows"], [dict(value=None, identity=header["identity"], compact=True)])
        new = self.read(path)
        self.assertEqual(new["fixed_len"], header["fixed_len"])
        for key, data, _, _ in changed:
            self.assertEqual(new["slices"][key], data)
        for key in ("presence", "first", "preview", "exact", "plates", "analog", "first_points"):
            self.assertEqual(new["slices"][key], old["slices"][key])
        self.assertEqual(new["tail"], old["tail"])
        self.assertEqual(new["csv"], old["csv"])
        self.assertEqual(new["base_size"], old["base_size"])
        before = path.read_bytes()
        with self.assertRaises(helper.Failure) as failure:
            self.server.dispatch({"op": "takm_progress", "path": str(path),
                                  "expected_identity": header["identity"], "before": None,
                                  "after": 7, "max_bytes": MAXIMUM})
        self.assertEqual(failure.exception.code, "invalid_request")
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(list(self.directory.glob("*.part")), [])

    def test_compact_save_events_collapse_save_as_and_existing_destination(self):
        path = self.source(appends=(COMMENT,))
        old = self.read(path)
        ident = self.identity(path)
        second = COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        changed = [("manifest", b"events-manifest" * 7, "zstd", 300)]
        self.upload(path, ident, changed, events=second)
        header = self.save(path, ident)
        new = self.read(path)
        self.assertEqual(new["fixed_len"], header["fixed_len"])
        self.assertEqual(new["slices"]["manifest"], changed[0][1])
        self.assertEqual(new["csv"], helper.COMMENT_HEADER + COMMENT + second)
        self.assertEqual(new["base_size"], len(helper.COMMENT_HEADER + COMMENT + second))
        self.assertEqual(new["tail"], compact_tail_members(new["csv"]))
        with tarfile.open(path, "r:") as tar:
            self.assertEqual(tar.getnames(), ["takm.json", "compact.bin", "seal.sha256", "comments.csv"])
        source2 = self.source("source2.takm")
        old2 = self.read(source2)
        ident2 = self.identity(source2)
        copy = self.directory / "copy.takm"
        changed2 = [("manifest", b"copy-manifest" * 5, "zstd", 260)]
        self.upload(source2, ident2, changed2, events=COMMENT, destination=copy)
        result = self.save(source2, ident2, destination=copy)
        self.assertEqual(result["path"], str(copy))
        self.assertEqual(result["existing"], False)
        self.assertEqual(result["compact"], True)
        self.assertEqual(source2.read_bytes(), old2["raw"])
        copied = self.read(copy)
        self.assertEqual(copied["slices"]["manifest"], changed2[0][1])
        self.assertEqual(copied["slices"]["plates"], old2["slices"]["plates"])
        self.assertEqual(copied["csv"], helper.COMMENT_HEADER + COMMENT)
        destination = self.directory / "existing.takm"
        existing_bytes = build_compact(compact_slices(2), appends=())
        destination.write_bytes(existing_bytes)
        existing_ident = self.identity(destination)
        source3 = self.source("source3.takm")
        source3_before = source3.read_bytes()
        ident3 = self.identity(source3)
        changed3 = [("manifest", b"ignored" * 8, "zstd", 100)]
        self.upload(source3, ident3, changed3, destination=destination)
        result = self.save(source3, ident3, destination=destination)
        self.assertEqual(result["existing"], True)
        self.assertEqual(result["identity"], existing_ident)
        self.assertEqual(result["path"], str(destination))
        self.assertEqual(result["compact"], True)
        self.assertEqual(destination.read_bytes(), existing_bytes)
        self.assertEqual(source3.read_bytes(), source3_before)
        bad = self.directory / "bad.takm"
        bad.write_bytes(b"not a takm")
        source4 = self.source("source4.takm")
        ident4 = self.identity(source4)
        self.upload(source4, ident4, [], destination=bad)
        with self.assertRaises(helper.Failure):
            self.save(source4, ident4, destination=bad)
        self.assertEqual(bad.read_bytes(), b"not a takm")
        legacy = self.directory / "legacy.takm"
        legacy.write_bytes(self.legacy_v1())
        legacy_ident = self.identity(legacy)
        legacy_bytes = legacy.read_bytes()
        source5 = self.source("source5.takm")
        ident5 = self.identity(source5)
        self.upload(source5, ident5, [], destination=legacy)
        result = self.save(source5, ident5, destination=legacy)
        self.assertEqual(result["existing"], True)
        self.assertEqual(result["compact"], False)
        self.assertEqual(result["identity"], legacy_ident)
        self.assertEqual(legacy.read_bytes(), legacy_bytes)
        hybrid = self.directory / "hybrid.takm"
        hybrid.write_bytes(self.hybrid_v2())
        hybrid_ident = self.identity(hybrid)
        hybrid_bytes = hybrid.read_bytes()
        source6 = self.source("source6.takm")
        ident6 = self.identity(source6)
        self.upload(source6, ident6, [], destination=hybrid)
        result = self.save(source6, ident6, destination=hybrid)
        self.assertEqual(result["existing"], True)
        self.assertEqual(result["compact"], False)
        self.assertEqual(result["identity"], hybrid_ident)
        self.assertEqual(hybrid.read_bytes(), hybrid_bytes)
        outside = self.directory.parent / "outside.takm"
        with self.assertRaisesRegex(helper.Failure, "outside source folder"):
            self.begin(source2, ident2, [], destination=outside)
        with self.assertRaisesRegex(helper.Failure, "Destination must be a TAKM"):
            self.begin(source2, ident2, [], destination=self.directory / "copy.tak")
        self.assertEqual(list(self.directory.glob("*.part")), [])

    def test_compact_save_rejects_bad_digest_first_points_and_conflicts(self):
        path = self.source()
        ident = self.identity(path)
        before = path.read_bytes()
        changed = [("manifest", b"bad-digest" * 9, "zstd", 200)]
        self.upload(path, ident, changed, digests={"manifest": "0" * 64})
        with self.assertRaisesRegex(helper.Failure, r"packed SHA-256 mismatch \(manifest\)"):
            self.save(path, ident)
        self.assertEqual(path.read_bytes(), before)
        self.upload(path, ident, [("first_points", compact_first_points(1, b"\x11" * 32, b"\x22" * 32), "fp2", 0)])
        with self.assertRaises(helper.Failure) as failure:
            self.save(path, ident)
        self.assertEqual((failure.exception.code, str(failure.exception)),
                         ("invalid_file", helper.FIRST_POINTS_ERROR))
        self.assertEqual(path.read_bytes(), before)
        self.upload(path, ident, [("first_points", compact_first_points(2, b"\x44" * 32, b"\x22" * 32), "fp2", 0)])
        with self.assertRaisesRegex(helper.Failure, helper.FIRST_POINTS_ERROR):
            self.save(path, ident)
        self.assertEqual(path.read_bytes(), before)
        self.upload(path, ident, [("first_points", b"short", "fp2", 0)])
        with self.assertRaisesRegex(helper.Failure, helper.FIRST_POINTS_ERROR):
            self.save(path, ident)
        bad_slices = compact_slices(2)
        bad_slices["first_points"] = compact_first_points(1, b"\x11" * 32, b"\x22" * 32)
        bad_path = self.source("bad_origin.takm", slices=bad_slices)
        bad_ident = self.identity(bad_path)
        bad_before = bad_path.read_bytes()
        self.upload(bad_path, bad_ident, [("manifest", b"x" * 16, "zstd", 32)])
        with self.assertRaisesRegex(helper.Failure, helper.FIRST_POINTS_ERROR):
            self.save(bad_path, bad_ident)
        self.assertEqual(bad_path.read_bytes(), bad_before)
        ident = self.identity(path)
        self.upload(path, ident, [("manifest", b"conflict" * 8, "zstd", 200)])
        current = path.stat()
        os.utime(path, ns=(current.st_atime_ns, current.st_mtime_ns + 1_000_000_000))
        with self.assertRaisesRegex(helper.Failure, "Source changed"):
            self.save(path, ident)
        self.assertEqual(path.read_bytes(), before)
        ident = self.identity(path)
        self.begin(path, ident, [("manifest", b"incomplete" * 8, "zstd", 200)])
        with self.assertRaisesRegex(helper.Failure, "incomplete compact patch"):
            self.save(path, ident)
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(list(self.directory.glob("*.part")), [])

    def test_compact_save_failures_clean_up_and_keep_source(self):
        path = self.source()
        old = self.read(path)
        def prepare():
            ident = self.identity(path)
            self.upload(path, ident, [("manifest", b"failure" * 8, "zstd", 200)])
            return ident
        ident = prepare()
        with patch.object(helper.os, "fsync", side_effect=OSError("disk full")):
            with self.assertRaisesRegex(OSError, "disk full"):
                self.save(path, ident)
        self.assertEqual(path.read_bytes(), old["raw"])
        self.assertEqual(list(self.directory.glob("*.part")), [])
        ident = prepare()
        with patch.object(helper.os, "replace", side_effect=PermissionError("no delete sharing")):
            with self.assertRaises(PermissionError):
                self.save(path, ident)
        self.assertEqual(path.read_bytes(), old["raw"])
        self.assertEqual(list(self.directory.glob("*.part")), [])
        ident = prepare()
        original_member = helper.v2_write_member
        calls = []
        def broken_member(output, name, data, digest=None):
            calls.append(name)
            if len(calls) == 2:
                raise OSError("member write failed")
            return original_member(output, name, data, digest)
        with patch.object(helper, "v2_write_member", side_effect=broken_member):
            with self.assertRaisesRegex(OSError, "member write failed"):
                self.save(path, ident)
        self.assertEqual(calls, ["takm.json", "seal.sha256"])
        self.assertEqual(path.read_bytes(), old["raw"])
        self.assertEqual(list(self.directory.glob("*.part")), [])
        ident = prepare()
        with patch.object(helper, "check_marker_target",
                          side_effect=helper.Failure("source_changed", "changed")):
            with self.assertRaisesRegex(helper.Failure, "changed"):
                self.save(path, ident, verify_published=True)
        self.assertEqual(path.read_bytes(), old["raw"])
        self.assertEqual(list(self.directory.glob("*.part")), [])
        copy = self.directory / "copy.takm"
        ident = self.identity(path)
        self.upload(path, ident, [("manifest", b"copy-fail" * 8, "zstd", 200)], destination=copy)
        with patch.object(helper, "publish_conversion", side_effect=OSError("rename failed")):
            with self.assertRaisesRegex(OSError, "rename failed"):
                self.save(path, ident, destination=copy)
        self.assertFalse(copy.exists())
        self.assertEqual(path.read_bytes(), old["raw"])
        self.assertEqual(list(self.directory.glob("*.part")), [])
        if os.name != "nt":
            readonly = self.source("readonly.takm")
            readonly_before = readonly.read_bytes()
            mode = readonly.stat().st_mode & 0o777
            os.chmod(readonly, 0o444)
            try:
                readonly_ident = self.identity(readonly)
                self.upload(readonly, readonly_ident, [("manifest", b"readonly" * 8, "zstd", 200)])
                with self.assertRaisesRegex(helper.Failure, "read-only"):
                    self.save(readonly, readonly_ident, verify_published=True)
                self.assertEqual(readonly.read_bytes(), readonly_before)
            finally:
                os.chmod(readonly, mode)
        ident = prepare()
        header = self.save(path, ident)
        self.assertEqual(header["verified"], True)
        self.assertNotEqual(path.read_bytes(), old["raw"])

    def test_compact_save_marker_fingerprint_mismatch_reports_unknown(self):
        path = self.source()
        ident = self.identity(path)
        self.upload(path, ident, [("manifest", b"fingerprint" * 8, "zstd", 200)])
        real = helper.marker_fingerprint
        calls = []
        def changing(file):
            value = real(file)
            calls.append(value)
            return value if len(calls) == 1 else (value[0], bytes(32))
        with patch.object(helper, "marker_fingerprint", side_effect=changing):
            with self.assertRaises(helper.Failure) as failure:
                self.save(path, ident, verify_published=True)
        self.assertEqual(failure.exception.code, "save_unknown")
        self.assertEqual(len(calls), 2)

    def test_compact_append_and_journal_repair(self):
        path = self.source()
        old = self.read(path)
        ident = self.identity(path)
        self.assertEqual(self.request("comment_ids", path, expected_identity=ident)["next_comment_id"], 1)
        result = self.append(path, COMMENT)
        self.assertEqual(result["fixed_len"], old["fixed_len"])
        self.assertEqual(result["verified"], True)
        after = self.read(path)
        self.assertEqual(after["fixed_len"], old["fixed_len"])
        self.assertEqual(after["csv"], helper.COMMENT_HEADER + COMMENT)
        self.assertEqual(after["ordinal"], 2)
        self.assertEqual(after["slices"], old["slices"])
        self.assertEqual(after["raw"][:after["fixed_len"]], old["raw"][:old["fixed_len"]])
        self.assertEqual(self.request("comment_ids", path,
                                      expected_identity=self.identity(path))["next_comment_id"], 2)
        appended = path.read_bytes()
        self.assertEqual(self.append(path, COMMENT)["fixed_len"], old["fixed_len"])
        self.assertEqual(path.read_bytes(), appended)
        second = COMMENT.replace(b"add,1", b"add,2").replace(b"event-one", b"event-two")
        at = after["append_at"]
        torn = appended[:at] + helper.v2_tar_header(
            f"comments/0000000000000002-{hashlib.sha256(second).hexdigest()}.csv", len(second)) + second[:20]
        path.write_bytes(torn)
        self.assertEqual(self.read(path)["csv"], helper.COMMENT_HEADER + COMMENT)
        self.append(path, second)
        repaired = path.read_bytes()
        self.assertEqual(repaired[:at], appended[:at])
        self.assertEqual(self.read(path)["csv"], helper.COMMENT_HEADER + COMMENT + second)
        self.append(path, second)
        self.assertEqual(path.read_bytes(), repaired)
        healthy = path.read_bytes()
        archive = helper.V2Archive(helper.Reader(io.BytesIO(healthy), len(healthy)))
        offset, _ = archive.ranges["preview"]
        damaged = bytearray(healthy)
        damaged[offset + 5] ^= 0x40
        path.write_bytes(repair_compact_seal(damaged))
        with patch("builtins.open", wraps=open) as access:
            with self.assertRaisesRegex(helper.Failure, r"packed SHA-256 mismatch \(preview\)"):
                self.append(path, COMMENT)
        self.assertTrue(all(call.args[1] == "rb" for call in access.call_args_list))
        self.assertEqual(path.read_bytes(), bytes(repair_compact_seal(damaged)))

    def test_compact_begin_chunk_validation_and_path_rules(self):
        path = self.source()
        ident = self.identity(path)
        before = path.read_bytes()
        bad_requests = [
            {"parts": [["manifest", 1, "zstd", 2, "0" * 64], ["manifest", 1, "zstd", 2, "0" * 64]]},
            {"parts": [["unknown", 1, "zstd", 2, "0" * 64]]},
            {"parts": [["preview", 1, "zstd", 2, "0" * 64]]},
            {"parts": [["first", 1, "pco", 5, "0" * 64]]},
            {"parts": [["manifest", 1, "zstd", 2, "bad"]]},
            {"parts": [["manifest", 1, "zstd", 2, "0" * 64]], "events_length": -1},
            {"parts": [["manifest", MAXIMUM + 1, "zstd", 2, "0" * 64]]},
            {"parts": "not a list"},
        ]
        for extra in bad_requests:
            request = {"op": "compact_begin", "archive_ranges": 3, "path": str(path),
                       "expected_identity": ident, "max_bytes": MAXIMUM, "parts": [],
                       "events_length": 0}
            request.update(extra)
            with self.subTest(extra=extra), self.assertRaisesRegex(helper.Failure, "compact"):
                self.server.dispatch(request)
        with self.assertRaises(helper.Failure) as failure:
            self.begin(path, ident, [], archive_ranges=2)
        self.assertEqual((failure.exception.code, str(failure.exception)),
                         ("unsupported_format", helper.V2_COMPACT_OLD_CLIENT))
        with self.assertRaisesRegex(helper.Failure, "No matching"):
            self.server.dispatch({"op": "compact_chunk", "path": str(path),
                                  "archive_ranges": 3, "expected_identity": ident, "max_bytes": MAXIMUM,
                                  "part": 0, "offset": 0, "hex": ""})
        self.begin(path, ident, [("manifest", b"12345678", "zstd", 16)])
        with self.assertRaises(helper.Failure):
            self.server.dispatch({"op": "compact_chunk", "path": str(path),
                                  "archive_ranges": 3, "expected_identity": ident, "max_bytes": MAXIMUM,
                                  "part": 1, "offset": 0, "hex": ""})
        with self.assertRaisesRegex(helper.Failure, "exceeds declared range"):
            self.server.dispatch({"op": "compact_chunk", "path": str(path),
                                  "archive_ranges": 3, "expected_identity": ident, "max_bytes": MAXIMUM,
                                  "part": 0, "offset": 4, "hex": "aabb"})
        with self.assertRaisesRegex(helper.Failure, "exceeds declared range"):
            self.server.dispatch({"op": "compact_chunk", "path": str(path),
                                  "archive_ranges": 3, "expected_identity": ident, "max_bytes": MAXIMUM,
                                  "part": 0, "offset": 0, "hex": "aabbccddeeff001122"})
        with self.assertRaisesRegex(helper.Failure, "No matching"):
            self.server.dispatch({"op": "compact_chunk", "path": str(path),
                                  "archive_ranges": 3, "expected_identity": ident, "max_bytes": MAXIMUM,
                                  "part": 0, "offset": 0, "hex": "00" * 262145})
        protected = self.directory / "Input" / "nested"
        protected.mkdir(parents=True)
        protected_path = protected / "compact.takm"
        protected_path.write_bytes(before)
        protected_ident = self.identity(protected_path)
        with self.assertRaisesRegex(helper.Failure, "under input/"):
            self.server.dispatch({"op": "compact_begin", "archive_ranges": 3,
                                  "path": str(protected_path),
                                  "expected_identity": protected_ident,
                                  "max_bytes": MAXIMUM, "parts": [], "events_length": 0})
        self.assertEqual(protected_path.read_bytes(), before)
        self.assertFalse(list(protected.glob("*.part")))
        self.assertFalse(list(protected.glob("*.tak-viewer-lock")))
        if os.name != "nt":
            link = self.directory / "link.takm"
            try:
                os.symlink(path, link)
            except OSError:
                pass
            else:
                with self.assertRaisesRegex(helper.Failure, "symbolic link"):
                    self.begin(link, self.identity(link), [])
            hard = self.directory / "hard.takm"
            os.link(path, hard)
            with self.assertRaisesRegex(helper.Failure, "hard-link aliases"):
                self.begin(hard, self.identity(hard), [])

    def test_compact_ranges_required_for_begin_chunk_and_save(self):
        path = self.source()
        ident = self.identity(path)
        for op, fields in [
            ("compact_begin", {"parts": [], "events_length": 0}),
            ("compact_chunk", {"part": 0, "offset": 0, "hex": ""}),
            ("compact_save", {}),
        ]:
            for ranges in (None, 2, 4):
                request = {"op": op, "path": str(path), "expected_identity": ident,
                           "max_bytes": MAXIMUM}
                request.update(fields)
                if ranges is not None:
                    request["archive_ranges"] = ranges
                with self.subTest(op=op, ranges=ranges):
                    with self.assertRaises(helper.Failure) as failure:
                        self.server.dispatch(request)
                    self.assertEqual(failure.exception.code, "unsupported_format")
                    if ranges == 2:
                        self.assertEqual(str(failure.exception), helper.V2_COMPACT_OLD_CLIENT)
                    else:
                        self.assertIn("archive ranges", str(failure.exception))
        # A missing range on save must not consume the staged patch.
        self.upload(path, ident, [("manifest", b"range-save" * 8, "zstd", 200)])
        with self.assertRaises(helper.Failure) as failure:
            self.server.dispatch({"op": "compact_save", "path": str(path),
                                  "expected_identity": ident, "max_bytes": MAXIMUM})
        self.assertEqual(failure.exception.code, "unsupported_format")
        header = self.save(path, ident)
        self.assertEqual(header["verified"], True)


if __name__ == "__main__":
    unittest.main()
