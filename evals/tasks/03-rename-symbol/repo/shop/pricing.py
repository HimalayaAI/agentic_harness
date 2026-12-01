def calc_total(items, tax=0.13):
    """Sum price*qty and add tax (13% VAT by default)."""
    subtotal = sum(p * q for p, q in items)
    return round(subtotal * (1 + tax), 2)
