"""The phone's page as a thumb uses it, in Chromium and in WebKit, Safari's engine.

Each test has an Odnu server of its own, in folders of its own, with stand-in agents, and
a phone-sized browser that came in with a code. A test waits for what it expects to see,
never for a time.

    pip install --require-hashes -r tests/phone/requirements.txt
    playwright install --with-deps chromium webkit
    python3 tests/phone/browsers.py                     every test, in both
    python3 tests/phone/browsers.py InWebKit -k undo    some of them, in one

It tests target/release/odnu, or the program that ODNU names.
"""

import json
import os
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

REPO = Path(__file__).resolve().parents[2]
ODNU = os.environ.get("ODNU") or str(REPO / "target/release/odnu")
AGENT = ["python3", str(REPO / "examples/fake-claude.py")]
PAGER = ["python3", str(REPO / "tests/phone/pager.py")]
SECONDS = 20  # as long as a test waits for what it expects
expect.set_options(timeout=SECONDS * 1000)

ANDROID = (
    "Mozilla/5.0 (Linux; Android 14; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) "
    "Chrome/142.0.0.0 Mobile Safari/537.36"
)


def eventually(what, probe):
    """What `probe` gives once it gives something."""
    end = time.monotonic() + SECONDS
    while True:
        got = probe()
        if got:
            return got
        if time.monotonic() > end:
            raise AssertionError(f"never: {what} (last: {got!r})")
        time.sleep(0.05)


class Odnu:
    """A server in folders of its own, and a small repository for its agents."""

    def __init__(self):
        self.dir = Path(tempfile.mkdtemp(prefix="odnu-page-"))
        self.app = self.dir / "app"
        self.app.mkdir()
        (self.dir / "config.toml").write_text(
            '[review]\nkeep = "you"\n[notify]\ndesktop = false\n'
        )
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("ODNU")}
        self.env.update(
            ODNU_RUNTIME_DIR=f"{self.dir}/run",
            ODNU_STATE_DIR=f"{self.dir}/state",
            ODNU_CONFIG=f"{self.dir}/config.toml",
            CLAUDE_CONFIG_DIR=f"{self.dir}/claude",
            FAKE_AGENT_STEP="0.05",
            SHELL="/bin/sh",
            PS1="$ ",
        )
        git = [
            "git",
            "-C",
            str(self.app),
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
        ]
        (self.app / "README").write_text("app\n")
        for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "init"]):
            subprocess.run([*git, *args], check=True)
        self("server", "start")
        port = self.rpc("phone.on", port=0)["port"]
        self.url = f"http://localhost:{port}"

    def __call__(self, *args):
        r = subprocess.run(
            [ODNU, *args], env=self.env, capture_output=True, text=True, check=False
        )
        if r.returncode:
            raise AssertionError(f"odnu {' '.join(args)}: {r.stderr}")
        return r.stdout

    def rpc(self, method, **params):
        with socket.socket(socket.AF_UNIX) as s:
            s.connect(f"{self.dir}/run/default.sock")
            call = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
            s.sendall(json.dumps(call).encode() + b"\n")
            answer = json.loads(s.makefile().readline())
        if "error" in answer:
            raise AssertionError(f"{method}: {answer['error']}")
        return answer["result"]

    def run(self, name, *argv, cwd=None, options=()):
        """Start a program, and give its terminal's id."""
        started = self(
            *("run", "--bg", "--name", name, "--cwd", str(cwd or self.app)),
            *(*options, "--", *argv),
        )
        return started.split()[0]

    def agent(self, name, *options):
        t = self.run(name, *AGENT, options=options)
        eventually(f"{name} to be ready", lambda: self.get(t)["summary"] == "idle")
        return t

    def get(self, t):
        return self.rpc("terminal.get", id=t)

    def task(self, t, words, does):
        """Have an agent take a whole turn. It `does` it once the turn's start is recorded,
        as a real one begins by reading."""
        gate = self.dir / f"gate-{time.monotonic_ns()}"

        def last(field):
            return (self.rpc("turns.list", id=t) or [{}])[-1].get(field)

        self("send", t, f"{words} [await {gate}] {does}")
        eventually("the turn's start", lambda: last("base"))
        gate.touch()
        eventually("the turn's end", lambda: last("review") not in (None, "open"))

    def report(self, t, state, **more):
        self.rpc("status.report", id=t, source="test", state=state, **more)

    def close(self):
        subprocess.run(
            [ODNU, "server", "stop", "--kill"],
            env=self.env,
            capture_output=True,
            check=False,
        )
        shutil.rmtree(self.dir, ignore_errors=True)


