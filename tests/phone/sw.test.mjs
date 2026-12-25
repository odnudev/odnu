// What the phone's page shows of a message from Odnu while it isn't open, and what a tap
// on it does: `node --test tests/phone/sw.test.mjs`.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const SOURCE = readFileSync(new URL("../../src/phone/page/sw.js", import.meta.url), "utf8");
const CHROME = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Mobile Safari/537.36";
const SAFARI = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const QUESTION = { title: "claude in app has a question", body: "Which one?", id: "t3", at_ms: 1_000 };

/** The page's worker in a browser with these windows of Odnu's open. */
function worker(userAgent, ...windows) {
  const heard = {};
  const shown = [];
  const opened = [];
  const self = {
    addEventListener: (name, hear) => (heard[name] = hear),
    clients: { matchAll: async () => windows, openWindow: async (url) => opened.push(url) },
    registration: { showNotification: async (title, options) => shown.push({ title, ...options }) },
  };
  vm.runInNewContext(SOURCE, { self, navigator: { userAgent } });
  const send = async (name, event) => {
    let done;
    heard[name]({ ...event, waitUntil: (work) => (done = work) });
    await done;
  };
  return {
    shown,
    opened,
    push: (said) => send("push", { data: { json: () => said } }),
    async tap(n) {
      let closed = false;
      await send("notificationclick", { notification: { ...n, close: () => (closed = true) } });
      assert.ok(closed, "it goes once it is tapped");
    },
  };
}

function open(visibilityState) {
  const did = [];
  return { visibilityState, did, postMessage: (m) => did.push(m.go), focus: async () => did.push("in front") };
}

test("a message is shown, one for each terminal, and a tap opens it", async () => {
  const w = worker(CHROME);
  await w.push(QUESTION);
  const [n] = w.shown;
  assert.deepEqual([n.title, n.body, n.tag, n.renotify, n.timestamp], [QUESTION.title, "Which one?", "t3", true, 1_000]);
  await w.tap(n);
  assert.deepEqual(w.opened, ["/#/t/t3"]);
  await w.push({ title: "Notifications are on", body: "…", test: true });
  await w.tap(w.shown[1]);
  assert.deepEqual([w.shown[1].tag, w.opened[1]], ["odnu", "/#/"]);
});

test("in front of you the page says it itself", async () => {
  const w = worker(CHROME, open("hidden"), open("visible"));
  await w.push(QUESTION);
  assert.equal(w.shown.length, 0);
  await w.push({ title: "Notifications are on", test: true });
  assert.equal(w.shown.length, 1, "but a test is shown");
  // Safari takes the permission back from a page that shows nothing for a message.
  const safari = worker(SAFARI, open("visible"));
  await safari.push(QUESTION);
  assert.equal(safari.shown.length, 1);
});

test("a tap goes to the window there is", async () => {
  const behind = open("hidden");
  const w = worker(CHROME, behind);
  await w.push(QUESTION);
  await w.tap(w.shown[0]);
  assert.deepEqual([behind.did, w.opened], [["#/t/t3", "in front"], []]);
});
