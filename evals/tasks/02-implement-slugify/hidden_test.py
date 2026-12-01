import sys, unittest
sys.path.insert(0, ".")
from text import slugify


class T(unittest.TestCase):
    def test_cases(self):
        self.assertEqual(slugify("Hello, World!"), "hello-world")
        self.assertEqual(slugify("  Ünïcödé -- Test  "), "unicode-test")
        self.assertEqual(slugify("Café au lait"), "cafe-au-lait")
        self.assertEqual(slugify("a__b..c"), "a-b-c")
        self.assertEqual(slugify("---"), "")
        self.assertEqual(slugify("Nepal 2026"), "nepal-2026")


unittest.main()
