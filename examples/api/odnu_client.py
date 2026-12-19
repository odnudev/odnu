"""A small client for Odnu's protocol, with the Python standard library alone.

Odnu's server speaks JSON-RPC 2.0, one JSON object per line, on a Unix socket. The
TUI and the CLI use it and nothing else, so anything they do, a program can do too.
Copy this file into your project, or import it from here:

    from odnu_client import Odnu

    odnu = Odnu()                       # this machine's server, started if need be
    print(odnu.call("hello")["version"])

docs/PROTOCOL.md (https://odnu.dev/docs/protocol.html) has every method and field.
"""

import json
import os
import socket
import subprocess

# The protocol this client speaks. A server that speaks another could answer in ways
# this client misreads, so it stops there (the protocol's compatibility rules).
PROTOCOL = 1


class OdnuError(Exception):
    """An error the server answered with. `code` is the protocol's error code: 1 no
    such terminal, 2 not running, 3 spawn failed, 4 server stopping, 5 merge refused,
    -32602 invalid params, -32601 unknown method."""

    def __init__(self, code, message):
        super().__init__(f"{message} (code {code})")
        self.code = code


def socket_path(session="default"):
    """Where the server for `session` listens, found as Odnu finds it."""
    if session == "default" and os.environ.get("ODNU_SOCKET"):
        return os.environ["ODNU_SOCKET"]
    if os.environ.get("ODNU_RUNTIME_DIR"):
        folder = os.environ["ODNU_RUNTIME_DIR"]
    elif os.environ.get("XDG_RUNTIME_DIR"):
        folder = os.path.join(os.environ["XDG_RUNTIME_DIR"], "odnu")
    else:
        tmp = os.environ.get("TMPDIR") or "/tmp"
        folder = os.path.join(tmp, f"odnu-{os.getuid()}")
    return os.path.join(folder, f"{session}.sock")


class Odnu:
    """One connection to an Odnu server.

    Odnu() talks to this machine's server, starting it with `odnu server start` if
    it isn't running. Odnu(session="work") talks to another session's server.
    Odnu(command=["ssh", "box", "odnu", "connect"]) talks to whatever server that
    command connects its standard input and output to, here another machine's.
    """

    def __init__(self, session="default", command=None):
        self._last_id = 0
        self._held = []  # notifications that came while a call waited for its answer
        if command:
            self._proc = subprocess.Popen(
                command, stdin=subprocess.PIPE, stdout=subprocess.PIPE
            )
            self._reader, self._writer = self._proc.stdout, self._proc.stdin
        else:
            self._proc = None
            path = socket_path(session)
            try:
                sock = _connect(path)
            except OSError:
                subprocess.run(
                    ["odnu", "--session", session, "server", "start"],
                    check=True,
                    stdout=subprocess.DEVNULL,
                )
                sock = _connect(path)
            self._reader, self._writer = sock.makefile("rb"), sock.makefile("wb")
        self.server = self.call("hello", client="odnu_client.py")
        if self.server.get("protocol") != PROTOCOL:
            raise OdnuError(
                None,
                f"the server speaks protocol {self.server.get('protocol')}, "
                f"this client {PROTOCOL}",
            )

    def call(self, method, **params):
        """Ask the server, and return its answer's result. Raise OdnuError if it
        answers with an error. A parameter that is a Python word, such as `from`, goes
        in as **{"from": ...}."""
        self._last_id += 1
        ask = {"jsonrpc": "2.0", "id": self._last_id, "method": method}
        if params:
            ask["params"] = params
        self._writer.write(json.dumps(ask).encode() + b"\n")
        self._writer.flush()
        while True:
            message = self._read()
            if "method" in message:
                self._held.append(message)
            elif message.get("id") == self._last_id:
                if "error" in message:
                    error = message["error"]
                    raise OdnuError(error.get("code"), error.get("message", ""))
                return message.get("result")

    def notifications(self):
        """The server's notifications, as (method, params), one at a time as they
        come: for instance `event` after `events.subscribe`. It waits for the next."""
        while True:
            while self._held:
                message = self._held.pop(0)
                yield message["method"], message.get("params", {})
            message = self._read()
            if "method" in message:
                yield message["method"], message.get("params", {})

    def close(self):
        self._writer.close()
        self._reader.close()
        if self._proc:
            self._proc.wait()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def _read(self):
        line = self._reader.readline()
        if not line:
            raise ConnectionError("the Odnu server closed the connection")
        return json.loads(line)


def _connect(path):
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.connect(path)
    except OSError:
        sock.close()
        raise
    return sock
