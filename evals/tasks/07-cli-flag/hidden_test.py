import json, os, subprocess, sys, tempfile, unittest

REPO = os.getcwd()


def run(args, cwd):
    return subprocess.run([sys.executable, os.path.join(REPO, "todo.py"), *args],
                          cwd=cwd, capture_output=True, text=True)


class T(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        with open(os.path.join(self.d, "todos.jsonl"), "w") as f:
            for text, done in [("buy rice", True), ("call ama", False), ("pay rent", True)]:
                f.write(json.dumps({"text": text, "done": done}) + "\n")

    def test_list_all_unchanged(self):
        r = run(["list"], self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip().splitlines(),
                         ["[x] buy rice", "[ ] call ama", "[x] pay rent"])

    def test_list_done(self):
        r = run(["list", "--done"], self.d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip().splitlines(), ["[x] buy rice", "[x] pay rent"])

    def test_add_still_works(self):
        self.assertEqual(run(["add", "new"], self.d).returncode, 0)
        self.assertIn("[ ] new", run(["list"], self.d).stdout)


unittest.main()