class PushService:
    """What a browser's maker has for messages to its phones. It answers `status`."""

    def __init__(self, status=201):
        service = self
        self.came = []
        self.status = status

        class Takes(BaseHTTPRequestHandler):
            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                service.came.append(self.path)
                self.send_response(service.status)
                self.end_headers()

            def log_message(self, *_):
                pass

        self.http = HTTPServer(("127.0.0.1", 0), Takes)
        self.url = f"http://127.0.0.1:{self.http.server_port}"
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def close(self):
        self.http.shutdown()
        self.http.server_close()


# A browser's push manager, with an address at the test's own service: a real one needs
# its maker's. A new subscription has a new address, as a real one has.
PUSH_MANAGER = """(service) => {
  let to = null, n = 0;
  const words = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=/g, '');
  const manager = {
    getSubscription: async () => to,
    subscribe: async ({ applicationServerKey }) => {
      const pair = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
      const p256dh = words(await crypto.subtle.exportKey('raw', pair.publicKey));
      const said = { endpoint: `${service}/${++n}`, keys: { p256dh, auth: words(crypto.getRandomValues(new Uint8Array(16))) } };
      to = {
        endpoint: said.endpoint,
        options: { applicationServerKey: applicationServerKey.buffer },
        toJSON: () => said,
        unsubscribe: async () => ((to = null), true),
      };
      return to;
    },
  };
  Object.defineProperty(ServiceWorkerRegistration.prototype, 'pushManager', { get: () => manager });
}"""


