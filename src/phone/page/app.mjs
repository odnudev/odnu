// Odnu's page for a phone. It shows what the server says and asks it for things, over the
// same protocol every other client speaks. Whatever comes from a terminal, a file or an
// agent is only ever put on the page as text.

import { draw } from "./lines.mjs";

const app = document.getElementById("app");
const said = document.getElementById("said");

/** The Odnu this page came with. */
const VERSION = document.querySelector('meta[name="odnu"]').content;

/** What the page knows: every terminal, by id, once it was told them, and who it talks to. */
const at = { terms: new Map(), told: false, machine: remember("machine") ?? "the computer", me: null, version: "", skew: 0, up: false };

// ---------------------------------------------------------------- making things

/** An element: h("button.act.keep", { onclick }, "Keep"). Words are always just words. */
function h(spec, props, ...kids) {
  const [tag, ...classes] = spec.split(".");
  const el = document.createElement(tag);
  if (classes.length > 0) el.className = classes.join(" ");
  for (const [name, value] of Object.entries(props ?? {})) {
    if (value === null || value === undefined || value === false) continue;
    if (name.startsWith("on")) el.addEventListener(name.slice(2), value);
    else if (name === "value") el.value = value;
    else el.setAttribute(name, value === true ? "" : value);
  }
  el.append(...kids.flat(9).filter((k) => k !== null && k !== undefined && k !== false));
  return el;
}

const ICONS = {
  back: "M15 5l-7 7 7 7",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  send: "M12 20V5M5 12l7-7 7 7",
  enter: "M20 6v7H5M9 9l-4 4 4 4",
  up: "M12 19V6M6 12l6-6 6 6",
  down: "M12 5v13M6 12l6 6 6-6",
  left: "M19 12H6M12 6l-6 6 6 6",
  right: "M5 12h13M12 6l6 6-6 6",
  now: "M4 7h10M4 12h16M4 17h7",
  turns: "M6 5v14M11 5v14M15 5v14M19 5v14",
  new: "M12 5v14M5 12h14",
};

function icon(name) {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}

const some = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const sentence = (s) => (s ? s[0].toUpperCase() + s.slice(1) + (/[.!?…]$/.test(s) ? "" : ".") : "");
const serverNow = () => Date.now() + at.skew;

function age(ms) {
  if (!ms) return "";
  const s = Math.max(0, serverNow() - ms) / 1000;
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

function took(ms) {
  const s = Math.max(1, Math.round(ms / 1000));
  if (s < 60) return `${s}s`;
  return s < 3600 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
}

/** A line at the bottom for a few seconds. */
function tell(words, bad = false) {
  const line = h("div", { "data-is": bad ? "bad" : null }, words);
  said.replaceChildren(line);
  setTimeout(() => line.remove(), bad ? 6000 : 2600);
}

/** Do it, and say so when it didn't work. */
async function attempt(work) {
  try {
    return await work();
  } catch (e) {
    tell(e.message, true);
    return undefined;
  }
}

function remember(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(`odnu.${key}`);
    if (value === null) localStorage.removeItem(`odnu.${key}`);
    else localStorage.setItem(`odnu.${key}`, value);
  } catch {
    // A private window keeps nothing.
  }
  return null;
}

/** A sheet from below. Resolves with what `close` was given, or undefined. */
function sheet(fill) {
  return new Promise((resolve) => {
    let answer;
    const box = h("dialog", {
      onclose: () => {
        box.remove();
        resolve(answer);
      },
      onclick: (e) => e.target === box && box.close(),
    });
    const close = (value) => {
      answer = value;
      box.close();
    };
    box.append(...fill(close).filter(Boolean));
    document.body.append(box);
    box.showModal();
  });
}

const sure = (title, words, yes, kind = "bad") =>
  sheet((close) => [
    h("h2", null, title),
    h("p", null, words),
    h("div.pair", null,
      h("button.act.bare", { onclick: () => close(false) }, "Not now"),
      h(`button.act.${kind}`, { onclick: () => close(true) }, yes)),
  ]);

// ---------------------------------------------------------------- the server

/**
 * The page's half of this phone's key. The other half is in a cookie, which no script can
 * read, but which goes to whatever answers at this name, on any port. This one doesn't.
 */
let half = "";
const withKey = () => ({ "Odnu-Key": remember("key") ?? half });

const ask = (path, body, within, more = {}) => fetch(path, {
  method: "POST",
  headers: { "Content-Type": "application/json", ...withKey() },
  body: JSON.stringify(body),
  signal: AbortSignal.timeout(within),
  ...more,
});

/** What works on files can take a while; the rest answers at once or not at all. */
const SLOW = /^turns\.|^terminal\.(run|rm|merge)$/;

/** What Odnu answers to a request of the page's own, or in an error, why it doesn't. */
async function post(path, body, within, more) {
  let answer;
  try {
    answer = await ask(path, body, within, more);
  } catch {
    throw new Error(`No answer from ${at.machine}. Look before you send it again.`);
  }
  if (answer.status === 401) {
    door();
    throw new Error("This phone isn't paired any more.");
  }
  const said = await answer.json().catch(() => ({}));
  if (!answer.ok) throw new Error(sentence(said.refused) || `Odnu isn't running on ${at.machine} (${answer.status}).`);
  return said;
}

/** One call of Odnu's protocol. */
async function call(method, params = {}, more = {}) {
  const { error, result } = await post("/rpc", { method, params }, SLOW.test(method) ? 125_000 : 20_000, more);
  if (error) throw new Error(sentence(error.message));
  return result;
}

/**
 * A stream of the server's that comes back by itself, from `where()` each time.
 * `hear(method, params, first)` gets each message; `first` marks the first one after it
 * opened, which starts afresh. `back()`: in sight again, with nothing missed.
 */
function stream(where, hear, up = () => {}, back = () => {}) {
  let going = null;
  let heard = 0;
  let wait = 250;
  let timer = 0;
  let closed = false;

  const open = async () => {
    clearTimeout(timer);
    going?.abort();
    if (closed) return;
    const mine = new AbortController();
    going = mine;
    heard = Date.now();
    let first = true;
    // A computer that is asleep doesn't refuse: it says nothing.
    const silent = setTimeout(() => mine.abort(), 10_000);
    const take = (event) => {
      if (!event.startsWith("data: ")) return;
      clearTimeout(silent);
      heard = Date.now();
      wait = 250;
      up(true);
      const { method, params } = JSON.parse(event.slice(6));
      if (method === "phone.beat") return;
      hear(method, params, first);
      first = false;
    };
    let status = 0;
    try {
      const answer = await fetch(where(), { headers: withKey(), cache: "no-store", signal: mine.signal });
      status = answer.status;
      if (answer.ok) await read(answer.body, take, () => going === mine);
    } catch (e) {
      // It never began, or ended without a word: out of reach. The page's own mistakes
      // are another matter.
      if (!["TypeError", "AbortError", "NetworkError"].includes(e.name)) console.error(e);
    }
    clearTimeout(silent);
    if (going !== mine || closed) return;
    if (status === 401) return door();
    going = null;
    up(false);
    timer = setTimeout(open, wait);
    wait = Math.min(wait * 2, 6000);
  };

  const again = () => {
    // Asleep or out of reach for a while, a phone's connection is dead without a word.
    if (document.visibilityState === "visible" && Date.now() - heard > 25_000) open();
  };
  const watch = setInterval(again, 5000);
  // Out of sight for a while it is let go, and opened again when you're back.
  let rest = 0;
  const woke = () => {
    clearTimeout(rest);
    if (document.visibilityState !== "visible") {
      rest = setTimeout(() => {
        clearTimeout(timer);
        going?.abort();
        going = null;
      }, 30_000);
    } else if (going === null || Date.now() - heard > 17_000) open();
    else back();
  };
  document.addEventListener("visibilitychange", woke);
  window.addEventListener("online", open);
  open();
  return () => {
    closed = true;
    clearTimeout(timer);
    clearTimeout(rest);
    clearInterval(watch);
    document.removeEventListener("visibilitychange", woke);
    window.removeEventListener("online", open);
    going?.abort();
  };
}

