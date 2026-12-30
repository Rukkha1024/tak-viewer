"""Verify the helper relays only the requested USTAR payloads."""

import hashlib
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import helper


COMPACT_TAGS = dict(zip(helper.V2_COMPACT_KEYS, helper.V2_COMPACT_TAGS))


def compact_first_points(origin=2, fingerprint=b"\x11" * 32, present=b"\x22" * 32, mode=0):
    header = bytearray(136)
    header[:9] = b"TAKMFP1\0\x01"
    header[9], header[10] = mode, origin
    header[72:104], header[104:136] = fingerprint, present
    return bytes(header) + bytes(32)


def compact_slices(origin=2, **overrides):
    slices = {kind: kind.encode() * 37 for kind in helper.V2_COMPACT_KEYS}
    slices["first_points"] = compact_first_points(origin)
    slices.update(overrides)
    return slices


def compact_tail_members(base=helper.COMMENT_HEADER, appends=()):
    output = io.BytesIO()
    helper.v2_write_member(output, "comments.csv", base)
    for ordinal, payload in enumerate(appends, 1):
        name = f"comments/{ordinal:016d}-{hashlib.sha256(payload).hexdigest()}.csv"
        helper.v2_write_member(output, name, payload)
    output.write(bytes(1024))
    return output.getvalue()


def compact_catalog(slices, comments_at, base_size, origin=2, first_points_origin=None,
                    tags=None, expanded=None):
    tags = dict(COMPACT_TAGS, **(tags or {}))
    expanded = dict({kind: len(slices[kind]) * 2 if tags[kind] == "zstd" else 0
                     for kind in helper.V2_COMPACT_KEYS}, **(expanded or {}))
    catalog = {
        "takm": 2,
        "profile": helper.V2_COMPACT_PROFILE,
        "origin": origin,
        "first_points_origin": origin if first_points_origin is None else first_points_origin,
        "parts": {kind: [tags[kind], len(slices[kind]), expanded[kind],
                         hashlib.sha256(slices[kind]).hexdigest()]
                  for kind in helper.V2_COMPACT_KEYS},
        "tar_comment_header": f"{comments_at:012d}",
        "tar_comment_size": base_size,
    }
    return json.dumps(catalog, ensure_ascii=True, separators=(",", ":")).encode()


def pack_compact_archive(catalog, slices, tail, extra_bundle=b""):
    bundle = b"".join(slices[kind] for kind in helper.V2_COMPACT_KEYS) + extra_bundle
    output = io.BytesIO()
    digest = hashlib.sha256()
    helper.v2_write_member(output, "takm.json", catalog, digest)
    header = helper.v2_tar_header("compact.bin", len(bundle))
    output.write(header)
    digest.update(header)
    output.write(bundle)
    digest.update(bundle)
    padding = bytes(-len(bundle) % 512)
    output.write(padding)
    digest.update(padding)
    helper.v2_write_member(output, "seal.sha256", digest.digest())
    output.write(tail)
    return output.getvalue()


def build_compact(slices=None, *, base=helper.COMMENT_HEADER, appends=(), origin=2, tail=None,
                  base_size=None, tags=None, expanded=None, first_points_origin=None,
                  catalog_factory=None, extra_bundle=b""):
    slices = compact_slices(origin) if slices is None else dict(slices)
    if tail is None:
        tail = compact_tail_members(base, appends)
    if base_size is None:
        base_size = len(base)
    if catalog_factory is None:
        catalog_factory = lambda at: compact_catalog(
            slices, at, base_size, origin=origin, first_points_origin=first_points_origin,
            tags=tags, expanded=expanded)
    placeholder = catalog_factory(0)
    bundle_size = sum(len(slices[kind]) for kind in helper.V2_COMPACT_KEYS) + len(extra_bundle)
    fixed = helper.v2_span(len(placeholder)) + helper.v2_span(bundle_size)
    catalog = catalog_factory(fixed + 1024)
    if len(catalog) != len(placeholder):
        raise AssertionError("fixture catalog header length changed")
    return pack_compact_archive(catalog, slices, tail, extra_bundle)


