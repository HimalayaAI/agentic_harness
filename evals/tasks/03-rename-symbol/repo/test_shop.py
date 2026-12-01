import unittest
from shop.cart import Cart
from shop import pricing


class T(unittest.TestCase):
    def test_total(self):
        c = Cart()
        c.add(100, 2)
        self.assertEqual(c.total(), 226.0)

    def test_direct(self):
        self.assertEqual(pricing.calc_total([(10, 1)], tax=0), 10)


if __name__ == "__main__":
    unittest.main()