/** Each event of a `text/event-stream`, whole, while `on()`. */
async function read(body, take, on) {
  const reader = body.getReader();
  const words = new TextDecoder();
  let rest = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done || !on()) return;
    rest += words.decode(value, { stream: true });
    const events = rest.split("\n\n");
    rest = events.pop();
    for (const event of events) if (on()) take(event);
  }
}

let stopListening = null;
let stale = "";

/** Load the page anew once Odnu was updated, but once, and never over words being typed. */
function renew() {
  if (stale === "" || remember("renewed") === stale || document.querySelector("textarea")?.value) return;
  remember("renewed", stale);
  location.reload();
}

function listen() {
  stopListening?.();
  stopListening = stream(() => "/events", (method, p) => {
    if (method === "phone.hello") {
      stale = p.version === VERSION ? "" : p.version;
      renew();
      const met = Boolean(at.me?.id);
      Object.assign(at, { machine: p.machine, me: { id: p.id, name: p.name, told: p.notified }, version: p.version });
      if (!met) stillTold();
      at.skew = p.now_ms - Date.now();
      remember("machine", p.machine);
    } else if (method === "events.resync") {
      at.terms = new Map(p.terminals.map((t) => [t.id, t]));
      at.told = true;
      changed(null, []);
      tidy();
    } else if (method === "event") {
      const { type, terminal: t } = p;
      const had = at.terms.get(t.id)?.board.group;
      if (type === "removed") at.terms.delete(t.id);
      else at.terms.set(t.id, t);
      if (type !== "removed" && t.board.group === "needs" && had !== "needs") nudge(t);
      changed(t.id, type === "updated" ? p.changes : [type]);
    }
  }, (up) => {
    const never = !up && at.me === null;
    if (never) at.me = { id: "", name: "" };
    if (at.up === up && !never) return;
    at.up = up;
    changed(null, ["up"]);
  }, () => tidy());
}

// ---------------------------------------------------------------- told while you're away

