"""Parse stock records from CSV text: name,quantity,unit_price."""


def parse_line(line):
    name, qty, price = [p.strip() for p in line.split(",")]
    return {"name": name, "qty": qty, "price": float(price)}


def load(text):
    rows = []
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        rows.append(parse_line(line))
    return rows