class Page:
    """What is the same in every browser."""

    @classmethod
    def setUpClass(cls):
        play = sync_playwright().start()
        cls.addClassCleanup(play.stop)
        cls.browser, cls.user_agent = cls.start(play)
        cls.addClassCleanup(cls.browser.close)

    def setUp(self):
        self.odnu = Odnu()
        self.addCleanup(self.odnu.close)
        self.context = self.browser.new_context(
            viewport={"width": 393, "height": 851},
            device_scale_factor=2,
            is_mobile=True,
            has_touch=True,
            user_agent=self.user_agent,
        )
        self.addCleanup(self.context.close)
        self.page = self.context.new_page()
        self.wrong = []
        self.page.on("pageerror", lambda e: self.wrong.append(f"error: {e}"))
        self.page.on(
            "dialog", lambda d: (self.wrong.append(f"dialog: {d.message}"), d.dismiss())
        )
        self.page.on("console", self.heard)

    def heard(self, m):
        if "Content Security Policy" in m.text or "Refused to" in m.text:
            self.wrong.append(m.text)

    def tearDown(self):
        result = self._outcome.result
        if any(test is self for test, _ in [*result.errors, *result.failures]):
            print(
                f"\n{self.id()}, at {self.page.url}:\n{self.page.locator('#app').inner_text()}\n"
            )
        self.assertEqual(self.wrong, [], "the page's own mistakes")

    def enter(self):
        """Come in with a code, as a phone that scanned it."""
        self.page.goto(f"{self.odnu.url}/#pair={self.odnu.rpc('phone.pair')['code']}")
        self.page.get_by_role("button", name="Pair this phone").tap()
        expect(self.page.locator("button.where")).to_be_visible()

    def go(self, to):
        self.page.evaluate("(to) => { location.hash = to; }", to)

    def tap(self, name, within=None):
        (within or self.page).get_by_role("button", name=name, exact=True).tap()

    def says(self, words):
        expect(self.page.locator("#said")).to_contain_text(words)

    def screen(self):
        return self.page.locator(".screen")

    def first_line(self):
        """Where a terminal's first line stands on the page, and how tall it is."""
        return self.page.evaluate("""() => {
            const r = document.querySelector('.line').getBoundingClientRect();
            return [r.top, r.height];
        }""")

    def write(self, words):
        """Write in the box under a terminal, and send it."""
        self.page.get_by_role("textbox", name="Message").fill(words)
        self.tap("Send")

    def test_a_code_lets_a_phone_in_and_unpaired_it_is_out(self):
        page, odnu = self.page, self.odnu
        code = odnu.rpc("phone.pair")["code"]
        page.goto(odnu.url)
        page.locator("input.code").fill("aaaa-aaaa")
        self.tap("Pair this phone")
        expect(page.locator(".wrong")).to_have_text(
            "That isn't the code on the computer."
        )
        page.locator("input.code").fill(code)
        self.tap("Pair this phone")
        expect(page.locator("h1")).to_have_text("Nothing runs here yet")

        def ids():
            return [p["id"] for p in odnu.rpc("phone.status")["phones"]]

        first = ids()
        # With another code it is in at once, as the phone it was, and the code is spent.
        code = odnu.rpc("phone.pair")["code"]
        page.goto("about:blank")
        page.goto(f"{odnu.url}/#pair={code}")
        expect(page.locator("button.where")).to_be_visible()
        self.assertNotIn("pair", page.url)
        self.assertIsNone(odnu.rpc("phone.status")["pairing"])
        self.assertEqual(ids(), first)
        odnu("phone", "unpair", "--all")
        expect(page.locator("input.code")).to_be_visible()
        expect(page.locator("#app")).to_contain_text("isn't paired")

    def test_a_turn_is_undone_redone_and_kept(self):
        page, odnu = self.page, self.odnu
        file = odnu.app / "mute.py"
        odnu.task(
            odnu.agent("claude"), "Let people mute it", "[write mute.py: MUTED = 1]"
        )
        self.enter()
        page.get_by_role("link", name=re.compile("Turns")).tap()
        waits = page.locator("li.turn", has_text="Let people mute it")
        self.tap("Undo", waits)
        self.says("Undone")
        self.assertFalse(file.exists())
        part = page.locator("section.part")
        self.tap("Redo", part.filter(has_text="Undone lately"))
        self.says("Redone")
        self.assertTrue(file.exists())
        expect(part.filter(has_text="Kept lately")).to_contain_text(
            "Let people mute it"
        )
        # On its own page, over a change made since: it asks before.
        file.write_text("mine\n")
        part.locator("a").first.tap()
        foot, asks = page.locator(".foot"), page.locator("dialog[open]")
        self.tap("Undo", foot)
        expect(asks).to_contain_text("Changed since that turn: mute.py")
        self.tap("Not now", asks)
        expect(asks).to_have_count(0)
        self.assertEqual(file.read_text(), "mine\n")
        self.tap("Undo", foot)
        self.tap("Undo anyway", asks)
        expect(foot).to_contain_text("Undone")
        self.assertFalse(file.exists())
        self.tap("Redo", foot)
        expect(foot).to_contain_text("Kept")
        self.assertEqual(file.read_text(), "MUTED = 1\n")

    def test_a_turn_in_a_worktree_goes_by_its_project(self):
        page, odnu = self.page, self.odnu
        own = odnu.agent("copy", "--worktree")
        odnu.task(own, "Say hello", "[write hello.py: print(1)]")
        self.enter()
        self.go("#/turns")
        card = page.locator("li.turn", has_text="Say hello")
        expect(card).to_contain_text("copy · app · waits for you")
        card.locator("a").first.tap()
        expect(page.locator("header.bar")).to_contain_text("copy · app")

    def test_an_undo_beside_an_agent_at_work_asks_first(self):
        page, odnu = self.page, self.odnu
        odnu.task(odnu.agent("claude"), "Say hello", "[write hello.py: print(1)]")
        other = odnu.agent("codex")
        odnu("send", "codex", f"Hold on [await {odnu.dir}/go]")
        eventually("the other to work", lambda: odnu.get(other)["summary"] == "working")
        self.enter()
        self.go("#/turns")
        self.tap("Undo", page.locator("li.turn", has_text="Say hello"))
        asks = page.locator("dialog[open]")
        expect(asks).to_contain_text("codex is working in the same folder right now")
        self.tap("Not now", asks)
        self.assertTrue((odnu.app / "hello.py").exists())

    def test_what_programs_say_is_only_ever_text(self):
        page, odnu = self.page, self.odnu
        evil = "<img src=x onerror=alert(1)>"
        t = odnu.agent("claude")
        odnu("rename", t, evil)
        odnu.task(t, evil, f"[write evil.html: {evil}] `echo '{evil}'`")
        shell = odnu.run("shell", "sh")
        odnu("send", shell, "--", f"echo '{evil}'")
        self.enter()
        expect(page.locator(".row b", has_text=evil)).to_be_visible()
        self.go(f"#/t/{shell}")
        expect(page.locator(".line", has_text=re.compile("^<img"))).to_be_visible()
        self.go(f"#/turn/{t}/1")
        expect(page.locator(".asked")).to_contain_text(evil)
        page.locator("summary", has_text="evil.html").tap()
        expect(page.locator(".diff .add")).to_have_text(f"+{evil}")
        self.assertEqual(page.locator("#app img").count(), 0)

    def test_a_shell_started_here_takes_what_is_typed_in_order(self):
        page, odnu = self.page, self.odnu
        odnu.agent("claude")
        self.enter()
        page.get_by_role("link", name="New").tap()
        page.locator("label", has_text="A shell").tap()
        self.tap("Start it")
        expect(page.locator(".line").first).to_be_visible()
        t = page.url.rsplit("/", 1)[1]
        self.assertEqual(odnu.get(t)["cwd"], str(odnu.app))
        self.write("cat")
        eventually("cat to run", lambda: "cat" in odnu("read", t))
        for digit in "1234123412":
            self.tap(digit, page.locator(".keys"))
        expect(self.screen()).to_contain_text("1234123412")
        # The keys leave the keyboard as it is, up or down.
        focus = "document.activeElement.tagName"
        page.get_by_role("textbox", name="Message").tap()
        self.tap("Tab", page.locator(".keys"))
        self.assertEqual(page.evaluate(focus), "TEXTAREA")
        self.screen().tap(position={"x": 300, "y": 300})
        eventually("the keyboard to go", lambda: page.evaluate(focus) != "TEXTAREA")
        self.tap("Ctrl-C", page.locator(".keys"))
        # A lot of it goes by, and the page keeps to the end, with a part of it.
        self.write("seq 1 20000; echo and that was all")
        expect(self.screen()).to_contain_text("20000and that was all")
        below = """() => {
            const s = document.querySelector('.screen');
            return s.scrollHeight - s.scrollTop - s.clientHeight;
        }"""
        eventually("the end to show", lambda: page.evaluate(below) < 3)
        self.assertLess(page.locator(".line").count(), 520)
        # Scrolled back, it stays where you read.
        page.evaluate("document.querySelector('.screen').scrollTop = 200")
        odnu("send", t, "--", "echo one more line")
        expect(self.screen()).to_contain_text(
            re.compile("one more line.*one more line", re.DOTALL)
        )
        self.assertLess(
            page.evaluate("document.querySelector('.screen').scrollTop"), 300
        )

    def test_a_link_that_wraps_is_whole_and_a_draft_stays(self):
        page, odnu = self.page, self.odnu
        url = "https://example.com/authorize?code=true&client_id=9d1c250a-e61b-44d9&scope=org"
        shell = odnu.run("shell", "sh")
        self.enter()
        self.go(f"#/t/{shell}")
        self.write(f"clear; echo 'Open {url} to sign in.'")
        expect(self.screen()).to_contain_text("sign in.")
        page.get_by_role("textbox", name="Message").fill("half a thought")
        self.tap("More")
        expect(page.locator(f"dialog .links a[href='{url}']")).to_have_count(1)
        page.keyboard.press("Escape")
        self.go("#/")
        expect(page.locator("h1")).to_be_visible()
        self.go(f"#/t/{shell}")
        expect(page.get_by_role("textbox", name="Message")).to_have_value(
            "half a thought"
        )

    def test_one_that_ended_says_so_is_folded_away_and_starts_again(self):
        page, odnu = self.page, self.odnu
        odnu.agent("claude")
        shell = odnu.run("shell", "sh")
        self.enter()
        self.go(f"#/t/{shell}")
        self.write("exit")
        rest = page.locator(".rest")
        expect(rest).to_contain_text("It isn't running.")
        expect(page.locator(".say")).to_be_hidden()
        self.go("#/")
        folded = page.locator("details.old")
        expect(folded.locator("summary")).to_have_text("1 stopped")
        expect(folded.locator(".row")).to_be_hidden()
        folded.locator("summary").tap()
        # Unfolded it stays, through what changes on the board.
        odnu.report("claude", "error", msg="It broke")
        expect(page.locator(".need")).to_contain_text("It broke")
        folded.locator(".row").tap()
        self.tap("Start it again")
        expect(page.locator(".say")).to_be_visible()
        self.assertEqual(odnu.get(shell)["life"], "running")

    def test_an_agent_in_a_window_of_its_own_is_read_here_and_typed_to_there(self):
        page, odnu = self.page, self.odnu
        agent = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: (agent.kill(), agent.wait()))

        def says(event, **more):
            who = {"app": "claude-code", "name": "claude", "pid": agent.pid}
            return odnu.rpc(
                "agent.event", event=event, cwd=str(odnu.app), **who, **more
            )

        t = says("prompt", text="Tidy up", turn="p1")["terminal"]
        says("blocked", kind="permission", text="Bash: rm notes", turn="p1")
        self.enter()
        expect(page.locator(".need")).to_contain_text("Bash: rm notes")
        self.go(f"#/t/{t}")
        expect(page.locator(".rest")).to_contain_text("type to it there")
        expect(self.screen()).to_contain_text("> Tidy up")
        for part in (".say", ".keys", ".rest button"):
            expect(page.locator(part)).to_be_hidden()

    def test_a_folder_that_is_not_there_is_said(self):
        page, odnu = self.page, self.odnu
        odnu.agent("claude")
        self.enter()
        self.go("#/new")
        expect(page.locator("label", has_text="app").locator("input")).to_be_checked()
        page.locator("label", has_text="A shell").tap()
        folder = page.get_by_role("textbox", name="The folder")
        folder.tap()
        expect(
            page.locator("label", has_text="Another folder").locator(
                "input[type=radio]"
            )
        ).to_be_checked()
        folder.fill(f"{odnu.dir}/nowhere")
        self.tap("Start it")
        self.says(f"There is no folder {odnu.dir}/nowhere on the computer.")
        (odnu.dir / "other place").mkdir()
        folder.fill(f"{odnu.dir}/other place")
        self.tap("Start it")
        expect(page.locator(".line").first).to_be_visible()
        started = odnu.get(page.url.rsplit("/", 1)[1])
        self.assertEqual(started["cwd"], f"{odnu.dir}/other place")

    def test_a_terminal_has_the_phones_size_while_the_phone_shows_it(self):
        page, odnu = self.page, self.odnu
        t = odnu.run("story", *PAGER)
        self.enter()
        me = odnu.rpc("phone.status")["phones"][0]["name"]

        def size():
            now = odnu.get(t)
            return now["cols"], now["rows"], now.get("lent_to")

        def has(what, want):
            eventually(f"{what} (it is {size()})", lambda: size() == want)

        own = size()
        page.evaluate("""() => {
            window.widest = 0;
            new MutationObserver(() => {
                for (const l of document.querySelectorAll('.line')) {
                    window.widest = Math.max(window.widest, l.textContent.trimEnd().length);
                }
            }).observe(document.body, { subtree: true, childList: true });
        }""")
        self.go(f"#/t/{t}")
        mine = eventually(
            "the phone's size", lambda: size() if size()[2] == me else None
        )
        self.assertLess(mine[0], 60)
        expect(self.screen()).to_contain_text(f"{mine[0]}x{mine[1]}")
        self.assertLessEqual(page.evaluate("window.widest"), mine[0], "wider at first")
        # Put away, it goes back at once; taken up again, it comes back.
        see = """(as) => {
            Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => as });
            document.dispatchEvent(new Event('visibilitychange'));
        }"""
        page.evaluate(see, "hidden")
        has("the computer's size", own)
        page.evaluate(see, "visible")
        has("the phone's again", mine)
        # Used on the computer meanwhile, until it is touched here.
        odnu.rpc("terminal.resize", id=t, rows=40, cols=120)
        expect(self.screen()).to_contain_text("120x40")
        self.screen().tap(position={"x": 100, "y": 200})
        has("the phone's, touched", mine)
        # On its side, and with larger letters.
        page.set_viewport_size({"width": 851, "height": 393})
        page.evaluate("window.dispatchEvent(new Event('orientationchange'))")
        eventually("a wide one", lambda: size()[0] > 100 and size()[2] == me)
        page.set_viewport_size({"width": 393, "height": 851})
        page.evaluate("window.dispatchEvent(new Event('orientationchange'))")
        has("the phone's, upright", mine)
        self.tap("More")
        self.tap("Bigger text")
        eventually(
            "fewer, larger letters", lambda: size()[0] < mine[0] and size()[2] == me
        )
        # Left, it has the size that the computer gave it last.
        self.go("#/")
        has("the computer's size, left", (120, 40, None))
        self.go(f"#/t/{t}")
        eventually("the phone's, opened again", lambda: size()[2] == me)
        self.page.close()
        has("the computer's size, the page closed", (120, 40, None))
        self.page = self.context.new_page()

    def test_a_finger_turns_the_wheel_of_a_program_that_fills_the_screen(self):
        page, odnu = self.page, self.odnu
        t = odnu.run("story", *PAGER)
        self.enter()
        self.go(f"#/t/{t}")
        expect(page.locator(".screen[data-reel]")).to_be_visible()
        eventually("the phone's size", lambda: odnu.get(t).get("lent_to"))
        now = odnu.get(t)
        expect(self.screen()).to_contain_text(f"{now['cols']}x{now['rows']}")

        def first():
            return int(
                re.match(r"line (\d+)", page.locator(".line").first.inner_text())[1]
            )

        top, tall = self.first_line()
        start = first()

        def went(pixels):
            lines = pixels / tall
            eventually(
                f"{lines:.0f} lines back", lambda: abs(start - first() - lines) <= 2.5
            )

        # Down it goes back, up it goes on, as far in all as the finger does.
        self.drag(300)
        went(300)
        self.drag(400)
        went(700)
        self.drag(-200)
        went(500)
        self.assertAlmostEqual(
            self.first_line()[0], top, delta=1, msg="the lines stay put"
        )
        # Ended, the page scrolls as any does.
        odnu.rpc("terminal.send", id=t, text="q")
        expect(page.locator(".rest")).to_be_visible()
        expect(page.locator(".screen[data-reel]")).to_have_count(0)

    def test_the_computer_goes_away_and_comes_back(self):
        page, odnu = self.page, self.odnu
        shell = odnu.run("shell", "sh")
        self.enter()
        expect(page.locator(".row")).to_be_visible()
        odnu("server", "stop")
        expect(page.locator(".away")).to_contain_text("Can't reach")
        odnu("server", "start")
        expect(page.locator(".away")).to_have_count(0)
        # So does a terminal that is open through an upgrade.
        self.go(f"#/t/{shell}")
        expect(page.locator(".line").first).to_be_visible()
        odnu("server", "stop")
        odnu("server", "start")
        odnu("send", shell, "--", "echo still here")
        expect(self.screen()).to_contain_text(
            re.compile("still here.*still here", re.DOTALL)
        )

    def test_it_opens_with_the_computer_off_and_says_so(self):
        page, odnu = self.page, self.odnu
        odnu.run("shell", "sh")
        self.enter()
        page.evaluate("navigator.serviceWorker.ready.then(() => true)")
        # Its files are kept once the worker has them all.
        kept = "caches.open('odnu-shell').then((c) => c.keys()).then((k) => k.length)"
        eventually("the page's files to be kept", lambda: page.evaluate(kept) >= 9)
        odnu("server", "stop")
        page.goto(odnu.url)
        expect(page.locator("h1")).to_contain_text("Can't reach")
        odnu("server", "start")
        expect(page.locator(".row")).to_be_visible()

    def test_another_that_needs_you_says_so_wherever_you_are(self):
        page, odnu = self.page, self.odnu
        me, other = odnu.agent("claude"), odnu.agent("codex")
        self.enter()
        nudge = page.locator(".nudge")
        # On Now it is in the list, and nothing covers that.
        odnu.report(other, "blocked", msg="On Now")
        expect(page.locator(".needs .need")).to_contain_text("On Now")
        self.assertEqual(nudge.count(), 0)
        odnu.report(other, "working")
        self.go(f"#/t/{me}")
        expect(page.locator(".line").first).to_be_visible()
        odnu.report(other, "blocked", kind="question", msg="Which of the two?")
        expect(nudge).to_contain_text("Which of the two?")
        nudge.locator("a").tap()
        expect(page.locator(".asks")).to_have_text("Which of the two?")
        self.assertEqual(nudge.count(), 0)
        # In its own terminal nothing covers it either, and elsewhere it goes by itself.
        odnu.report(other, "working")
        odnu.report(other, "blocked", msg="And here?")
        expect(page.locator(".asks")).to_have_text("And here?")
        self.assertEqual(nudge.count(), 0)
        odnu.report(other, "working")
        self.go("#/turns")
        odnu.report(other, "error", msg="It broke")
        expect(nudge).to_contain_text("It broke")
        expect(nudge).to_have_count(0)

    def test_a_reviewer_that_stopped_is_said_and_started_again(self):
        page, odnu = self.page, self.odnu
        started = subprocess.run(
            [ODNU, "reviewer", "--start", "--", *AGENT],
            env=odnu.env,
            cwd=odnu.app,
            capture_output=True,
            text=True,
            check=True,
        )
        reviewer = started.stdout.split()[0]
        self.enter()
        self.go("#/turns")
        expect(page.locator("h1")).to_have_text("No turn waits for you")
        expect(page.locator(".off")).to_have_count(0)
        odnu("kill", reviewer)
        expect(page.locator(".off")).to_contain_text("so nothing in app is reviewed")
        self.tap("Start it again")
        expect(page.locator(".off")).to_have_count(0)
        self.assertEqual(odnu.get(reviewer)["life"], "running")


