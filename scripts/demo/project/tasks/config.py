"""Where the task list lives."""

import os
from pathlib import Path


def store_path() -> Path:
    """The file the tasks are kept in: $TASKS_FILE, else ~/.tasks.json."""
    return Path(os.environ.get("TASKS_FILE", Path.home() / ".tasks.json"))