/** An iPhone's browser can't be: only the app that Add to Home Screen makes. */
const canBeTold = "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
const bytes = (words) => Uint8Array.from(atob(words.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);

/** What the browser keeps this page's address with. One whose worker didn't start has none. */
async function pushManager() {
  const none = new Promise((_, no) => setTimeout(no, 10_000, new Error("This browser can't show notifications here.")));
  return (await Promise.race([navigator.serviceWorker.ready, none])).pushManager;
}

/**
 * Have the browser give this page an address to be told at, and give that to Odnu: with
 * `test`, once Odnu has told it something there. The page remembers the address in
 * `told`, or "no".
 */
async function hearOfIt(test) {
  const { key, on } = await post("/notify", {}, 20_000);
  const push = await pushManager();
  let to = await push.getSubscription();
  // One made for another key hears nothing from this Odnu, nor does one it has given up.
  const its = to && same(new Uint8Array(to.options.applicationServerKey ?? []), bytes(key));
  if (to && (!its || (!on && to.endpoint === remember("told")))) {
    await to.unsubscribe();
    to = null;
  }
  to ??= await push.subscribe({ userVisibleOnly: true, applicationServerKey: bytes(key) });
  const { endpoint, keys } = to.toJSON();
  if (test || !on || endpoint !== remember("told")) {
    try {
      await post("/notify", { subscription: { endpoint, keys }, test }, 30_000);
    } catch (why) {
      if (!on) await to.unsubscribe();
      throw why;
    }
  }
  remember("told", endpoint);
  at.me.told = true;
}

const KEPT_OFF = "This browser keeps Odnu's notifications off. Allow them for this page in its settings.";

/** From a tap: a browser asks for its permission only then. */
async function turnOn() {
  const may = await Notification.requestPermission();
  if (may === "denied") tell(KEPT_OFF, true);
  if (may !== "granted") return;
  await attempt(async () => {
    await hearOfIt(true);
    tell("One is on its way, to try it.");
  });
}

const turnOff = () => attempt(async () => {
  await post("/notify", { off: true }, 20_000);
  remember("told", "no");
  at.me.told = false;
  await (await (await pushManager()).getSubscription())?.unsubscribe();
});

/** A browser changes its address now and then: Odnu gets the one it has now. */
function stillTold() {
  const told = remember("told") ?? (at.me.told ? "" : "no");
  if (canBeTold && told !== "no" && Notification.permission === "granted") hearOfIt(false).catch(() => {});
}

/** The notifications about what needs you no more, and about `seen`, go. */
async function tidy(seen) {
  if (!canBeTold || document.visibilityState !== "visible") return;
  const sw = await navigator.serviceWorker.getRegistration();
  for (const n of (await sw?.getNotifications()) ?? []) {
    if (n.tag === seen || !at.terms.get(n.tag)?.attention) n.close();
  }
}

let nudged = null;

/** One needs you while you're at something else here: it says so for a while. */
function nudge(t) {
  if (["", "#/", link(t)].includes(location.hash)) return;
  nudged?.remove();
  const card = h("div.nudge", { role: "status" }, need(t));
  document.body.append(card);
  nudged = card;
  setTimeout(() => card.remove(), 7000);
}

navigator.serviceWorker?.addEventListener("message", (e) => {
  if (typeof e.data?.go === "string") location.hash = e.data.go;
});

// ---------------------------------------------------------------- where you are

/** The page shown: `{ el, tab?, heard?(id, changes), close?() }`. */
let view = null;
let redraw = 0;
let held = false;
const scrolls = new Map();

// A list made again under a finger would lose the tap: it waits for the finger to go.
addEventListener("pointerdown", () => (held = true), true);
for (const up of ["pointerup", "pointercancel"]) addEventListener(up, () => setTimeout(() => (held = false), 60), true);

function changed(id, what) {
  view?.heard?.(id, what);
  if (!view?.draw || redraw) return;
  const later = () => {
    if (held) {
      redraw = setTimeout(later, 80);
      return;
    }
    redraw = 0;
    view?.draw?.();
  };
  redraw = setTimeout(later, 30);
}
setInterval(() => changed(null, ["time"]), 20_000);

const PLACES = { "": home, t: terminal, turns: queue, turn: oneTurn, new: fresh, phone: phones };

function go() {
  renew();
  nudged?.remove();
  if (view?.path !== undefined) scrolls.set(view.path, scrollY);
  view?.close?.();
  const path = location.hash.replace(/^#\/?/, "");
  const [name, ...rest] = path.split("/").map(decodeURIComponent);
  const place = PLACES[name] ?? home;
  view = place(...rest);
  view.path = path;
  app.replaceChildren(...[view.el, view.tab && tabs(view.tab)].filter(Boolean));
  view.draw?.();
  scrollTo(0, scrolls.get(path) ?? 0);
  view.begin?.();
}

function tabs(here) {
  const tab = (name, href, words, count) =>
    h("a", { href, "aria-current": here === name ? "page" : null }, icon(name), words, count);
  const count = h("span.count", { hidden: true });
  const el = h("nav.tabs", { "aria-label": "Odnu" },
    tab("now", "#/", "Now"), tab("turns", "#/turns", "Turns", count), tab("new", "#/new", "New"));
  const { draw: drawView } = view;
  view.draw = () => {
    const n = [...at.terms.values()].reduce((sum, t) => sum + (t.restored ? 0 : t.turns_unreviewed), 0);
    count.textContent = n;
    count.hidden = n === 0;
    count.setAttribute("aria-label", `${some(n, "turn")} to look at`);
    drawView?.();
  };
  return el;
}

function away() {
  return at.up || at.me === null
    ? null
    : h("div.away", null, `Can't reach ${at.machine}. Is it on, and is Tailscale on here? Trying again.`);
}

// ---------------------------------------------------------------- now

const list = () => [...at.terms.values()].filter((t) => !t.restored);

/** The mark as a terminal's light: all of it for an agent, one bar for anything else. */
function trail(t) {
  const { group, agent } = t.board;
  const wrong = ["error", "exited"].includes(t.attention?.reason);
  // A turn that a review flagged shows as what it found.
  const found = { look: "needs", problem: "wrong" }[t.brief?.review === "unreviewed" ? t.brief.verdict : ""];
  const is = group === "needs" ? (wrong ? "wrong" : "needs") : group === "review" ? (found ?? group) : group;
  return h("span.trail", { "data-is": is, "aria-hidden": "true" }, Array.from({ length: agent ? 4 : 1 }, () => h("i")));
}

const project = (t) => t.project?.name ?? "";
const place = (t) => t.project?.root ?? t.cwd;
/** Nothing runs in it, and it wants nothing. */
const over = (t) => t.board.group === "idle" && ["exited", "stopped"].includes(t.life);

/** The board's words, without the part of a path its project says already, and but for
    the ones that name a key of the computer's. */
function words(t) {
  if (t.life === "stopped") return "Stopped";
  const within = [t.worktree?.path, t.project?.root].filter((p) => p && p !== "/");
  const text = within.reduce((s, root) => s.replaceAll(`${root}/`, ""), t.board.words)
    .replace(/^\S+ · (active|quiet)$/, "$1");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function headline(terms) {
  const of = (group) => terms.filter((t) => t.board.group === group);
  const needs = of("needs");
  const working = of("working");
  const turns = terms.reduce((sum, t) => sum + t.turns_unreviewed, 0);
  if (needs.length === 1) return `${needs[0].name} needs you`;
  if (needs.length > 1) return `${needs.length} need you`;
  if (turns > 0) return `${some(turns, "turn")} to look at`;
  if (working.length === 1) return `${working[0].name} is working`;
  if (working.length > 1) return `${working.length} are working`;
  return terms.length > 0 ? "Nothing needs you" : "Nothing runs here yet";
}

let install = null;
addEventListener("beforeinstallprompt", (e) => {
  e.preventDefault();
  install = e;
  changed(null, ["install"]);
});

function offer() {
  if (canBeTold && at.me?.id && !at.me.told && remember("told") === null && Notification.permission !== "denied") {
    return h("div.offer", null,
      h("p", null, "Have this phone buzz when an agent needs you?"),
      h("button.act.small", {
        onclick: async (e) => {
          e.currentTarget.disabled = true;
          await turnOn();
          view.draw?.();
        },
      }, "Turn on"),
      h("button.act.small.bare", {
        onclick: () => {
          remember("told", "no");
          view.draw?.();
        },
      }, "No"));
  }
  const kept = matchMedia("(display-mode: standalone)").matches || navigator.standalone;
  if (kept || remember("no-install")) return null;
  const apple = /iPhone|iPad/.test(navigator.userAgent);
  if (!install && !apple) return null;
  const no = () => {
    remember("no-install", "1");
    view.draw?.();
  };
  return h("div.offer", null,
    h("p", null, apple
      ? "Keep Odnu a tap away: Share, then Add to Home Screen. The app there asks for a code of its own."
      : "Keep Odnu a tap away, on your Home screen."),
    !apple && h("button.act.small", {
      onclick: async () => {
        await install.prompt();
        install = null;
        view.draw?.();
      },
    }, "Add"),
    h("button.act.small.bare", { onclick: no }, "No"));
}

/** Projects whose stopped terminals are unfolded. */
const unfolded = new Set();

function stopped(root, terms) {
  if (terms.length === 0) return null;
  const box = h("details.old", { open: unfolded.has(root) },
    h("summary", null, `${terms.length} stopped`), terms.map(row));
  box.addEventListener("toggle", () => (box.open ? unfolded.add(root) : unfolded.delete(root)));
  return box;
}

function home() {
  const el = h("main.page");
  const heading = h("h1", { "aria-live": "polite" });
  const draws = () => {
    const terms = list();
    const lost = !at.up && terms.length === 0;
    const words1 = at.me === null ? "Opening…" : lost ? `Can't reach ${at.machine}` : headline(terms);
    if (heading.textContent !== words1) heading.textContent = words1;
    document.title = at.me ? `${words1} · Odnu` : "Odnu";
    const needs = terms.filter((t) => t.board.group === "needs");
    navigator.setAppBadge?.(needs.length).catch(() => {});
    const projects = new Map();
    for (const t of terms) {
      if (!projects.has(place(t))) projects.set(place(t), []);
      projects.get(place(t)).push(t);
    }
    el.replaceChildren(...[
      !lost && away(),
      heading,
      at.me && h("button.where", { "data-up": at.up ? null : "no", onclick: () => (location.hash = "#/phone") }, at.machine),
      needs.length > 0 && h("div.needs", null, needs.map(need)),
      at.me && offer(),
      [...projects].map(([root, terms]) => {
        const quiet = terms.filter((t) => t.board.group !== "needs");
        return quiet.length > 0 && h("section.project", null,
          h("header", null, h("h2", null, project(terms[0]) || "~"), h("span", null, says(terms))),
          quiet.filter((t) => !over(t)).map(row), stopped(root, quiet.filter(over)));
      }),
      lost && at.me && h("p.empty", null, "Is it on, and is Tailscale on here? Trying again by itself."),
      at.up && terms.length === 0 && h("p.empty", null,
        "Start an agent with New, below, or on the computer with ", h("code", null, "odnu run -- claude"), "."),
    ].flat().filter(Boolean));
  };
  return { el, tab: "now", draw: draws };
}

function says(terms) {
  const working = terms.filter((t) => t.board.group === "working").length;
  const turns = terms.reduce((sum, t) => sum + t.turns_unreviewed, 0);
  const merge = terms.filter((t) => t.to_merge).length;
  return [working && `${working} working`, turns && `${turns} to look at`, merge && `${merge} to merge`]
    .filter(Boolean).join(", ");
}

const link = (t) => `#/t/${encodeURIComponent(t.id)}`;

function need(t) {
  return h("a.need", { href: link(t) },
    h("span.top", null, h("b", null, t.name), h("span", null, project(t)), h("time", null, age(t.board.since_ms))),
    h("p", null, words(t)));
}

function row(t) {
  return h("a.row", { href: link(t) },
    trail(t), h("b", null, t.name), h("time", null, age(t.board.since_ms)), h("p", null, words(t)));
}

// ---------------------------------------------------------------- one terminal

const SIZES = [9, 10, 11, 12, 13, 14, 16, 18];
const LINES = 400;
/** Claude Code goes further for notches less than 40 ms apart, as for a wheel spun fast.
    This far apart, and it goes as far as the finger does. */
const NOTCHES_EVERY = 50;

function bar(back, what, ...rest) {
  return h("header.bar", null,
    h("a.to", { href: back, "aria-label": "Back" }, icon("back")), h("div.what", null, what), rest);
}

function terminal(id) {
  const what = h("div.what");
  const turnsLink = h("a.act.small", { href: `#/turns/${encodeURIComponent(id)}`, hidden: true }, "Turns");
  const asks = h("div.asks", { hidden: true, role: "status" });
  const lines = h("div.lines");
  const reel = h("div.reel", { "aria-hidden": "true" });
  const screen = h("div.screen", { tabindex: "0", "aria-label": "Its screen" }, reel, lines);
  const keys = h("div.keys", { "aria-label": "Keys" });
  const text = h("textarea", { rows: 1, placeholder: "Message", enterkeyhint: "enter", "aria-label": "Message", autocapitalize: "sentences" });
  const send = h("button", { type: "button", "aria-label": "Press Enter" }, icon("enter"));
  const say = h("form.say", { onsubmit: (e) => e.preventDefault() }, text, send);
  const again = h("button.act.go", { onclick: () => attempt(() => call("terminal.restart", { id })) }, "Start it again");
  const rest = h("div.rest", { hidden: true }, h("p"), again);
  const el = h("main.tv", null,
    h("header.bar", null,
      h("a.to", { href: "#/", "aria-label": "Back" }, icon("back")), what, turnsLink,
      h("button.to", { onclick: menu, "aria-label": "More" }, icon("more"))),
    asks, screen, keys, say, rest);
  const draft = `odnu.draft.${id}`;
  try {
    text.value = sessionStorage.getItem(draft) ?? "";
  } catch {
    // A private window keeps nothing.
  }
  let shown = [];
  let cols = 80;
  let cursor = [-1, -1];
  let size = SIZES.indexOf(Number(remember("size") ?? 12));
  if (size < 0) size = 3;
  el.style.setProperty("--size", `${SIZES[size]}px`);

  const now = () => at.terms.get(id);
  const ended = () => (now()?.life ?? "running") !== "running";

  // At the end of its lines until you scroll away from it, whatever changes the room
  // there is for them: a question above, the keyboard below.
  let low = true;
  const toEnd = () => {
    if (low && !wheel) screen.scrollTop = screen.scrollHeight;
  };
  const room = new ResizeObserver(toEnd);
  room.observe(screen);

  // ---- scrolling
  //
  // A program that fills the screen keeps what scrolled off it to itself, and shows it
  // for the wheel of a mouse, if it asked for one: Claude Code does. A finger turns that
  // wheel here, a notch for each line it goes. What it moves is an empty reel, longer
  // than any throw, with the lines standing still before it: so it goes as everything
  // else on this phone does.

  /** Whether its program takes the wheel. */
  let wheel = false;
  let cell = { wide: 7, tall: 17 };
  let reeled = 0;
  let owed = 0;
  let turning = false;
  let over = {};
  let still = 0;
  const wind = () => {
    screen.scrollTop = reel.offsetHeight / 2;
    reeled = screen.scrollTop;
  };
  const takesWheel = (does) => {
    if (does === wheel) return;
    wheel = does;
    screen.toggleAttribute("data-reel", wheel);
    owed = 0;
    low = true;
    if (wheel) wind();
  };
  const turn = async () => {
    if (turning) return;
    turning = true;
    while (Math.abs(owed) >= cell.tall) {
      const by = Math.trunc(owed / cell.tall);
      owed -= by * cell.tall;
      const next = new Promise((go) => setTimeout(go, NOTCHES_EVERY));
      await call("terminal.scroll", { id, by, ...over }).catch(() => (owed = 0));
      await next;
    }
    turning = false;
  };
  screen.addEventListener("scroll", () => {
    if (!wheel) {
      low = screen.scrollHeight - screen.scrollTop - screen.clientHeight < 60;
      return;
    }
    owed += screen.scrollTop - reeled;
    reeled = screen.scrollTop;
    turn();
    // Far from its middle once it stands still, the reel is wound back.
    clearTimeout(still);
    still = setTimeout(() => Math.abs(reeled - reel.offsetHeight / 2) > reel.offsetHeight / 4 && wind(), 600);
  }, { passive: true });
  for (const kind of ["pointerdown", "wheel"]) {
    screen.addEventListener(kind, (e) => {
      const from = (lines.firstChild ?? lines).getBoundingClientRect();
      const [row, col] = [(e.clientY - from.top) / cell.tall, (e.clientX - from.left) / cell.wide];
      over = { row: Math.max(0, Math.floor(row)), col: Math.max(0, Math.floor(col)) };
      ours();
    }, { passive: true });
  }

  // ---- its lines

  let stop = () => {};
  const hear = (method, p, first) => {
    if (method === "phone.gone") {
      stop();
      lines.replaceChildren(h("p.note", null, sentence(p.message)));
      return;
    }
    if (method !== "phone.screen") return;
    if (first) {
      shown = [];
      lines.replaceChildren();
      low = true;
    }
    for (let i = 0; i < p.drop; i++) lines.firstChild?.remove();
    shown.splice(0, p.drop);
    while (shown.length > p.total) {
      shown.pop();
      lines.lastChild.remove();
    }
    while (shown.length < p.total) {
      shown.push(null);
      lines.append(h("div.line"));
    }
    const again = new Map(p.set);
    const was = cursor[0] - p.drop;
    cursor = p.cursor && !ended() ? [p.total - p.rows + p.cursor[0], p.cursor[1]] : [-1, -1];
    for (const i of [was, cursor[0]]) {
      if (i >= 0 && i < shown.length && !again.has(i) && shown[i] !== null) again.set(i, shown[i]);
    }
    if (p.cols !== cols) {
      cols = p.cols;
      shown.forEach((line, i) => !again.has(i) && line !== null && again.set(i, line));
    }
    for (const [i, line] of again) {
      shown[i] = line;
      draw(lines.childNodes[i], line, cols, i === cursor[0] ? cursor[1] : -1);
    }
    // Rows nothing has reached yet take no room, but in a program that fills the screen.
    let last = p.alternate_screen ? shown.length - 1 : cursor[0];
    for (let i = shown.length - 1; i > last; i--) if (shown[i]) last = i;
    lines.childNodes.forEach((line, i) => (line.hidden = i > last));
    full = p.alternate_screen;
    takesWheel(full && p.mouse);
    toEnd();
  };

  // ---- its size
  //
  // This phone's, for as long as it is looked at here: the server has it on loan to this
  // page, and the terminal goes back to the size it had once the page leaves it, is put
  // away or is lost. Used on the computer meanwhile, it has that screen's size again,
  // until it is used here.

  /** Its program fills the screen, and draws it itself. */
  let full = false;
  /** What there is room for: columns, rows. */
  let mine = [46, 36];
  function measure() {
    const ruler = h("div.line", null, "0".repeat(100));
    ruler.style.cssText = "position:absolute;visibility:hidden;width:max-content";
    lines.append(ruler);
    const { width, height } = ruler.getBoundingClientRect();
    ruler.remove();
    if (height === 0) return;
    cell = { wide: width / 100, tall: height };
    const across = Math.floor((screen.clientWidth - 20) / cell.wide);
    // As tall as with no keyboard up, so it isn't drawn again each time one opens.
    const down = Math.floor((innerHeight - (el.clientHeight - screen.clientHeight) - 18) / cell.tall);
    mine = [Math.min(200, Math.max(30, across)), Math.min(80, Math.max(16, down))];
  }
  const inSight = () => document.visibilityState === "visible";
  const where = () => {
    measure();
    const size = inSight() ? `&cols=${mine[0]}&rows=${mine[1]}` : "";
    return `/screen?id=${encodeURIComponent(id)}&lines=${LINES}${size}`;
  };
  /** Have it at this phone's size, unless it is. */
  function ours(sure = false) {
    const t = now();
    if (!t || !inSight() || t.wrapped || (full && t.life !== "running")) return;
    const [cols, rows] = mine;
    if (!sure && cols === t.cols && rows === t.rows && t.lent_to === at.me?.name) return;
    // Not said when it fails: a stream that is on its way back takes it.
    call("terminal.resize", { id, cols, rows }).catch(() => {});
  }
  function fit() {
    measure();
    ours();
  }
  const looked = () => {
    if (inSight()) ours(true);
    // It goes out even as the phone is locked.
    else call("terminal.resize", { id }, { keepalive: true }).catch(() => {});
  };

  // ---- typing

  let order = Promise.resolve();
  const inOrder = (work) => {
    ours();
    order = order.then(() => attempt(work));
    return order;
  };
  const press = (...names) => inOrder(() => call("terminal.keys", { id, keys: names }));
  const type = (letters) => inOrder(() => call("terminal.send", { id, text: letters, paste: "never" }));
  const KEYS = [
    ["Esc", () => press("esc"), "answer"],
    ["1", () => type("1"), "answer"],
    ["2", () => type("2"), "answer"],
    ["3", () => type("3"), "answer"],
    ["4", () => type("4"), "answer"],
    ["Up", () => press("up"), "", "up"],
    ["Down", () => press("down"), "", "down"],
    ["Enter", () => press("enter"), "", "enter"],
    ["Tab", () => press("tab")],
    ["Shift-Tab", () => press("backtab"), "", null, "⇧Tab"],
    ["Left", () => press("left"), "", "left"],
    ["Right", () => press("right"), "", "right"],
    ["Ctrl-C", () => press("ctrl-c"), "", null, "Ctrl-C"],
  ];
  keys.append(...KEYS.map(([name, does, kind, picture, label]) =>
    h(`button${kind ? `.${kind}` : ""}`, {
      type: "button",
      "aria-label": name,
      // The keyboard stays as it is: up while you type, down while you don't. (Said to
      // pointerdown, Safari would take the click away too.)
      onmousedown: (e) => e.preventDefault(),
      onclick: () => {
        navigator.vibrate?.(8);
        does();
      },
    }, picture ? icon(picture) : (label ?? name))));

  const grow = () => {
    try {
      sessionStorage.setItem(draft, text.value);
    } catch {
      // As above.
    }
    text.style.height = "auto";
    text.style.height = `${text.scrollHeight + 2}px`;
    const empty = text.value.trim() === "";
    send.replaceChildren(icon(empty ? "enter" : "send"));
    send.setAttribute("aria-label", empty ? "Press Enter" : "Send");
  };
  const post = async () => {
    const message = text.value.trimEnd();
    if (message === "") return press("enter");
    text.value = "";
    grow();
    navigator.vibrate?.(8);
    // An agent answers for a while: the keyboard makes room for it.
    if (now()?.board.agent) text.blur();
    low = true;
    toEnd();
    const done = await inOrder(() => call("terminal.send", { id, text: message, enter: true }));
    if (done === undefined && text.value === "") {
      text.value = message;
      grow();
    }
    return done;
  };
  text.addEventListener("input", grow);
  text.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) post();
  });
  send.addEventListener("mousedown", (e) => e.preventDefault());
  send.addEventListener("click", post);

  // ---- the rest

  function resize(by) {
    size = Math.min(SIZES.length - 1, Math.max(0, size + by));
    remember("size", SIZES[size]);
    el.style.setProperty("--size", `${SIZES[size]}px`);
    fit();
  }

  /** The web addresses on its screen, the last ones first. One that runs to the end of a
      line goes on in the next. */
  function links() {
    const rows = [...lines.children].filter((l) => !l.hidden).map((l) => l.textContent);
    const all = rows.reduce((s, r) => s + r + (r.length >= cols && !r.endsWith(" ") ? "" : "\n"), "");
    const found = all.match(/https?:\/\/[^\s<>"'`│┃|]+/g) ?? [];
    return [...new Set(found.map((u) => u.replace(/[.,;:!?)\]}]+$/, "")))].reverse().slice(0, 6);
  }

  async function menu() {
    const t = now();
    if (!t) return;
    const running = t.life === "running" || t.life === "restarting";
    const found = links();
    const does = await sheet((close) => [
      h("h2", null, t.name),
      h("p", null, [t.board.agent ? "" : t.argv.join(" "), t.worktree ? `On ${t.worktree.branch}, in ${t.worktree.path}` : (t.dir || t.cwd)].filter(Boolean).join(", in ")),
      found.length > 0 && h("div.links", null, h("h3", null, "Links on its screen"),
        found.map((u) => h("a", { href: u, target: "_blank", rel: "noopener noreferrer", onclick: () => close() }, u))),
      h("div.list", null,
        h("button", { onclick: () => close("bigger") }, "Bigger text"),
        h("button", { onclick: () => close("smaller") }, "Smaller text"),
        t.to_merge && h("button", { onclick: () => close("merge") }, "Merge its work"),
        running && h("button.bad", { onclick: () => close("kill") }, "End it"),
        !running && h("button.bad", { onclick: () => close("rm") }, "Remove it")),
    ]);
    if (does === "bigger") resize(1);
    if (does === "smaller") resize(-1);
    if (does === "kill" && await sure(`End ${t.name}?`, "Its program stops now. Its turns stay, to keep or undo.", "End it")) {
      await attempt(() => call("terminal.kill", { id }));
    }
    if (does === "rm" && await sure(`Remove ${t.name}?`, "It leaves the list. Its turns stay in the repository.", "Remove it")) {
      if (await attempt(() => call("terminal.rm", { id }))) location.hash = "#/";
    }
    if (does === "merge" && await sure(`Merge ${t.name}'s work?`, `Everything kept on ${t.worktree?.branch} goes in as one commit.`, "Merge", "go")) {
      const done = await attempt(() => call("terminal.merge", { id }));
      if (done) tell(`Merged into ${done.into}: ${some(done.files, "file")}.`);
    }
  }

  const seen = () => {
    if (!inSight() || !at.up || !now()?.attention) return;
    tidy(id);
    // Looked at: what only wanted a look is answered.
    if (now().attention.reason !== "blocked") call("terminal.ack", { id }).catch(() => {});
  };

  const draws = () => {
    const t = now();
    if (!t) {
      const gone = at.told && at.up;
      what.replaceChildren(h("div", null, h("b", null, gone ? "It's gone" : at.me && !at.up ? "Out of reach" : "Opening…")));
      for (const part of [asks, turnsLink]) part.hidden = true;
      for (const part of [keys, say]) part.hidden = gone;
      rest.hidden = !gone;
      rest.firstChild.textContent = "There is no such terminal now.";
      again.hidden = true;
      if (!gone && !at.up && at.me && shown.length === 0) {
        lines.replaceChildren(h("p.note", null, `Can't reach ${at.machine}. Trying again.`));
      }
      return;
    }
    document.title = `${t.name} · Odnu`;
    const stands = {
      needs: "needs you",
      working: `working ${age(t.brief?.state === "open" ? t.brief.started_ms : t.board.since_ms)}`,
      review: "done",
      idle: t.life === "running" ? (t.board.agent ? "idle" : "") : words(t),
    }[t.board.group];
    what.replaceChildren(trail(t), h("div", null, h("b", null, t.name), h("small", null, [project(t), at.up ? stands : "out of reach"].filter(Boolean).join(" · "))));
    const asked = t.attention?.reason === "blocked" || t.summary === "blocked";
    asks.hidden = !asked;
    if (asked && asks.textContent !== words(t)) asks.textContent = words(t);
    keys.toggleAttribute("data-asked", asked);
    turnsLink.hidden = !t.brief;
    // An agent in a window of its own is read here, and typed to there.
    const elsewhere = ended() || !!t.outside;
    for (const part of [keys, say]) part.hidden = elsewhere;
    rest.hidden = !elsewhere;
    if (ended() && cursor[0] >= 0) {
      // A program that ended has no cursor.
      draw(lines.childNodes[cursor[0]], shown[cursor[0]], cols);
      cursor = [-1, -1];
    }
    const why = { running: "It runs in a window of its own on the computer: type to it there.", restarting: "It starts again by itself.", waiting: "It waits for its window on the computer." };
    rest.firstChild.textContent = why[t.life] ?? "It isn't running.";
    again.hidden = t.wrapped || t.outside || t.life === "restarting";
    text.placeholder = t.board.agent ? `Message ${t.name}` : "Type a command";
  };

  const turned = () => setTimeout(fit, 150);
  screen.addEventListener("click", () => getSelection().isCollapsed && text.blur());
  window.addEventListener("orientationchange", turned);
  document.addEventListener("visibilitychange", looked);
  return {
    el,
    draw: draws,
    heard: (which, what) => {
      if (which && which !== id) return;
      if (what?.includes("life")) ours();
      seen();
    },
    close: () => {
      stop();
      room.disconnect();
      clearTimeout(still);
      window.removeEventListener("orientationchange", turned);
      document.removeEventListener("visibilitychange", looked);
    },
    begin: () => {
      grow();
      stop = stream(where, hear);
      seen();
    },
  };
}

