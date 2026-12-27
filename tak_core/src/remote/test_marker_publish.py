"""Inject external file changes at the marker publication boundary."""

import os
import sys
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
import helper
import test_helper_v2_write as fixtures


class MarkerPublicationTests(unittest.TestCase):
    def setUp(self):
        self.case = fixtures.WriteV2Tests()
        self.addCleanup(self.case.doCleanups)
        self.case.setUp()

    def convert(self, layout):
        case = self.case
        case.request("takm_convert", case.source, takm_layout=layout,
                     expected_identity=case.version(case.source))

    def save(self, layout):
        case = self.case
        expected = case.version(case.output)
        case.upload(case.output, expected,
                    (case.streams["Nodes.dat"], fixtures.channels([fixtures.translation(1)]), b""))
        return case.request("takm_save_patch", case.output, takm_layout=layout,
                            expected_identity=expected, verify_published=True)

    def test_tak_disguised_as_takm_rejected_for_every_write(self):
        case = self.case
        original = case.source.read_bytes()
        for layout in (1, 2):
            for operation in ("marker", "takm_append", "takm_progress", "takm_convert"):
                with self.subTest(layout=layout, operation=operation):
                    case.output.write_bytes(original)
                    with self.assertRaises(helper.Failure) as error:
                        if operation == "marker":
                            self.save(layout)
                        elif operation == "takm_append":
                            case.append(fixtures.COMMENT)
                        else:
                            case.request(operation, case.output, takm_layout=layout, before=4, after=1,
                                         expected_identity=case.version(case.output))
                    self.assertEqual(error.exception.code, "invalid_file")
                    self.assertEqual(case.output.read_bytes(), original)

    def test_takm_disguised_as_tak_is_not_converted(self):
        case = self.case
        self.convert(2)
        disguised = case.directory / "other.tak"
        disguised.write_bytes(case.output.read_bytes())
        with self.assertRaises(helper.Failure) as error:
            case.request("takm_convert", disguised, expected_identity=case.version(disguised))
        self.assertEqual(error.exception.code, "invalid_file")
        self.assertFalse(disguised.with_suffix(".takm").exists())

    def test_change_while_releasing_reader_aborts_before_marker_replace(self):
        case = self.case
        close = case.server.close
        for layout in (1, 2):
            with self.subTest(layout=layout):
                case.output = case.directory / f"before-{layout}.takm"
                case.source = case.directory / f"before-{layout}.tak"
                case.source.write_bytes(fixtures.compound(case.streams))
                self.convert(layout)
                changed = case.output.read_bytes() + b"other writer"

                def release():
                    close()
                    case.output.write_bytes(changed)

                with patch.object(case.server, "close", side_effect=release):
                    with self.assertRaises(helper.Failure) as error:
                        self.save(layout)
                self.assertEqual(error.exception.code, "source_changed")
                self.assertEqual(case.output.read_bytes(), changed)
                self.assertEqual(list(case.directory.glob("*.part")), [])

    def test_post_replace_wrong_markers_are_never_verified(self):
        case = self.case
        replace = os.replace
        for layout in (1, 2):
            with self.subTest(layout=layout):
                case.output = case.directory / f"after-{layout}.takm"
                case.source = case.directory / f"after-{layout}.tak"
                case.source.write_bytes(fixtures.compound(case.streams))
                self.convert(layout)
                before = case.output.read_bytes()

                def restore(staged, destination):
                    replace(staged, destination)
                    self.assertNotEqual(before, case.output.read_bytes())
                    case.output.write_bytes(before)

                with patch.object(os, "replace", side_effect=restore):
                    with self.assertRaises(helper.Failure) as error:
                        self.save(layout)
                self.assertEqual(error.exception.code, "save_unknown")
                self.assertEqual(case.output.read_bytes(), before)
                self.assertTrue(self.save(layout)["verified"])


if __name__ == "__main__":
    unittest.main()
