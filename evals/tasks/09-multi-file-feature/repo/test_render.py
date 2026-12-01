import unittest
from shapes import Circle, Square
from render import describe


class T(unittest.TestCase):
    def test_circle(self):
        self.assertEqual(describe(Circle(1)), "circle r=1 area=3.14")

    def test_square(self):
        self.assertEqual(describe(Square(2)), "square side=2 area=4.00")


if __name__ == "__main__":
    unittest.main()
