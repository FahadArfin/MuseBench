"""Offline checks for compat-fixtures.py. Run with Python 3.12+."""
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


class CompatFixtures(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location(
            "fixtures", Path(__file__).with_name("compat-fixtures.py"))
        self.tool = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.tool)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.root = self.tool.ROOT = self.base / "repo"
        self.tool.STATE = self.base / "state" / "repo"
        self.root.mkdir()

    def invoke(self, action):
        with patch.object(sys, "argv", ["compat-fixtures.py", action]):
            self.tool.main()

    def test_archived_blobs_and_cleanup(self):
        self.tool.SOURCES = ("src", "scripts/input.mjs")
        self.tool.git("init", "-q")
        for name in ("src/a", "src/b", "src/c", "scripts/input.mjs"):
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(b"a\x00b\xff")
        self.tool.git("add", ".")
        self.tool.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                      "-c", "commit.gpgsign=false", "commit", "-qm", "Fixture")
        self.tool.PIN = self.tool.git("rev-parse", "HEAD").decode().strip()
        existing = self.root / "src/a"
        existing.write_bytes(b"local")
        modified = self.root / "src/b"
        modified.unlink()
        (self.root / "scripts/input.mjs").unlink()
        (self.root / "scripts").rmdir()
        self.invoke("stage")
        self.assertEqual(modified.read_bytes(), b"a\x00b\xff")
        with self.assertRaises(ValueError):
            self.invoke("stage")
        modified.write_bytes(b"after stage")
        self.invoke("cleanup")
        self.assertEqual(existing.read_bytes(), b"local")
        self.assertEqual(modified.read_bytes(), b"after stage")
        self.assertEqual((self.root / "src/c").read_bytes(), b"a\x00b\xff")
        self.assertFalse((self.root / "scripts").exists())

    def test_isolated_install_and_preserved_dependencies(self):
        modules = self.root / "node_modules"
        modules.mkdir()
        (modules / "existing").write_bytes(b"keep")
        (self.root / "package.json").write_bytes(b"native")

        def install(command, cwd, check):
            self.assertEqual(command[1:3], ["ci", "--ignore-scripts"])
            self.assertTrue(check)
            self.assertFalse(cwd.is_relative_to(self.root))
            self.assertEqual((cwd / "package.json").read_bytes(), b"old")
            self.assertEqual((cwd / "package-lock.json").read_bytes(), b"lock")
            dest = cwd / "node_modules"
            (dest / "sdk").mkdir(parents=True)
            (dest / "sdk/index.js").write_bytes(b"sdk")
            (dest / "existing").write_bytes(b"from npm")

        with patch.object(self.tool, "archived", return_value=[
                ("package.json", b"old"), ("package-lock.json", b"lock")]), \
                patch("shutil.which", return_value="npm"), \
                patch.object(subprocess, "run", side_effect=install):
            self.invoke("dependencies")
        self.assertEqual((modules / "sdk/index.js").read_bytes(), b"sdk")
        self.invoke("cleanup")
        self.assertFalse((modules / "sdk").exists())
        self.assertEqual((modules / "existing").read_bytes(), b"keep")
        self.assertEqual((self.root / "package.json").read_bytes(), b"native")

    def link_directory(self, link, outside):
        if os.name == "nt":
            import _winapi
            _winapi.CreateJunction(str(outside), str(link))
        else:
            link.symlink_to(outside, target_is_directory=True)

    def test_cleanup_skips_replaced_parent(self):
        with patch.object(self.tool, "archived", return_value=[
                ("src/file", b"input"), ("electron/control", b"control")]):
            self.invoke("stage")
        link = self.root / "src"
        outside = self.base / "outside"
        link.rename(outside)
        self.link_directory(link, outside)
        self.invoke("cleanup")
        self.assertEqual((outside / "file").read_bytes(), b"input")
        self.assertFalse((self.root / "electron").exists())

    def test_refuses_linked_parents_and_traversal(self):
        outside = self.base / "outside"
        outside.mkdir()
        self.link_directory(self.root / "src", outside)
        for path in ("src/a", "src/../outside", "src/a:b", "src/.git/config"):
            with self.assertRaises(ValueError):
                self.tool.destination(path, "stage")
        with patch.object(self.tool, "archived", return_value=[("src/file", b"input")]):
            with self.assertRaises(ValueError):
                self.invoke("stage")
        self.assertFalse(list(outside.iterdir()))
        self.invoke("cleanup")


if __name__ == "__main__":
    unittest.main()
