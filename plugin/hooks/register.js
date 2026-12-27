// This conversation's turns, where they can be clicked: an Undo at the end of each turn that
// changed files, and a pane with all of them and their diffs. And what `/odnu:undo`,
// `/odnu:redo` and `/odnu:turns` answer.
//
// The turns are recorded by the hooks in hooks.json, which work where this doesn't: in
// `claude -p`, and in a Claude Code that loads no mods. There they answer the commands too.

import { read } from "./diff.js";
import { changed, closing, key, pane } from "./draw.js";
import { INSTALL, call, latest, run } from "./odnu.js";

const PANE = "odnu-turns";
/** The turns that are read, and how many more each "Show earlier turns" adds. */
const TURNS = 30;
/** How often the open pane looks for what changed elsewhere: an undo on the phone, a review. */
const EVERY_MS = 4000;
/** The files of a turn that are unfolded at first are this many at most, and hold about this
    many changed lines. */
const UNFOLDED = { files: 20, lines: 200 };
/** A turn that started within this time of Claude Code's word for it is the same one. */
const JUST_MS = 10_000;
/** The narrowest terminal that seats a pane beside the conversation. */
const DOCKS = 110;
/** The latest lines whose turn is kept, for conversations that are taken up again. */
const KEPT = 2000;

/** What is known, for draw.js. */
const at = {
  /** The turns here by key, the latest last, and whether there are earlier ones. Null until
      they were read once. */
  turns: null,
  earlier: false,
  /** They wait for a person's review, as in Odnu's own terminals. */
  waits: false,
  /** Why they can't be read. */
  trouble: null,
  /** The turn that is being undone or brought back, and what came of the last one. */
  doing: null,
  said: null,
  /** The open pane: `shows`, the turn that was clicked; `diffs`, its unfolded files; and
      `limit`, how many turns are listed. */
  pane: null,
};

/** The turn under way as `{ key, durationMs }`, then the one that just ended, and at last,
    with its `line`, the turn of each line that closes one in the conversation, by that id. */
let now = null;
let ended = null;
const closed = new Map();
/** The turns of lines from before, until they are read together. */
const older = [];

/** The reads asked for and the latest that was answered, and what it said. */
let asks = 0;
let heard = 0;
let last = "";
let timer = null;
/** The widest the conversation has been: the terminal's own width. Beside a pane, such as
    Claude Code's own diff, the conversation is only told of its part. */
let widest = 0;

const redraw = ($) => $.ui.invalidate("ui.render");

/** Adds these turns to what is known, each as it is now. */
function learn(turns) {
  const all = new Map(at.turns);
  for (const t of turns) all.set(key(t), t);
  at.turns = new Map([...all].sort(([, a], [, b]) => a.started_ms - b.started_ms));
}

/** Reads the turns again, and draws them if anything changed. */
async function refresh($) {
  const limit = at.pane?.limit ?? TURNS;
  const nth = ++asks;
  let news;
  try {
    news = { ...(await latest($, limit + 1)), trouble: null };
  } catch (err) {
    news = { turns: [], waits: at.waits, trouble: err.message };
  }
  // An answer that a later one overtook is out of date.
  if (nth < heard) return;
  heard = nth;
  const said = JSON.stringify([news, limit]);
  if (said === last) return;
  last = said;
  learn(news.turns);
  Object.assign(at, { earlier: news.turns.length > limit, waits: news.waits, trouble: news.trouble });
  // What was said of a turn that was brought back since, or undone again.
  const undone = at.turns.get(at.said?.key)?.review === "undone";
  if (at.said?.r?.applied && undone !== (at.said.does === "undo")) at.said = null;
  redraw($);
}

/** Whether anything here shows turns: the pane, or the lines of a conversation in a terminal. */
const seen = async ($) => at.pane || (await $.session.surfaces()).includes("terminal");

/** A turn starts. Odnu's own hook has run by now, so Odnu's latest turn is this one, unless
    the hook failed: then it is an earlier one. */
async function starts($) {
  // Claude hears of an undo with this prompt.
  at.said = null;
  const turn = { key: null, durationMs: null };
  now = turn;
  const began = await $.clock.now();
  if (!(await seen($))) return;
  await refresh($);
  const t = [...at.turns.values()].at(-1);
  const isNew = t && (t.review === "open" || t.started_ms > began - JUST_MS) && ![...closed.values()].some((c) => c.key === key(t));
  if (isNew) turn.key = key(t);
}

/** It ended. Odnu's hook runs after this hears of it, and a large repository takes its time,
    so the turn is read until it is recorded, less and less often. */
