from django.views import View as BaseView


def total(xs):
    return sum(_tax(x) for x in xs)


def _tax(x):
    return x


def discount(x):
    """Nothing calls this: dead."""
    return x


class Cart:
    def __init__(self):
        self.items = []

    def add(self, item):
        self.items.append(item)

    def unused(self):
        return "dead"

    def __len__(self):
        return len(self.items)

    @property
    def size(self):
        return len(self.items)


class View(BaseView):
    def get(self, request):
        return "the framework calls this"
