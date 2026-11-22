from cart import receipt

if __name__ == "__main__":
    basket = [
        {"name": "apple", "price": 1200, "qty": 2, "fee": 3000},
        {"name": "milk", "price": 2500, "qty": 1, "fee": 2500},
    ]
    print(receipt(basket))
    # An empty cart breaks total(): try asking the agent to fix it.
    print(receipt([]))
