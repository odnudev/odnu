"""tasks: a small to-do list for the terminal."""

import sys

from tasks import store


def main(argv: list[str]) -> int:
    if argv[:1] == ["add"]:
        task = store.add(" ".join(argv[1:]))
        print(f"added {task['id']}: {task['title']}")
    else:
        for task in store.load():
            mark = "x" if task["done"] else " "
            print(f"[{mark}] {task['id']} {task['title']}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