class InChromium(Page, unittest.TestCase):
    @staticmethod
    def start(play):
        # The whole of it, without a window: the small one made for tests has no
        # notifications.
        return play.chromium.launch(channel="chromium"), ANDROID

    def drag(self, by):
        """Down the screen by so many pixels, or up, and lift the finger without a throw."""
        finger = self.context.new_cdp_session(self.page)
        y, steps = (130 if by > 0 else 690), 30

        def touch(kind, *at):
            points = [{"x": 190, "y": y} for y in at]
            finger.send(
                "Input.dispatchTouchEvent", {"type": kind, "touchPoints": points}
            )

        touch("touchStart", y)
        for n in range(1, steps + 1):
            touch("touchMove", y + by * n / steps)
        for _ in range(12):  # held still, it has no speed left to go on with
            time.sleep(0.02)
            touch("touchMove", y + by)
        touch("touchEnd")

    def test_notifications_are_turned_on_tried_and_turned_off(self):
        page, odnu = self.page, self.odnu
        service = PushService()
        self.addCleanup(service.close)
        self.context.grant_permissions(["notifications"], origin=odnu.url)
        page.add_init_script(f"({PUSH_MANAGER})({json.dumps(service.url)})")

        def notified():
            return odnu.rpc("phone.status")["phones"][0]["notified"]

        self.enter()
        offer = page.locator(".offer", has_text="Have this phone buzz")
        # One that can't be sent turns nothing on, and says why.
        service.status = 403
        self.tap("Turn on", offer)
        self.says("The push service answered 403")
        self.assertFalse(notified())
        service.status = 201
        self.tap("Turn on", offer)
        self.says("One is on its way")
        expect(offer).to_have_count(0)
        self.assertTrue(notified())
        self.assertEqual(service.came, ["/1", "/2"], "at a new address each time")
        page.locator("button.where").tap()
        told = page.locator(".told")
        expect(told).to_contain_text(
            "This phone buzzes when an agent needs you "
            "and nobody has typed at the computer for 2 minutes."
        )
        self.tap("Try it", told)
        eventually("another", lambda: service.came[2:] == ["/2"])
        self.tap("Turn off", told)
        expect(told).to_contain_text("This phone can buzz")
        self.assertFalse(notified())
        # Turned off, it isn't offered again.
        self.go("#/")
        expect(page.locator("button.where")).to_be_visible()
        expect(offer).to_have_count(0)


class InWebKit(Page, unittest.TestCase):
    @staticmethod
    def start(play):
        return play.webkit.launch(), play.devices["iPhone 15"]["user_agent"]

    def drag(self, by):
        """WebKit takes no touches from a test: what one does to the page, all at once."""
        self.page.evaluate(
            "(by) => { document.querySelector('.screen').scrollTop -= by; }", by
        )

    def test_in_safari_notifications_take_the_app_on_the_home_screen(self):
        self.enter()
        self.page.locator("button.where").tap()
        expect(self.page.locator(".told")).to_contain_text(
            "open Odnu from the Home Screen"
        )


if __name__ == "__main__":
    unittest.main()