// ---------------------------------------------------------------- turns

const VERDICTS = { ok: "Fine", look: "Worth a look", problem: "A problem" };

/** The note that speaks for a turn, as Odnu picks it. */
function leading(notes = []) {
  const flag = notes.find((n) => n.by === "odnu" && ["look", "problem"].includes(n.verdict));
  return flag ?? notes.findLast((n) => n.verdict) ?? notes.at(-1);
}

function verdict(n) {
  return h("p.verdict", { "data-is": n.verdict ?? "note" },
    h("b", null, `${VERDICTS[n.verdict] ?? "Note"} (${n.by}): `), n.text);
}

function did(t) {
  if (t.state === "open") return ["Working on it"];
  if (t.review === "empty") return [t.error ? sentence(t.error) : "Changed no files"];
  return [`${some(t.files.length, "file")} `, lines_(t)];
}

/** How many lines came and went, as +24 −6. */
function lines_({ added, removed }) {
  const parts = [added > 0 && h("span.plus", null, `+${added}`), removed > 0 && h("span.minus", null, `−${removed}`)].filter(Boolean);
  return parts.length === 2 ? [parts[0], " ", parts[1]] : parts;
}

const stands = (t) => ({
  open: "",
  unreviewed: t.reviewing ? "being reviewed" : t.checking ? "being checked" : "waits for you",
  kept: t.auto_kept ? "kept by Odnu" : "kept",
  undone: "undone",
  empty: "",
})[t.review] ?? "";

