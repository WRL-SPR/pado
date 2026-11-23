"""A tiny shopping cart, for trying Pado's first turn on."""


def total(items):
    """What the cart costs: each item's price times how many, plus the largest delivery fee."""
    fee = max(item["fee"] for item in items)
    return sum(item["price"] * item["qty"] for item in items) + fee


def receipt(items):
    """One line per item, then the total."""
    lines = [f"{item['name']} x{item['qty']}: {item['price'] * item['qty']}" for item in items]
    lines.append(f"total: {total(items)}")
    return "\n".join(lines)