def repair_compact_seal(raw):
    data = bytearray(raw)
    archive = helper.V2Archive(helper.Reader(io.BytesIO(bytes(data)), len(data)))
    data[archive.seal_at:archive.seal_at + 32] = hashlib.sha256(data[:archive.fixed_len]).digest()
    return bytes(data)


class RelayV2Tests(unittest.TestCase):
    def setUp(self):
        scratch = self.enterContext(tempfile.TemporaryDirectory(dir=os.environ.get("TAK_SSH_TEST_DIR")))
        self.path = Path(scratch) / "sample.takm"
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        # Deliberately use arbitrary packed bytes. Only the client decodes motion.
        self.parts = {kind: (kind.encode() * 530) for kind in helper.V2_PARTS}
        catalog = {"takm": 2, "parts": {
            kind: [name, codec, 128000 if codec != "pco" else 0, hashlib.sha256(self.parts[kind]).hexdigest()]
            for kind, (name, codec) in helper.V2_PARTS.items()
        }}
        self.catalog = json.dumps(catalog).encode()
        self.tail = helper.COMMENT_HEADER
        head = io.BytesIO()
        with tarfile.open(fileobj=head, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            self.add(tar, "takm.json", self.catalog)
            for kind, (name, _) in helper.V2_PARTS.items():
                self.add(tar, name, self.parts[kind])
            self.fixed = head.tell()
            self.add(tar, "seal.sha256", hashlib.sha256(head.getvalue()).digest())
            self.add(tar, "comments.csv", self.tail)
            self.journal = head.tell()
        self.path.write_bytes(head.getvalue())

    @staticmethod
    def add(tar, name, raw):
        info = tarfile.TarInfo(name)
        info.size = len(raw)
        tar.addfile(info, io.BytesIO(raw))

    def request(self, op, **fields):
        return dict({"op": op, "path": str(self.path), "archive_ranges": 2,
                     "max_bytes": 1 << 20, "probe_bytes": 256}, **fields)

    def test_stage_payloads_and_analog_are_on_disk_ranges(self):
        reads, staged = [], []
        original = helper.Reader.read
        def trace(reader, offset, length):
            reads.append((offset, length))
            return original(reader, offset, length)
        def send(header, blocks):
            staged.append((header, blocks, reads.copy()))
        with patch.object(helper.Reader, "read", trace), patch.object(helper.zlib, "compress", side_effect=AssertionError):
            header, exact = self.server.dispatch(self.request("open", progressive=2), send)
            archive = self.server.source.archive
            self.assertEqual(header["fixed_len"], self.fixed)
            self.assertEqual([first[0]["archive_stage"] for first in staged], ["first", "preview"])
            self.assertEqual(header["archive_stage"], "exact")
            self.assertEqual(staged[0][1], [self.catalog, self.parts["manifest"], self.parts["presence"],
                                             self.tail, self.parts["first"]])
            self.assertEqual(staged[1][1], [self.parts["preview"]])
            self.assertEqual(exact, [self.parts["exact"]])
            self.assertEqual(header["identity"], staged[0][0]["identity"])
            for name in ("preview", "exact", "plates", "analog", "recovery"):
                self.assertNotIn(archive.ranges[name], staged[0][2])
            for name in ("plates", "analog", "recovery"):
                self.assertNotIn(archive.ranges[name], reads)
            for selection, part in [("forceplates", "plates"), ("non_forceplates", "analog")]:
                reads.clear()
                _, blocks = self.server.dispatch(self.request("analog", expected_identity=header["identity"],
                                                              selection=selection))
                self.assertEqual(blocks, [self.parts[part]])
                self.assertEqual(reads, [archive.ranges[part]])

    def test_packed_budget_and_source_identity_after_first_packet(self):
        with self.assertRaisesRegex(helper.Failure, "exceeds max_bytes"):
            self.server.dispatch(self.request("open", max_bytes=512), lambda *_: None)
        def change_source(*_):
            self.path.touch()
            current = self.path.stat()
            os.utime(self.path, ns=(current.st_atime_ns, current.st_mtime_ns + 1_000_000_000))
        with self.assertRaisesRegex(helper.Failure, "Source changed"):
            self.server.dispatch(self.request("open", progressive=2), change_source)


class CompactRelayV2Tests(unittest.TestCase):
    def setUp(self):
        scratch = self.enterContext(tempfile.TemporaryDirectory(dir=os.environ.get("TAK_SSH_TEST_DIR")))
        self.scratch = Path(scratch)
        self.path = self.scratch / "compact.takm"
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        self.slices = compact_slices()
        self.append_payload = b"@AR1,row\r\n"
        self.path.write_bytes(build_compact(self.slices, appends=(self.append_payload,)))

    @staticmethod
    def write_hybrid(path):
        parts = {kind: (kind.encode() * 530) for kind in helper.V2_PARTS}
        catalog = {"takm": 2, "parts": {
            kind: [name, codec, 128000 if codec != "pco" else 0,
                   hashlib.sha256(parts[kind]).hexdigest()]
            for kind, (name, codec) in helper.V2_PARTS.items()
        }}
        catalog = json.dumps(catalog).encode()
        head = io.BytesIO()
        with tarfile.open(fileobj=head, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            info = tarfile.TarInfo("takm.json")
            info.size = len(catalog)
            tar.addfile(info, io.BytesIO(catalog))
            for kind, (name, _) in helper.V2_PARTS.items():
                info = tarfile.TarInfo(name)
                info.size = len(parts[kind])
                tar.addfile(info, io.BytesIO(parts[kind]))
            fixed = head.tell()
            info = tarfile.TarInfo("seal.sha256")
            info.size = 32
            tar.addfile(info, io.BytesIO(hashlib.sha256(head.getvalue()).digest()))
            info = tarfile.TarInfo("comments.csv")
            info.size = len(helper.COMMENT_HEADER)
            tar.addfile(info, io.BytesIO(helper.COMMENT_HEADER))
        path.write_bytes(head.getvalue())
        return parts, catalog, fixed

    def request(self, op, **fields):
        return dict({"op": op, "path": str(self.path), "archive_ranges": 3,
                     "max_bytes": 1 << 20, "probe_bytes": 256}, **fields)

    def test_compact_members_stages_analog_and_no_codecs(self):
        reads, staged = [], []
        original = helper.Reader.read
        def trace(reader, offset, length):
            reads.append((offset, length))
            return original(reader, offset, length)
        def send(header, blocks):
            staged.append((header, blocks, reads.copy()))
        with patch.object(helper.Reader, "read", trace), \
                patch.object(helper, "v2_zstd", side_effect=AssertionError("zstd")), \
                patch.object(helper, "v2_numeric", side_effect=AssertionError("numeric")), \
                patch.object(helper.zlib, "compress", side_effect=AssertionError("zlib")):
            header, exact = self.server.dispatch(self.request("open", progressive=2), send)
            archive = self.server.source.archive
            self.assertEqual(archive.profile, helper.V2_COMPACT_PROFILE)
            self.assertEqual(tuple(archive.parts), helper.V2_COMPACT_KEYS)
            self.assertEqual(archive.names, {key: key for key in helper.V2_COMPACT_KEYS})
            self.assertEqual(archive.seal_at, archive.fixed_len + 512)
            self.assertEqual(archive.comments_at, archive.fixed_len + 1024)
            self.assertEqual(header["fixed_len"], archive.fixed_len)
            self.assertEqual([first[0]["archive_stage"] for first in staged], ["first", "preview"])
            self.assertEqual(header["archive_stage"], "exact")
            tail = helper.COMMENT_HEADER + self.append_payload
            self.assertEqual(staged[0][1], [archive.catalog, self.slices["manifest"], self.slices["presence"],
                                             tail, self.slices["first"]])
            self.assertEqual(staged[1][1], [self.slices["preview"]])
            self.assertEqual(exact, [self.slices["exact"]])
            for name in ("preview", "exact", "plates", "analog", "recovery", "first_points"):
                self.assertNotIn(archive.ranges[name], staged[0][2])
            for name in ("plates", "analog", "recovery", "first_points"):
                self.assertNotIn(archive.ranges[name], reads)
            markers, blocks = self.server.dispatch(self.request("open"), None)
            self.assertEqual(markers["archive_stage"], "markers")
            self.assertEqual(blocks, [archive.catalog, self.slices["manifest"], self.slices["presence"],
                                      tail, self.slices["first"], self.slices["preview"],
                                      self.slices["exact"]])
            for selection, parts in [("forceplates", ["plates"]), ("non_forceplates", ["analog"]),
                                     ("all", ["plates", "analog"])]:
                reads.clear()
                _, analog = self.server.dispatch(self.request(
                    "analog", expected_identity=header["identity"], selection=selection))
                self.assertEqual(analog, [self.slices[name] for name in parts])
                self.assertEqual(reads, [archive.ranges[name] for name in parts])
            with tarfile.open(self.path, "r:") as tar:
                names = tar.getnames()
                self.assertEqual(names[:4], ["takm.json", "compact.bin", "seal.sha256", "comments.csv"])
                self.assertEqual(len(names), 5)
                self.assertRegex(names[4], r"^comments/0000000000000001-[0-9a-f]{64}\.csv$")
                self.assertEqual(tar.getmember("comments.csv").offset, archive.comments_at)

    def test_archive_ranges_old_client_refusal_and_ordinary_accept_3(self):
        with patch.object(helper, "v2_zstd", side_effect=AssertionError("zstd")):
            with self.assertRaises(helper.Failure) as failure:
                self.server.dispatch(self.request("open", archive_ranges=2), None)
            self.assertEqual(failure.exception.code, "unsupported_format")
            self.assertEqual(str(failure.exception), helper.V2_COMPACT_OLD_CLIENT)
            with self.assertRaisesRegex(helper.Failure, "archive ranges"):
                self.server.dispatch(self.request("open", archive_ranges=4), None)
            with open(self.path, "rb") as file:
                identity = helper.identity(file, str(self.path))
            with self.assertRaises(helper.Failure) as failure:
                self.server.dispatch(self.request("analog", archive_ranges=2, selection="all",
                                                  expected_identity=identity), None)
            self.assertEqual(failure.exception.code, "unsupported_format")
        hybrid = self.scratch / "hybrid.takm"
        parts, _, fixed = self.write_hybrid(hybrid)
        self.path = hybrid
        self.server.close()
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        two, two_blocks = self.server.dispatch(self.request("open", archive_ranges=2), None)
        three, three_blocks = self.server.dispatch(self.request("open", archive_ranges=3), None)
        self.assertEqual((two, two_blocks), (three, three_blocks))
        self.assertEqual(two["fixed_len"], fixed)

    def test_compact_damage_seal_padding_and_packed_mismatch(self):
        raw = self.path.read_bytes()
        archive = helper.V2Archive(helper.Reader(io.BytesIO(raw), len(raw)))
        for kind in ("preview", "first_points"):
            offset, size = archive.ranges[kind]
            damaged = bytearray(raw)
            damaged[offset + size // 2] ^= 1
            damaged = repair_compact_seal(damaged)
            self.path.write_bytes(damaged)
            with self.assertRaisesRegex(helper.Failure, rf"packed SHA-256 mismatch \({kind}\)"):
                helper.V2Archive(helper.Reader(io.BytesIO(damaged), len(damaged))).verify_fixed(verify_packed=True)
            with self.assertRaisesRegex(ValueError, "packed part digest differs"):
                helper.V2Archive(helper.Reader(io.BytesIO(damaged), len(damaged))).read_part(kind)
        seal_damage = bytearray(raw)
        seal_damage[archive.seal_at] ^= 1
        self.path.write_bytes(seal_damage)
        with self.assertRaisesRegex(helper.Failure, "seal does not match"):
            helper.V2Archive(helper.Reader(io.BytesIO(bytes(seal_damage)), len(seal_damage))).verify_fixed()
        padding = bytearray(raw)
        padding[archive.fixed_len + 512 + 32] = 1
        self.path.write_bytes(padding)
        with self.assertRaisesRegex(helper.Failure, "padding is not zero"):
            helper.V2Archive(helper.Reader(io.BytesIO(bytes(padding)), len(padding))).verify_fixed()

    def test_compact_catalog_and_journal_refusals(self):
        cases = []
        def catalog_without_origin(at):
            catalog = json.loads(compact_catalog(self.slices, at, len(helper.COMMENT_HEADER)))
            catalog.pop("first_points_origin")
            return json.dumps(catalog, ensure_ascii=True, separators=(",", ":")).encode()
        cases.append(("TAKM2 compact catalog lacks first_points_origin",
                      build_compact(self.slices, catalog_factory=catalog_without_origin)))
        cases.append(("origin mismatch", build_compact(self.slices, first_points_origin=1)))
        cases.append(("Invalid TAKM v2 compact part descriptor",
                      build_compact(self.slices, tags={"preview": "zstd"})))
        cases.append(("Invalid TAKM v2 compact part descriptor",
                      build_compact(self.slices, expanded={"first": 5})))
        def wrong_header(at):
            catalog = json.loads(compact_catalog(self.slices, at, len(helper.COMMENT_HEADER)))
            catalog["tar_comment_header"] = "000000000001"
            return json.dumps(catalog, ensure_ascii=True, separators=(",", ":")).encode()
        cases.append(("Comment offset differs", build_compact(self.slices, catalog_factory=wrong_header)))
        def duplicate_catalog(at):
            catalog = compact_catalog(self.slices, at, len(helper.COMMENT_HEADER)).decode()
            body = catalog.replace('"parts":{', '"parts":{"manifest":["zstd",0,0,"' + "0" * 64 + '"],', 1)
            return body.encode()
        cases.append(("Duplicate TAKM v2 catalog key", build_compact(self.slices, catalog_factory=duplicate_catalog)))
        cases.append(("compact bundle length differs",
                      build_compact(self.slices, extra_bundle=b"x")))
        for message, raw in cases:
            with self.subTest(message=message):
                with self.assertRaisesRegex((ValueError, helper.Failure), message):
                    helper.V2Archive(helper.Reader(io.BytesIO(raw), len(raw)))
        wrong_size = build_compact(self.slices, base_size=len(helper.COMMENT_HEADER) + 1)
        with self.assertRaisesRegex(ValueError, "Comment base"):
            helper.V2Archive(helper.Reader(io.BytesIO(wrong_size), len(wrong_size))).journal(1 << 20)
        first = b"@AR1,first\r\n"
        second = b"@AR1,second\r\n"
        journal_raw = build_compact(self.slices, appends=(first, second))
        journal_archive = helper.V2Archive(helper.Reader(io.BytesIO(journal_raw), len(journal_raw)))
        damaged = bytearray(journal_raw)
        first_at = journal_archive.comments_at + 512 + 512
        damaged[first_at + 512 + 3] ^= 1
        with self.assertRaisesRegex(ValueError, "Damaged earlier"):
            helper.V2Archive(helper.Reader(io.BytesIO(bytes(damaged)), len(damaged))).journal(1 << 20)
        torn = journal_raw[:first_at + 1024 + 512 + 20]
        csv, at, ordinal = helper.V2Archive(helper.Reader(io.BytesIO(torn), len(torn))).journal(1 << 20)
        self.assertEqual(csv, helper.COMMENT_HEADER + first)
        self.assertEqual(ordinal, 2)
        self.assertEqual(at, first_at + 1024)

    def test_compact_open_budget_identity_and_progress_batch(self):
        with self.assertRaisesRegex(helper.Failure, "exceeds max_bytes"):
            self.server.dispatch(self.request("open", max_bytes=512), lambda *_: None)
        def change_source(*_):
            current = self.path.stat()
            os.utime(self.path, ns=(current.st_atime_ns, current.st_mtime_ns + 1_000_000_000))
        with self.assertRaisesRegex(helper.Failure, "Source changed"):
            self.server.dispatch(self.request("open", progressive=2), change_source)
        self.server.close()
        self.server = helper.Server()
        self.addCleanup(self.server.close)
        with open(self.path, "rb") as file:
            version = helper.identity(file, str(self.path))
        with patch.object(helper, "v2_zstd", side_effect=AssertionError("zstd")), \
                patch.object(helper, "v2_numeric", side_effect=AssertionError("numeric")):
            result, _ = self.server.dispatch({"op": "progress_batch", "paths": [str(self.path)]})
        self.assertEqual(result["rows"], [dict(value=None, identity=version, compact=True)])


if __name__ == "__main__":
    unittest.main()
