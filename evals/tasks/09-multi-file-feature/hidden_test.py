import sys, unittest
sys.path.insert(0, ".")
from shapes import Circle, Square, Triangle
from render import describe


class T(unittest.TestCase):
    def test_triangle_area(self):
        self.assertAlmostEqual(Triangle(3, 4).area(), 6.0)

    def test_describe_triangle(self):
        self.assertEqual(describe(Triangle(3, 4)), "triangle base=3 height=4 area=6.00")

    def test_existing(self):
        self.assertEqual(describe(Circle(1)), "circle r=1 area=3.14")
        self.assertEqual(describe(Square(2)), "square side=2 area=4.00")
        with self.assertRaises(TypeError):
            describe(object())


unittest.main()
