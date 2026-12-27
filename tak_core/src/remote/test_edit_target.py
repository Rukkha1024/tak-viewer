"""Path and import contracts for command previews and saves."""
import os
from pathlib import Path
import unittest
import test_helper_v2_write as fixtures
import helper


class EditTargetTests(unittest.TestCase):
    setUp = fixtures.WriteV2Tests.setUp
    request = fixtures.WriteV2Tests.request
    version = fixtures.WriteV2Tests.version
    upload = fixtures.WriteV2Tests.upload

    def test_missing_folder_before_parent_keeps_window_path(self):
        alias = self.directory / "missing" / ".." / self.source.name
        self.assertEqual(self.version(alias), self.version(self.source))

    @unittest.skipIf(os.name == "nt", "Windows normalizes trailing dots and spaces")
    def test_distinct_posix_folder_names(self):
        for name in ("input.", "input "):
            path = self.directory / name / self.source.name
            path.parent.mkdir()
            self.assertEqual(helper.write_paths({}, str(path)), str(path.with_suffix(".takm")))

    def test_ordinary_hard_link_keeps_window_error(self):
        self.request("takm_convert", self.source, expected_identity=self.version(self.source))
        os.link(self.output, self.directory / "alias.takm")
        with self.assertRaisesRegex(helper.Failure, "^TAKM with hard-link aliases cannot be written$"):
            helper.write_paths({}, str(self.output))

    @unittest.skipIf(os.name == "nt", "Creating links may require Windows privileges")
    def test_link_before_parent_for_read_and_write(self):
        a, b = self.directory / "a", self.directory / "b"
        a.mkdir()
        (b / "sub").mkdir(parents=True)
        (a / "link").symlink_to(b / "sub", target_is_directory=True)
        for layout in (1, 2):
            for folder in (a, b):
                src = folder / "same.tak"
                src.write_bytes(self.source.read_bytes())
                self.request("takm_convert", src, expected_identity=self.version(src), takm_layout=layout)
            left, right = a / "same.takm", b / "same.takm"
            alias = a / "link" / ".." / right.name
            before = left.read_bytes()
            opened = self.request("open", alias, probe_bytes=2, archive_ranges=2)
            self.assertEqual(opened["identity"], self.version(right))
            plan = self.request("edit_target", alias)
            self.assertEqual(plan["path"], str(right.resolve()))
            self.upload(alias, plan["identity"], (b"", b"", fixtures.COMMENT))
            result = self.request("takm_append", alias, expected_identity=plan["identity"])
            self.assertEqual(Path(result["path"]), right.resolve())
            self.assertEqual(left.read_bytes(), before)
            self.assertIn(fixtures.COMMENT, right.read_bytes())
            for item in (left, right):
                item.unlink()

    def test_dot_only_stem_and_existing_destination(self):
        path = self.directory / "..tak"
        path.write_bytes(self.source.read_bytes())
        plan = self.request("edit_target", path)
        self.assertEqual(Path(plan["destination"]), (self.directory / "..tak.takm").resolve())
        self.assertFalse(plan["existing"])
        self.assertFalse(Path(plan["destination"]).exists())
        saved = self.request("takm_convert", path, expected_identity=plan["identity"])
        self.assertEqual(plan["destination"], saved["path"])
        self.assertTrue(self.request("edit_target", path)["existing"])

    def test_preview_rejects_invalid_container(self):
        invalid = self.directory / "bad.tak"
        invalid.write_bytes(b"bad")
        with self.assertRaisesRegex(helper.Failure, "Unsupported TAK"):
            self.request("edit_target", invalid)

    def test_import_planned_from_complete_rows_and_bound_to_save(self):
        csv = self.source.with_suffix(".comments.csv")
        csv.write_bytes(helper.COMMENT_HEADER + fixtures.COMMENT + b"cut")
        plan, blocks = self.server.dispatch(dict(op="edit_target", path=str(self.source),
                                                 import_comments=True, max_bytes=fixtures.MAXIMUM))
        self.assertEqual(blocks, [helper.COMMENT_HEADER + fixtures.COMMENT])
        self.assertEqual(plan["next_comment_id"], 2)
        self.upload(self.source, plan["identity"], (b"", b"", b""))
        csv.write_bytes(helper.COMMENT_HEADER)
        with self.assertRaisesRegex(helper.Failure, "import"):
            self.request("takm_save_patch", self.source, expected_identity=plan["identity"])
        self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
