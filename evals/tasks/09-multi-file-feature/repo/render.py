from shapes import Circle, Square


def describe(shape):
    if isinstance(shape, Circle):
        return f"circle r={shape.r} area={shape.area():.2f}"
    if isinstance(shape, Square):
        return f"square side={shape.side} area={shape.area():.2f}"
    raise TypeError(f"unknown shape: {type(shape).__name__}")
