"""Pure-Python tests for grove.layouts (no GTK needed)."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "python-ref"))

from grove import layouts


class TestValidate(unittest.TestCase):
    def test_valid_document(self):
        doc = {"tabs": [{"layout": {"type": "terminal", "cwd": "~"}}]}
        self.assertEqual(layouts.validate(doc), [])

    def test_rejects_unknown_split_key(self):
        doc = {"tabs": [{"layout": {"type": "split", "bogus": 1,
                                    "a": {"type": "terminal"},
                                    "b": {"type": "terminal"}}}]}
        problems = layouts.validate(doc)
        self.assertTrue(any("bogus" in p for p in problems), problems)

    def test_rejects_bool_ratio(self):
        doc = {"tabs": [{"layout": {"type": "split", "ratio": True,
                                    "a": {"type": "terminal"},
                                    "b": {"type": "terminal"}}}]}
        self.assertTrue(any("ratio" in p for p in layouts.validate(doc)))

    def test_rejects_bool_window(self):
        doc = {"window": {"width": True},
               "tabs": [{"layout": {"type": "terminal"}}]}
        self.assertTrue(any("window.width" in p for p in layouts.validate(doc)))

    def test_rejects_empty_tabs(self):
        self.assertTrue(layouts.validate({"tabs": []}))


class TestNormalise(unittest.TestCase):
    def test_split_with_unknown_key_does_not_crash(self):
        # regression: _normalise_node used to reference undefined
        # problems/where and raise NameError
        doc = {"tabs": [{"layout": {"type": "split", "bogus": 1,
                                    "a": {"type": "terminal"},
                                    "b": {"type": "terminal"}}}]}
        out = layouts.normalise(doc)
        self.assertEqual(out["tabs"][0]["layout"]["type"], "split")

    def test_fills_defaults(self):
        out = layouts.normalise({"tabs": [{"layout": {"type": "terminal"}}]})
        self.assertEqual(out["format"], "grove-layout")
        self.assertEqual(out["commands"], "ask")
        self.assertEqual(out["tabs"][0]["layout"]["cwd"], "~")

    def test_accepts_old_term_shape(self):
        out = layouts.normalise({"tabs": [{"layout": {"type": "term", "cwd": "/tmp"}}]})
        self.assertEqual(out["tabs"][0]["layout"]["type"], "terminal")


class TestTerminalIdTheme(unittest.TestCase):
    def test_id_and_theme_validate(self):
        doc = {"tabs": [{"layout": {"type": "terminal", "id": "web",
                                    "theme": "dracula"}}]}
        self.assertEqual(layouts.validate(doc), [])

    def test_id_rejects_spaces(self):
        doc = {"tabs": [{"layout": {"type": "terminal", "id": "my term"}}]}
        self.assertTrue(any(".id" in p for p in layouts.validate(doc)))

    def test_theme_rejects_unknown(self):
        doc = {"tabs": [{"layout": {"type": "terminal", "theme": "nope"}}]}
        self.assertTrue(any(".theme" in p for p in layouts.validate(doc)))

    def test_duplicate_ids_rejected(self):
        doc = {"tabs": [{"layout": {"type": "split",
                                    "a": {"type": "terminal", "id": "web"},
                                    "b": {"type": "terminal", "id": "web"}}}]}
        self.assertTrue(any("duplicate" in p for p in layouts.validate(doc)))

    def test_roundtrip_preserves_id_theme(self):
        doc = layouts.normalise({"tabs": [{"layout": {"type": "terminal", "id": "web",
                                                        "theme": "nord"}}]})
        self.assertEqual(doc["tabs"][0]["layout"]["id"], "web")
        self.assertEqual(doc["tabs"][0]["layout"]["theme"], "nord")
        state = layouts.state_from_document(doc, "run")
        self.assertEqual(state["tabs"][0].get("id"), "web")
        self.assertEqual(state["tabs"][0].get("theme"), "nord")
        rebuilt = layouts.document_from_state("x", [state["tabs"][0]])
        term = rebuilt["tabs"][0]["layout"]
        self.assertEqual(term["id"], "web")
        self.assertEqual(term["theme"], "nord")


class TestRoundTrip(unittest.TestCase):
    def test_document_state_roundtrip(self):
        doc = layouts.normalise({
            "name": "demo", "commands": "run",
            "window": {"width": 1000, "height": 700, "sidebar": 200},
            "tabs": [{"title": "t1", "layout": {
                "type": "split", "orientation": "h", "ratio": 0.6,
                "a": {"type": "terminal", "cwd": "/tmp", "command": "ls", "mode": "type"},
                "b": {"type": "terminal", "cwd": "~"}}}]})
        state = layouts.state_from_document(doc, "run")
        self.assertEqual(state["size"], [1000, 700])
        self.assertEqual(state["sidebar"], 200)
        rebuilt = layouts.document_from_state("demo", state["tabs"])
        self.assertEqual(layouts.validate(rebuilt), [])

    def test_has_commands(self):
        doc = {"tabs": [{"layout": {"type": "terminal", "command": "ls"}}]}
        self.assertTrue(layouts.has_commands(doc))
        doc2 = {"tabs": [{"layout": {"type": "terminal"}}]}
        self.assertFalse(layouts.has_commands(doc2))

    def test_write_read_roundtrip(self):
        doc = layouts.normalise({"tabs": [{"layout": {"type": "terminal", "cwd": "/tmp"}}]})
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "x.json"
            layouts.write_file(path, doc)
            self.assertEqual(layouts.read_file(path)["tabs"][0]["layout"]["cwd"], "/tmp")

    def test_read_invalid_json_raises(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bad.json"
            path.write_text("not json", encoding="utf-8")
            with self.assertRaises(layouts.LayoutError):
                layouts.read_file(path)

    def test_list_layouts_no_duplicates(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "a.layout.json").write_text("{}", encoding="utf-8")
            orig = layouts.DEFAULT_DIR
            layouts.DEFAULT_DIR = Path(tmp)
            try:
                result = layouts.list_layouts()
            finally:
                layouts.DEFAULT_DIR = orig
            self.assertEqual(len(result), 1, result)


if __name__ == "__main__":
    unittest.main()
