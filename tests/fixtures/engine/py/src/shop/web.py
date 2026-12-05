from fastapi import FastAPI

app = FastAPI()


@app.get("/")
def home():
    return "registered by a decorator"


def helper_unused():
    return "dead"