async function ends($, { durationMs, reason }) {
  // An undo that was refused for it can be asked for again.
  if (at.said?.r?.busy?.length) at.said = null;
  const turn = now && Object.assign(now, { durationMs });
  ended = turn;
  now = null;
  if (!(await seen($))) return;
  for (let wait = 150; wait < 10_000; wait *= 1.2) {
    await refresh($);
    if (at.turns.get(turn?.key)?.review !== "open") break;
    await $.clock.sleep(wait);
  }
  if (!turn) return;
  await keep($, turn);
  // A turn that was stopped, or cut off by an error, has no line of Claude Code's to close it.
  const t = at.turns.get(turn.key);
  if (reason !== "answer" && !turn.line && !now && t && changed(t)) await $.ui.place({ id: turn.key.replace("/", "-") });
}

/** Keeps which turn a line closes, once both are known: the conversation can be taken up
    again, in another process, and is by `/tui`. */
async function keep($, { line, key: k }) {
  const t = at.turns?.get(k);
  if (!line || !t || !changed(t)) return;
  try {
    await $.store.set(line, k);
    const lines = await $.store.keys();
    if (lines.length > KEPT) await $.store.delete(lines[0]);
  } catch {
    // Another Claude Code was writing. The line has its Undo for as long as this one runs.
  }
}

/** Finds the turn that a line from before closes, if it was kept. A line can also be drawn
    a moment before its turn is said to be over: then it is `during` that turn. */
async function recall($, line) {
  closed.set(line, { key: null, during: now });
  const k = await $.store.get(line);
  if (!k) return;
  closed.set(line, { key: k });
  if (older.push(k) > 1) return;
  await $.clock.sleep(20);
  const requests = older.splice(0).map((one) => ["turns.list", { id: one.split("/")[0], turn: Number(one.split("/")[1]) }]);
  const answers = await call($, requests).catch(() => []);
  learn(answers.flatMap(({ result }) => result ?? []));
  redraw($);
}

/** Reads the diffs of these files of a turn. */
async function unfold($, t, paths) {
  const shown = at.pane;
  const requests = paths.map((path) => ["turns.diff", { id: t.terminal, turn: t.turn, path }]);
  const answers = await call($, requests).catch((error) => paths.map(() => ({ error })));
  if (at.pane !== shown || shown.shows !== key(t)) return;
  paths.forEach((path, i) => {
    const { result, error } = answers[i];
    shown.diffs.set(path, error ? { says: error.message } : read(result.diff));
  });
  redraw($);
}

/** Moves the pane's view, and the keyboard where the pane has it, to one of its buttons. */
async function land($, button, to) {
  try {
    await $.ui.focus({ requestId: PANE, key: button });
    await $.ui.scroll({ in: PANE, to });
  } catch {
    // What is shown is right all the same.
  }
}

/** Shows one turn in the pane, or with null the list, at the turn that was shown. */
async function show($, t) {
  const back = `turn ${at.pane.shows}`;
  Object.assign(at.pane, { shows: t && key(t), diffs: new Map() });
  redraw($);
  if (t) land($, "back", "start");
  else land($, back, { key: back });
  let left = UNFOLDED.lines;
  const first = t?.files.slice(0, UNFOLDED.files).filter((f, i) => (left -= (f.added ?? 0) + (f.removed ?? 0)) > 0 || i === 0) ?? [];
  if (first.length > 0) await unfold($, t, first.map((f) => f.path));
}

/** Undoes a turn, brings it back, or keeps it. */
async function review($, t, does, force) {
  if (at.doing) return;
  Object.assign(at, { doing: key(t), said: null });
  redraw($);
  const request = ["turns.review", { id: t.terminal, turn: t.turn, action: does, force }];
  const [{ result, error }] = await call($, [request]).catch((err) => [{ error: err }]);
  at.doing = null;
  if (error) at.said = { key: key(t), error: error.message };
  else if (does !== "keep") at.said = { key: key(t), does, force, r: result };
  redraw($);
  await refresh($);
}

/** How the pane asks to be seated. Beside the conversation it stays, and the prompt keeps
    the keyboard. A smaller terminal gives it the window, or the room above the prompt, until
    Escape. */
function seat(surface, { isFullscreen, columns }) {
  if (surface !== "terminal" || (isFullscreen && columns >= DOCKS)) return {};
  return { focus: true, closeOnEscape: true, ...(isFullscreen ? { placement: "full" } : { rows: 16 }) };
}

/** Whether a person sees the pane: it can be open behind another, such as Claude Code's own
    diff. */
const inFront = async ($) => at.pane !== null && (await $.ui.panes()).some((p) => p.isShown);

