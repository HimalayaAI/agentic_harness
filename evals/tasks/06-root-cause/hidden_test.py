import sys, unittest
sys.path.insert(0, ".")
from inventory.loader import parse_line, load
from inventory.report import summary


class T(unittest.TestCase):
    def test_loader_types(self):
        r = parse_line("salt, 3, 0.40")
        self.assertIsInstance(r["qty"], int)
        self.assertEqual(r["qty"], 3)

    def test_summary(self):
        self.assertEqual(summary("a,2,1.0\nb,3,2.0\n"), "2 items, 5 units, value 8.00")

    def test_comments_and_blanks(self):
        self.assertEqual(len(load("# x\n\nc,1,1\n")), 1)


unittest.main()
