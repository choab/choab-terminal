"""Pure-Python tests for grove.config and grove.themes (no GTK needed)."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "python-ref"))

from grove.config import Config, DEFAULT_SETTINGS
from grove import themes


class TestDefaults(unittest.TestCase):
    def test_close_on_exit_default(self):
        self.assertIn("close-on-exit", DEFAULT_SETTINGS)
        self.assertTrue(DEFAULT_SETTINGS["close-on-exit"])

    def test_bell_default_is_visual(self):
        self.assertEqual(DEFAULT_SETTINGS["bell"], "visual")


class TestConfigIO(unittest.TestCase):
    def _config(self, tmp):
        return Config(path=Path(tmp) / "config.json")

    def test_save_load_roundtrip(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = self._config(tmp)
            cfg.set("font-scale", 1.5)
            cfg2 = self._config(tmp)
            self.assertEqual(cfg2.get("font-scale"), 1.5)

    def test_bell_bool_migration(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.json"
            path.write_text(json.dumps({"settings": {"bell": False}}), encoding="utf-8")
            cfg = Config(path=path)
            self.assertEqual(cfg.get("bell"), "none")
            path.write_text(json.dumps({"settings": {"bell": True}}), encoding="utf-8")
            cfg = Config(path=path)
            self.assertEqual(cfg.get("bell"), "visual")

    def test_corrupt_backup_does_not_overwrite(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.json"
            path.write_text("not json", encoding="utf-8")
            (Path(tmp) / "config.json.broken").write_text("old", encoding="utf-8")
            cfg = self._config(tmp)
            self.assertTrue(path.exists())
            self.assertEqual((Path(tmp) / "config.json.broken").read_text(), "old")
            self.assertTrue((Path(tmp) / "config.json.broken-1").exists())

    def test_workspace_and_snippets(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = self._config(tmp)
            cfg.save_workspace("dev", [{"type": "term", "cwd": "~"}])
            self.assertIn("dev", cfg.workspaces)
            cfg.delete_workspace("dev")
            self.assertNotIn("dev", cfg.workspaces)
            cfg.add_snippet("logs", "tail -f /var/log/x")
            self.assertEqual(cfg.snippets[0]["command"], "tail -f /var/log/x")
            cfg.remove_snippet("logs")
            self.assertEqual(cfg.snippets, [])


class TestThemes(unittest.TestCase):
    def test_count(self):
        self.assertEqual(len(themes.ORDER), 21)

    def test_known_theme(self):
        self.assertEqual(themes.get("dracula").id, "dracula")
        self.assertTrue(themes.get("dracula").custom)

    def test_unknown_theme_falls_back_to_system(self):
        self.assertEqual(themes.get("no-such-theme").id, "system")
        self.assertEqual(themes.get(None).id, "system")


if __name__ == "__main__":
    unittest.main()