const asked = (t) => t.input?.trim() || "(started by the agent)";

/** Keep, undo or redo. True when it was done. */
async function review(t, action, force = false) {
  const past = { keep: "Kept.", undo: "Undone: the files are as they were.", redo: "Redone." };
  const r = await attempt(() => call("turns.review", { id: t.terminal, turn: t.turn, action, force }));
  if (!r) return false;
  if (r.applied) {
    navigator.vibrate?.(12);
    const left = r.left?.length ? ` ${some(r.left.length, "file")} of another agent's stayed.` : "";
    tell(past[action] + left);
    return true;
  }
  const files = (some_) => (some_.length > 3 ? `${some_.slice(0, 3).join(", ")} and ${some_.length - 3} more` : some_.join(", "));
  const why = r.busy?.length
    ? `${r.busy.map((id) => at.terms.get(id)?.name ?? id).join(", ")} is working in the same folder right now, so its work could be undone too.`
    : r.conflicts?.length
      ? `Changed since that turn: ${files(r.conflicts)}. ${action === "undo" ? "Undoing puts back what was there before the turn" : "Redoing puts back what the turn left"}, and keeps a copy of what is there now.`
      : r.shared?.length
        ? `Another agent wrote there too: ${files(r.shared)}.`
        : "Odnu held back.";
  const verb = action === "undo" ? "Undo" : "Redo";
  if (await sure(`${verb} it anyway?`, why, `${verb} anyway`)) return review(t, action, true);
  return false;
}

