import os, sys, tempfile, unittest
sys.path.insert(0, ".")
from settings import load


def ini(body):
    f = tempfile.NamedTemporaryFile("w", suffix=".ini", delete=False)
    f.write(body)
    f.close()
    return f.name


class T(unittest.TestCase):
    def test_false_values(self):
        for v in ["false", "False", "no", "off", "0"]:
            self.assertIs(load(ini(f"[app]\ndebug = {v}\n"))["debug"], False, v)

    def test_true_values(self):
        for v in ["true", "yes", "on", "1"]:
            self.assertIs(load(ini(f"[app]\ndebug = {v}\n"))["debug"], True, v)

    def test_rest_unchanged(self):
        s = load(ini("[app]\nworkers = 4\nname = x\n"))
        self.assertEqual((s["debug"], s["workers"], s["name"]), (False, 4, "x"))
        self.assertEqual(load("missing.ini"), {"debug": False, "workers": 2, "name": "app"})


unittest.main()
