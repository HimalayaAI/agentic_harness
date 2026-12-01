def mean(xs):
    return sum(xs) / len(xs)


def median(xs):
    """Return the median of a non-empty list of numbers."""
    s = sorted(xs)
    mid = len(s) // 2
    return s[mid]