/** The project a turn was in. A worktree goes by the repository it was made from, as on
    Now. */
function workedOn(t) {
  const tree = at.terms.get(t.terminal)?.worktree;
  const root = tree?.path === t.repo && tree?.repo ? tree.repo : t.repo;
  return root?.split("/").at(-1);
}

function turnCard(t, after, whose = true) {
  const n = leading(t.notes);
  const act = (action) => async (e) => {
    e.currentTarget.disabled = true;
    await review(t, action);
    after();
  };
  return h("li.turn", null,
    h("a", { href: `#/turn/${encodeURIComponent(t.terminal)}/${t.turn}` },
      h("div.top", null,
        h("span", null, [whose && t.name, whose && workedOn(t), !whose && `turn ${t.turn}`, stands(t)].filter(Boolean).join(" · ")),
        h("time", null, age(t.ended_ms ?? t.started_ms))),
      h("p.asked", null, asked(t)),
      h("p.did", null, did(t)),
      n && t.review !== "undone" && verdict(n)),
    t.review === "unreviewed" && h("div.pair", null,
      h("button.act.undo", { onclick: act("undo") }, "Undo"),
      h("button.act.keep", { onclick: act("keep") }, "Keep")),
    t.review === "undone" && h("div.pair", null, h("button.act", { onclick: act("redo") }, "Redo")));
}

function queue(id) {
  const el = id ? h("div") : h("main.page");
  let turns = null;
  let asking = false;
  let more = false;
  const load = async () => {
    if (asking) {
      more = true;
      return;
    }
    asking = true;
    const got = await attempt(() => call("turns.list", id ? { id } : { unreviewed: true, kept: 20, undone: 20 }));
    asking = false;
    if (got) turns = got;
    if (view?.el === el) view.draw();
    if (more) {
      more = false;
      load();
    }
  };
  const draws = () => {
    const t = id && at.terms.get(id);
    const waiting = (turns ?? []).filter((x) => x.review === "unreviewed");
    const lately = (title, how) => {
      const when = (x) => x.ended_ms ?? x.started_ms;
      const those = (turns ?? []).filter((x) => x.review === how).toSorted((a, b) => when(b) - when(a));
      return those.length > 0 && h("section.part", null, h("h2", null, title), h("ul", null, those.map((x) => turnCard(x, load))));
    };
    if (id) {
      document.title = "Turns · Odnu";
      el.replaceChildren(
        bar(`#/t/${encodeURIComponent(id)}`, h("div", null, h("b", null, t ? `${t.name}'s turns` : "Turns"), h("small", null, t ? project(t) : ""))),
        h("main.page.one", null, away(),
          turns === null ? h("p.empty", null, "Opening…") : h("ul", null, (turns.toReversed()).map((x) => turnCard(x, load, false)))));
      return;
    }
    document.title = "Turns · Odnu";
    // Turns go on without a review while the reviewer isn't running.
    const off = [...at.terms.values()].filter((x) => x.reviewer && !["running", "restarting"].includes(x.life));
    const title = turns === null ? "Turns" : waiting.length > 0 ? `${some(waiting.length, "turn waits", "turns wait")} for you` : "No turn waits for you";
    el.replaceChildren(...[
      away(),
      h("h1", null, title),
      ...off.map((x) => h("div.off", null,
        h("p", null, `${x.name === "reviewer" ? "The reviewer" : `${x.name}, the reviewer,`} isn't running, so nothing in ${project(x)} is reviewed.`),
        h("button.act.small", { onclick: () => attempt(() => call("terminal.restart", { id: x.id })) }, "Start it again"))),
      waiting.length > 0 && h("ul.part", null, waiting.map((x) => turnCard(x, load))),
      lately("Undone lately", "undone"),
      lately("Kept lately", "kept"),
      turns?.length === 0 && h("p.empty", null, "Each time an agent finishes, what it changed shows here, to keep or undo."),
    ].filter(Boolean));
  };
  load();
  return {
    el,
    tab: id ? null : "turns",
    draw: draws,
    heard: (which, what) => {
      if (at.up && (!id || !which || which === id) && (what.length === 0 || what.includes("turns") || what.includes("up"))) load();
    },
  };
}

const SHELL = /^(Bash|exec_command|shell|run_shell_command)$/;

