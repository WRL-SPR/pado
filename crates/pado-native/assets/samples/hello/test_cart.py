import unittest

from cart import receipt, total


class TotalTest(unittest.TestCase):
    def test_adds_prices_and_the_largest_fee(self):
        items = [
            {"name": "apple", "price": 1200, "qty": 2, "fee": 3000},
            {"name": "milk", "price": 2500, "qty": 1, "fee": 2500},
        ]
        self.assertEqual(total(items), 1200 * 2 + 2500 + 3000)

    def test_receipt_ends_with_the_total(self):
        items = [{"name": "bread", "price": 3000, "qty": 1, "fee": 0}]
        self.assertEqual(receipt(items).splitlines()[-1], "total: 3000")


if __name__ == "__main__":
    unittest.main()
