from shop import web
from shop.pricing import Cart, View, total

CONFIG = {"receipt_task": "shop.tasks.send_receipt"}


def main():
    cart = Cart()
    cart.add(1)
    print(total([1, 2]), cart.size, len(cart), web.app, CONFIG, View)