function oneTurn(id, number) {
  const turn = Number(number);
  const page = h("main.page.one");
  const foot = h("div.foot", { hidden: true });
  const el = h("div", null, page, foot);
  let t = null;
  let gone = "";
  const open = new Set();
  const load = async () => {
    const got = await attempt(() => call("turns.list", { id, turn }));
    if (got?.length) t = got[0];
    else if (got) gone = "That turn isn't kept any more.";
    if (view?.el === el) build();
  };

  const file = (f) => {
    const body = h("div.diff", null, h("div.at", null, "Opening…"));
    const box = h("details", { open: open.has(f.path) },
      h("summary", null, h("span.path", null, f.path),
        h("span.n", null, f.added === undefined ? "changed" : lines_(f))),
      body);
    const fill = async () => {
      const r = await attempt(() => call("turns.diff", { id, turn, path: f.path }));
      if (r) body.replaceChildren(...diff(r.diff, r.truncated));
    };
    box.addEventListener("toggle", () => {
      if (!box.open) return open.delete(f.path);
      open.add(f.path);
      return fill();
    });
    return box;
  };

  function build() {
    const at_ = at.terms.get(id);
    const back = `#/t/${encodeURIComponent(id)}`;
    const top = bar(at_ ? back : "#/turns", h("div", null, h("b", null, `Turn ${turn}`), h("small", null, [t?.name ?? at_?.name, t && workedOn(t)].filter(Boolean).join(" · "))));
    if (el.firstChild !== page) el.firstChild.remove();
    el.prepend(top);
    if (!t) {
      page.replaceChildren(h("p.empty", null, gone || "Opening…"));
      return;
    }
    document.title = `Turn ${turn} · Odnu`;
    const said_ = h("p.asked", null, asked(t));
    if (asked(t).length > 420) {
      said_.classList.add("long");
      said_.addEventListener("click", () => said_.classList.toggle("long"));
    }
    const ended = t.ended_ms ? `, in ${took(t.ended_ms - t.started_ms)}` : "";
    const notes = t.notes ?? [];
    const calls = t.termaxa?.calls ?? [];
    const ran = t.ran ?? [];
    page.replaceChildren(...[
      away(),
      said_,
      h("p.did", null, did(t), ended, t.ended_ms && `, ${age(t.ended_ms) === "now" ? "just now" : `${age(t.ended_ms)} ago`}`),
      t.after && h("p.verdict", { "data-is": "look" }, h("b", null, "Built on another: "), `turn ${t.after.turn} of ${t.after.name || t.after.terminal} still waits, and this may rest on it.`),
      notes.map(verdict),
      t.files.length > 0 && h("section.part", null, h("h2", null, "What changed"), t.files.map(file)),
      ran.length > 0 && h("section.part", null, h("h2", null, `What it ran (${ran.length + (t.ran_more ?? 0)})`),
        h("ul.ran", null, ran.map((r) => h("li", { "data-ok": r.ok === false ? "no" : null },
          h("span", null, r.ok === false ? "✗" : SHELL.test(r.tool) ? "$" : "·"),
          h("div", null, SHELL.test(r.tool) ? r.what : `${r.tool} ${r.what}`),
          r.error && h("small", null, r.error))))),
      calls.length > 0 && h("section.part", null, h("h2", null, `Termaxa (${t.termaxa.judged} judged)`),
        h("ul.ran", null, calls.map((c) => h("li", { "data-ok": c.decision === "deny" ? "no" : null },
          h("span", null, c.decision === "deny" ? "✗" : "·"),
          h("div", null, c.command),
          h("small", null, termaxaSaid(c)))))),
    ].flat().filter(Boolean));
    const act = (action, words, kind) => h(`button.act.${kind}`, {
      onclick: async (e) => {
        e.currentTarget.disabled = true;
        await review(t, action);
        load();
      },
    }, words);
    const choices = {
      unreviewed: [act("undo", "Undo", "undo"), act("keep", "Keep", "keep")],
      kept: [h("p", null, t.auto_kept ? "Kept by Odnu" : "Kept"), act("undo", "Undo", "undo")],
      undone: [h("p", null, "Undone"), act("redo", "Redo", "small")],
    }[t.review];
    foot.hidden = !choices;
    foot.replaceChildren(...(choices ?? []));
  }

  build();
  load();
  return {
    el,
    heard: (which, what) => {
      if (at.up && (what.includes("up") || (which === id && what.includes("turns")))) load();
    },
  };
}

function termaxaSaid(c) {
  const would = c.enforced ? "" : "would have been ";
  const what = { deny: `${would}refused`, ask: `${would}asked about`, allow: "allowed" }[c.decision] ?? c.decision;
  return [sentence(what), c.reason && sentence(c.reason), c.copied && `Copied first: ${c.copied}.`].filter(Boolean).join(" ");
}

const DIFF_MAX = 1500;

/** "@@ -3,7 +3,9 @@ def due" as "line 3  def due": in what is there now, or was. */
function where(hunk) {
  const m = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,(\d+))? @@ ?(.*)$/.exec(hunk);
  return m ? `line ${m[3] === "0" ? m[1] : m[2]}  ${m[4]}` : hunk;
}

function diff(text, cut) {
  const lines = text.split("\n");
  const start = lines.findIndex((l) => l.startsWith("@@"));
  if (start < 0) return [h("div.at", null, lines.some((l) => l.startsWith("Binary")) ? "Not text: nothing to show here." : "No lines changed.")];
  const body = lines.slice(start);
  if (body.at(-1) === "") body.pop();
  const kinds = { "+": "add", "-": "del", "@": "at", "\\": "at" };
  const rows = body.slice(0, DIFF_MAX).map((l) => h(`div${kinds[l[0]] ? `.${kinds[l[0]]}` : ""}`, null, l[0] === "@" ? where(l) : l));
  if (cut || body.length > DIFF_MAX) rows.push(h("div.at", null, "There is more: odnu diff on the computer shows all of it."));
  return rows;
}

// ---------------------------------------------------------------- a new agent

function fresh() {
  const el = h("main.page");
  const choice = { root: null, agent: "claude", own: false };
  const folder = h("input.folder", {
    placeholder: "~/code/app", autocapitalize: "none", autocomplete: "off", spellcheck: "false", "aria-label": "The folder",
  });
  let last = "";
  const draws = () => {
    const terms = list();
    const roots = new Map();
    for (const t of terms) if (t.project) roots.set(t.project.root, t.project.name);
    const base = (t) => (t.argv[0] ?? "").split("/").at(-1);
    const agents = [...new Set(["claude", ...terms.filter((t) => t.board.agent && !t.wrapped).map(base)])].filter(Boolean);
    // Made again only when there is something else to choose from.
    const choices = JSON.stringify([[...roots], agents, at.up]);
    if (choices === last) return;
    last = choices;
    if (!roots.has(choice.root) && choice.root !== "") choice.root = roots.keys().next().value ?? "";
    const pick = (name, value, title, words) => h("label", null,
      h("input", { type: "radio", name, checked: choice[name] === value, onchange: () => (choice[name] = value) }),
      h("span", null, h("b", null, title), words && h("small", null, words)));
    folder.onfocus = () => folder.closest("label").querySelector("input[type=radio]").click();
    const start = async (e) => {
      e.currentTarget.disabled = true;
      const button = e.currentTarget;
      // A folder written without a start is one in the home folder.
      const cwd = choice.root || folder.value.trim().replace(/^(?![~/])/, "~/");
      const params = { argv: choice.agent === "" ? [] : [choice.agent], cwd, cols: 52, rows: 36 };
      if (choice.own && choice.agent !== "") params.worktree = "";
      const t = await attempt(() => call("terminal.run", params).catch((e) => {
        throw new Error(e.message.replace(/^Cwd (.+) is not a directory\.$/, "There is no folder $1 on the computer."));
      }));
      button.disabled = false;
      if (t) location.hash = `#/t/${encodeURIComponent(t.id)}`;
    };
    el.replaceChildren(...[
      away(),
      h("h1", null, "Start an agent"),
      h("section.part", null, h("h2", null, "Where"),
        h("div.pick", null,
          [...roots].map(([root, name]) => pick("root", root, name, root.replace(/^\/(?:home|Users)\/[^/]+/, "~"))),
          pick("root", "", "Another folder", folder))),
      h("section.part", null, h("h2", null, "What"),
        h("div.pick", null, agents.map((a) => pick("agent", a, a)), pick("agent", "", "A shell"))),
      h("section.part", null, h("h2", null, "How"),
        h("div.pick", null, h("label", null,
          h("input", { type: "checkbox", checked: choice.own, onchange: (e) => (choice.own = e.currentTarget.checked) }),
          h("span", null, h("b", null, "In a copy of its own"), h("small", null, "A git worktree, so it and the others don't touch each other's files."))))),
      h("button.act.go.wide", { onclick: start }, "Start it"),
    ].flat().filter(Boolean));
    document.title = "Start an agent · Odnu";
  };
  return { el, tab: "new", draw: draws };
}

