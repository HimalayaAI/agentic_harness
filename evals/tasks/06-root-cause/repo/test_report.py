import unittest
from inventory.report import summary

DATA = """# name,qty,price
rice, 10, 1.50
lentils, 4, 2.25
"""


class T(unittest.TestCase):
    def test_summary(self):
        self.assertEqual(summary(DATA), "2 items, 14 units, value 24.00")


if __name__ == "__main__":
    unittest.main()
