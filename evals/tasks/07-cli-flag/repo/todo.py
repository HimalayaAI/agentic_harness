"""Tiny todo list stored as JSON lines: {"text": ..., "done": bool}."""
import argparse
import json
import sys

DB = "todos.jsonl"


def read_all(path=DB):
    try:
        with open(path) as f:
            return [json.loads(l) for l in f if l.strip()]
    except FileNotFoundError:
        return []


def add(text, path=DB):
    with open(path, "a") as f:
        f.write(json.dumps({"text": text, "done": False}) + "\n")


def render(items):
    return "\n".join(f"[{'x' if i['done'] else ' '}] {i['text']}" for i in items)


def main(argv=None):
    p = argparse.ArgumentParser(prog="todo")
    sub = p.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("add")
    a.add_argument("text")
    sub.add_parser("list")
    args = p.parse_args(argv)
    if args.cmd == "add":
        add(args.text)
    elif args.cmd == "list":
        out = render(read_all())
        if out:
            print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
