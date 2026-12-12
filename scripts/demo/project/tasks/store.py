"""Reading and writing the task list."""

import json

from tasks.config import store_path


def load() -> list[dict]:
    path = store_path()
    if not path.exists():
        return []
    return json.loads(path.read_text())


def save(tasks: list[dict]) -> None:
    store_path().write_text(json.dumps(tasks, indent=2))


def add(title: str) -> dict:
    tasks = load()
    task = {"id": len(tasks) + 1, "title": title, "done": False}
    save(tasks + [task])
    return task
