"""Conversion must publish one complete, immediately writable server file."""

import multiprocessing
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
import helper
import test_helper_v2_write as fixtures


def interrupt_publication(path, version, layout):
    # Kill the writer immediately after the filesystem makes the result visible.
    owner, name = (helper, "publish_conversion") if hasattr(helper, "publish_conversion") else (os, "link")
    publish = getattr(owner, name)

    def stop(staged, destination):
        publish(staged, destination)
        os._exit(37)

    with patch.object(owner, name, stop):
        helper.Server().dispatch(dict(op="takm_convert", path=str(path), expected_identity=version,
                                      max_bytes=fixtures.MAXIMUM, takm_layout=layout))


class ConversionTests(unittest.TestCase):
    def setUp(self):
        self.case = fixtures.WriteV2Tests()
        self.addCleanup(self.case.doCleanups)
        self.case.setUp()

    def test_exit_after_publish_leaves_one_writable_name(self):
        case = self.case
        original = case.source.read_bytes()
        for layout in (1, 2):
            with self.subTest(layout=layout):
                source = case.directory / f"sample-{layout}.tak"
                source.write_bytes(original)
                case.output = source.with_suffix(".takm")
                child = multiprocessing.get_context("spawn").Process(
                    target=interrupt_publication, args=(source, case.version(source), layout))
                child.start()
                child.join(30)
                if child.is_alive():
                    child.kill()
                    child.join()
                self.assertEqual(child.exitcode, 37)
                self.assertEqual(case.output.stat().st_nlink, 1)
                self.assertFalse(list(case.directory.glob(f".{case.output.name}.*.part")))
                self.assertTrue(case.append(fixtures.COMMENT)["verified"])
                tail = case.read()[1] if layout == 2 else case.output.read_bytes()
                self.assertTrue(tail.endswith(fixtures.COMMENT))
                self.assertEqual(source.read_bytes(), original)

    def test_late_sibling_is_never_replaced(self):
        case = self.case
        owner, name = (helper, "publish_conversion") if hasattr(helper, "publish_conversion") else (os, "link")
        publish = getattr(owner, name)

        def race(staged, destination):
            Path(destination).write_bytes(b"other writer")
            publish(staged, destination)

        with patch.object(owner, name, race), self.assertRaises(FileExistsError):
            case.convert()
        self.assertEqual(case.output.read_bytes(), b"other writer")
        self.assertFalse(list(case.directory.glob("*.part")))

    def test_ambiguous_old_part_explained_and_preserved(self):
        case = self.case
        case.convert()
        alias = case.directory / f".{case.output.name}.abcdefgh.part"
        os.link(case.output, alias)
        before = case.output.read_bytes()
        with self.assertRaisesRegex(helper.Failure, r"\.part"):
            case.append(fixtures.COMMENT)
        self.assertEqual(case.output.read_bytes(), before)
        self.assertTrue(alias.samefile(case.output))


if __name__ == "__main__":
    unittest.main()