// ---------------------------------------------------------------- phones

function phones() {
  const page = h("main.page.one");
  const el = h("div", null, bar("#/", h("div", null, h("b", null, at.machine), h("small", null, at.version && `Odnu ${at.version}`))), page);
  const load = async () => {
    const s = await attempt(() => Promise.all([call("phone.status"), post("/notify", {}, 20_000)]));
    if (!s || view?.el !== el) return;
    const [{ phones }, told] = s;
    const out = async (p) => {
      const mine = p.id === at.me?.id;
      const yes = await sure(mine ? "Unpair this phone?" : `Unpair ${p.name}?`,
        mine ? "It needs a new code from the computer to come back." : "It can't use Odnu any more, from now on.", "Unpair");
      if (!yes) return;
      const done = await attempt(() => call("phone.unpair", { id: p.id }));
      if (done && mine) door();
      else load();
    };
    page.replaceChildren(
      h("h1", null, "Notifications"),
      h("section.told", null, buzzes(told, load)),
      h("h1", null, "Phones that can use Odnu"),
      h("ul.part", null, phones.map((p) => h("li.turn", null,
        h("div.top", null, h("span", null, p.id === at.me?.id ? "this one" : p.open ? "open now" : `seen ${age(p.seen_ms) === "now" ? "just now" : `${age(p.seen_ms)} ago`}`)),
        h("p.asked", null, p.name),
        h("div.pair", null, h("button.act.small.bad", { onclick: () => out(p) }, "Unpair"))))),
      h("p.empty", null, "Each can do what you can do at the computer. To pair another, run ", h("code", null, "odnu phone"), " there."));
  };
  load();
  document.title = "Phones · Odnu";
  return { el };
}

/** Whether this phone is told when an agent needs you, and what to do about it. */
function buzzes({ on: told, away_s: away }, load) {
  if (!canBeTold) {
    return h("p", null, /iPhone|iPad/.test(navigator.userAgent)
      ? "For this phone to buzz when an agent needs you, open Odnu from the Home Screen: Share, then Add to Home Screen."
      : "This browser can't show notifications.");
  }
  const does = (work, words) => h("button.act.small", {
    onclick: async (e) => {
      e.currentTarget.disabled = true;
      await work();
      load();
    },
  }, words);
  const quiet = away >= 60 ? some(Math.round(away / 60), "minute") : some(away, "second");
  const on = told && Notification.permission === "granted";
  return [
    h("p", null, Notification.permission === "denied"
      ? KEPT_OFF
      : `This phone ${on ? "buzzes" : "can buzz"} when an agent needs you${away > 0 ? ` and nobody has typed at the computer for ${quiet}` : ""}.`),
    h("div.pair", null, on ? [does(turnOn, "Try it"), does(turnOff, "Turn off")] : does(turnOn, "Turn on")),
  ];
}

// ---------------------------------------------------------------- the door

async function called() {
  const model = await navigator.userAgentData?.getHighEntropyValues?.(["model"]).then((v) => v.model).catch(() => "");
  if (model) return model;
  const ua = navigator.userAgent;
  return ["iPhone", "iPad", "Android", "Mac", "Windows"].find((n) => ua.includes(n))?.replace("Android", "Android phone") ?? "Phone";
}

/** The code in the address, as the computer's picture has it. It is never sent there. */
const scanned = () => /^#pair=([0-9A-Za-z-]{8,9})$/.exec(location.hash)?.[1] ?? "";

/** Ask to be let in: what Odnu answers, `{ id, name, key }` or `{ refused }`. */
async function knock(code, name) {
  const answer = await ask("/pair", { code, name }, 15_000);
  const body = await answer.json().catch(() => ({}));
  if (answer.ok) {
    half = body.key;
    remember("key", half);
    remember("told", null);
  }
  return { refused: answer.ok ? "" : `Odnu answered ${answer.status}`, ...body };
}

/** This phone isn't paired: ask for the code on the computer. */
function door() {
  stopListening?.();
  stopListening = null;
  view?.close?.();
  const given = scanned();
  const code = h("input.code", { value: given, placeholder: "K7QM-2XVF", maxlength: 9, autocomplete: "one-time-code", autocapitalize: "characters", spellcheck: "false", inputmode: "text", "aria-label": "The code" });
  const name = h("input", { value: "", maxlength: 40, autocomplete: "off" });
  called().then((n) => (name.value ||= n));
  const wrong = h("p.wrong", { role: "alert" });
  const button = h("button.act.go.wide", null, "Pair this phone");
  const apple = /iPhone|iPad/.test(navigator.userAgent) && !navigator.standalone;
  const enter = async (e) => {
    e.preventDefault();
    button.disabled = true;
    wrong.textContent = "";
    try {
      const { refused } = await knock(code.value, name.value);
      if (!refused) {
        history.replaceState(null, "", "/#/");
        listen();
        go();
        return;
      }
      wrong.textContent = sentence(refused);
    } catch {
      wrong.textContent = "No answer from the computer. Is Tailscale on here?";
    }
    button.disabled = false;
  };
  const el = h("main.page.door", null,
    h("span.trail", { "aria-hidden": "true" }, h("i"), h("i"), h("i"), h("i")),
    h("h1", null, given ? "Use Odnu on this phone?" : "This phone isn't paired yet"),
    h("p", null, given
      ? "It will see your agents' terminals, and type in them, as you do at the computer."
      : ["On the computer, run ", h("code", null, "odnu phone"), ". Scan what it shows, or type its code here."]),
    apple && h("p", null, "On an iPhone, add this page to the Home Screen first (Share, then Add to Home Screen), and type the code there."),
    h("form", { onsubmit: enter },
      h("label", null, "The code", code), h("label", null, "What to call this phone", name), wrong, button));
  view = { el };
  app.replaceChildren(el);
  document.title = "Pair · Odnu";
}

// ---------------------------------------------------------------- off it goes

const vv = window.visualViewport;
if (vv) {
  const sized = () => {
    document.documentElement.style.setProperty("--h", `${vv.height}px`);
    document.documentElement.style.setProperty("--top", `${vv.offsetTop}px`);
  };
  vv.addEventListener("resize", sized);
  vv.addEventListener("scroll", sized);
  sized();
}

addEventListener("hashchange", () => stopListening && go());

let inside = remember("key") !== null;
if (inside && scanned()) {
  // Scanned by a phone that is in already: it gets a new key, and the computer stops
  // waiting.
  const answer = await ask("/rpc", { method: "phone.status" }, 8000).catch(() => null);
  if (answer?.ok) await knock(scanned(), "").catch(() => {});
  if (answer?.status === 401) inside = false;
  else history.replaceState(null, "", "/#/");
}
if (inside) {
  listen();
  go();
} else {
  door();
}

navigator.serviceWorker?.register("/sw.js").catch(() => {});