/** Opens the pane. False where there is nothing to draw it on. */
async function open($, asks) {
  at.pane = { shows: null, diffs: new Map(), limit: TURNS };
  const { isPlaced } = await $.ui.open({ id: PANE, title: "Turns", ...asks });
  if (!isPlaced) {
    await $.ui.close({ id: PANE });
    return false;
  }
  timer = $.clock.every(EVERY_MS, () => refresh($));
  // It may still have what it showed when it was closed.
  redraw($);
  await refresh($);
  return true;
}

/** What a click does. */
function acts($, { surface, viewport }) {
  return {
    show: (t) => show($, t),
    see: async (t) => {
      if (!(await inFront($))) {
        await $.ui.close({ id: PANE });
        if (!(await open($, seat(surface, { ...viewport, columns: Math.max(widest, viewport.columns) })))) return;
      }
      await show($, t);
    },
    unfold: (t, path) => (at.pane.diffs.delete(path) ? redraw($) : unfold($, t, [path])),
    review: (t, does, force) => review($, t, does, force),
    leave: () => {
      at.said = null;
      redraw($);
    },
    earlier: () => {
      at.pane.limit += TURNS;
      return refresh($);
    },
  };
}

/** What a command answers: what `odnu` answers the hook that a prompt goes through. Claude
    Code draws a command's text as Markdown. */
async function answer($, command, args) {
  const event = { hook_event_name: "UserPromptSubmit", prompt: `/${command} ${args}`, cwd: await $.session.cwd(), answer_as: "markdown" };
  try {
    const { stdout } = await run($, ["hook", "claude-code"], JSON.stringify(event));
    if (stdout) return JSON.parse(stdout).reason;
    return `This needs Odnu 0.28 or later, and the one on this computer is older. Update it: ${INSTALL}`;
  } catch (err) {
    return err.message;
  }
}

export function register(on) {
  // `/odnu` alone opens the pane too. With words after it, it is the skill's: a request to
  // Claude.
  on("command.run", { command: ["odnu:turns", "odnu:odnu"] }, async ($, e, next) => {
    if (e.command === "odnu:odnu" && e.args.trim() !== "") return next(e);
    const front = await inFront($);
    await $.ui.close({ id: PANE });
    if (front) return {};
    const [surface] = await $.session.surfaces();
    if (await open($, seat(surface, e.presentation))) return {};
    return { text: await answer($, "odnu:turns", ""), isTextDisplayOnly: true };
  });

  on("command.run", { command: ["odnu:undo", "odnu:redo"] }, async ($, e) => {
    const text = await answer($, e.command, e.args);
    if (await seen($)) refresh($);
    return { text, isTextDisplayOnly: true };
  });

  on("ui.close", { id: PANE }, async ($, e, next) => {
    timer?.cancel();
    at.pane = null;
    return next(e);
  });

  on("turn.start", async ($, e, next) => {
    if (e.agentId === undefined) starts($);
    return next(e);
  });

  on("turn.complete", async ($, e, next) => {
    if (e.agentId === undefined) ends($, e);
    return next(e);
  });

  on("ui.render", { component: "PromptHint" }, async ($, e, next) => {
    widest = Math.max(widest, e.viewport?.columns ?? 0);
    return next(e);
  });

  on("ui.render", { component: "TurnDuration" }, async ($, e, next) => {
    const theirs = await next(e);
    const known = closed.get(e.requestId);
    if (ended?.durationMs === e.props.durationMs && (!known || known.during === ended)) {
      const turn = Object.assign(ended, { line: e.requestId });
      closed.set(e.requestId, turn);
      ended = null;
      keep($, turn);
    } else if (!known) {
      recall($, e.requestId);
    }
    const t = at.turns?.get(closed.get(e.requestId)?.key);
    if (!e.viewport || !t || !changed(t)) return theirs;
    // Claude Code's own words on it are no longer than "✻ Baked for 12m 34s · done 12:34 PM".
    const room = e.viewport.columns - e.props.word.length - 34;
    return closing($.ui.resolve(e), theirs, at, t, room, e.viewport.isFullscreen && acts($, e));
  });

  on("ui.render", { component: "Placed" }, async ($, e, next) => {
    const t = e.props.plugin === $.plugin.name && at.turns?.get(e.props.id.replace("-", "/"));
    if (!e.viewport || !t) return next(e);
    const ui = $.ui.resolve(e);
    return closing(ui, ui.Text({ children: [""] }), at, t, e.viewport.columns, e.viewport.isFullscreen && acts($, e));
  });

  on("ui.render", { component: "Pane" }, async ($, e, next) => {
    if (e.requestId !== PANE || !at.pane) return next(e);
    return pane($.ui.resolve(e), at, acts($, e), await $.clock.now(), e.props.placement);
  });
}
