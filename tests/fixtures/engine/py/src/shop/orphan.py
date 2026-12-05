import yaml


def lonely():
    return yaml.safe_dump({"nobody": "imports this module"})
