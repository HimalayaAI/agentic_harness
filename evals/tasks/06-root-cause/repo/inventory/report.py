from inventory.loader import load


def total_units(rows):
    return sum(r["qty"] for r in rows)


def stock_value(rows):
    return round(sum(r["qty"] * r["price"] for r in rows), 2)


def summary(text):
    rows = load(text)
    return f"{len(rows)} items, {total_units(rows)} units, value {stock_value(rows):.2f}"
