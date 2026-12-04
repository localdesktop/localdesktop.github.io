import tempfile
import unittest
from pathlib import Path

from . import backend, catalog


class SessionConfig(unittest.TestCase):
    def setUp(self):
        self.path = Path(tempfile.mkdtemp()) / "androlomiri.toml"

    def test_defaults_when_there_is_no_file(self):
        self.assertEqual(
            backend.read_session(self.path),
            {"sound": True, "gpu": True, "mode": "auto", "grid_unit": 0},
        )

    def test_values_round_trip_with_their_types(self):
        backend.write_session("sound", False, self.path)
        backend.write_session("mode", "tablet", self.path)
        backend.write_session("grid_unit", 24, self.path)
        settings = backend.read_session(self.path)
        self.assertEqual((settings["sound"], settings["mode"], settings["grid_unit"]), (False, "tablet", 24))
        self.assertIn("grid_unit = 24\n", self.path.read_text())

    def test_other_sections_and_keys_are_left_alone(self):
        self.path.write_text('[user]\nusername = "root"\n\n[session]\ngpu = false\n\n[command]\nlaunch = "x"\n')
        backend.write_session("sound", False, self.path)
        text = self.path.read_text()
        self.assertIn('[user]\nusername = "root"', text)
        self.assertIn('[command]\nlaunch = "x"', text)
        self.assertEqual(backend.read_session(self.path)["gpu"], False)

    def test_unknown_keys_are_rejected(self):
        with self.assertRaises(KeyError):
            backend.write_session("nope", 1, self.path)

class Values(unittest.TestCase):
    def test_gvariant_text_is_parsed(self):
        for raw, value in [("true", True), ("uint32 50", 50), ("0.75", 0.75), ("'a b'", "a b"),
                           ("@as []", []), ("['x', 'y']", ["x", "y"])]:
            self.assertEqual(backend.parse_value(raw), value)

    def test_values_are_written_as_gvariant_text(self):
        self.assertEqual(backend.format_value("number", 7.6, whole=True), "8")
        self.assertEqual(backend.format_value("number", 1.2500001), "1.25")
        self.assertEqual(backend.format_value("text", "it's"), "'it\\'s'")
        self.assertEqual(backend.format_value("list", " a, b ,"), "['a', 'b']")
        self.assertEqual(backend.format_value("list", ""), "@as []")

    def test_missing_schemas_and_keys_are_hidden_with_their_headings(self):
        page = {"rows": [catalog.section("One"), catalog.switch("s", "there", "T"),
                         catalog.section("Two"), catalog.switch("s", "gone", "G"),
                         catalog.switch("absent", "k", "K")]}
        rows = backend.page_rows(page, lambda schema: {"there": True} if schema == "s" else {})
        self.assertEqual([row["title"] for row in rows], ["One", "T"])


if __name__ == "__main__":
    unittest.main()
