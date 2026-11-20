"""Guard tests that do not need GTK or a display."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python-ref"))


class TestPackaging(unittest.TestCase):
    def test_desktop_entry_has_exec(self):
        script = (ROOT / "packaging" / "build-dist.sh").read_text(encoding="utf-8")
        self.assertIn("\nExec=", script, "grove.desktop heredoc is missing Exec=")

    def test_no_workspaces_page_references(self):
        window = (ROOT / "python-ref" / "grove" / "window.py").read_text(encoding="utf-8")
        self.assertNotIn("workspaces_page", window)
        self.assertNotIn('visible_child_name("workspaces")', window)


class TestCompile(unittest.TestCase):
    def test_all_modules_compile(self):
        import py_compile
        for path in sorted((ROOT / "python-ref" / "grove").glob("*.py")):
            py_compile.compile(str(path), doraise=True)


if __name__ == "__main__":
    unittest.main()
