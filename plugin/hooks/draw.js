// What is drawn: the pane, and the end of the line that closes a turn in the conversation.
// Nothing here asks Odnu or changes anything. It draws `at`, what is known (register.js),
// with the elements of the app it is drawn in, and what is pressed calls one of `act`.

import { plain } from "./odnu.js";

/** The most files of a turn that are listed: an app draws only so much in one pane. */
const FILES = 200;

const some = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
const sentence = (text) => `${text[0].toUpperCase()}${text.slice(1).replace(/\.$/, "")}.`;
/** A path as a shell takes it. */
const quoted = (path) => (/^[\w./-]+$/.test(path) ? path : `'${path.replaceAll("'", "'\\''")}'`);
const list = (names) => (names.length > 3 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more` : names.join(", "));

/** A turn's name: numbers begin again in another terminal. */
export const key = (t) => `${t.terminal}/${t.turn}`;

/** What a turn was asked, on one line. */
const asked = (t) => t.input.trim().split("\n")[0] || "(started by Claude)";

/** When a turn ended, as Claude Code says it under an answer. */
function when(t, now) {
  const ended = new Date(t.ended_ms ?? t.started_ms);
  const time = ended.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (ended.toDateString() === new Date(now).toDateString()) return time;
  return `${ended.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}

/** How many lines came and went: +24 −6. */
const counts = ({ added, removed }) => [["success", added && ` +${added}`], ["error", removed && ` −${removed}`]].filter(([, n]) => n);
const lines = ({ Text }, of) => counts(of).map(([color, n]) => Text({ color, children: [n] }));

/** What a turn changed, in a few words. */
function did(ui, t) {
  if (t.review === "empty") return [t.error ? `not recorded: ${t.error}` : "changed no files"];
  return [t.files.length === 1 ? plain(t.files[0].path) : some(t.files.length, "file"), ...lines(ui, t)];
}

/** What a review found: of several notes, the one Odnu lets speak for the turn. */
function verdict({ Text }, t, whole) {
  const notes = t.notes ?? [];
  const flag = notes.find((n) => n.by === "odnu" && ["look", "problem"].includes(n.verdict));
  const n = flag ?? notes.findLast((x) => x.verdict) ?? notes.at(-1);
  if (!n || t.review === "undone") return null;
  const [says, color] = { ok: ["Fine", "success"], look: ["Worth a look", "warning"], problem: ["A problem", "error"] }[n.verdict] ?? ["Note", "text"];
  return Text({
    ...(whole ? {} : { wrap: "truncate-end" }),
    children: [Text({ color, children: [`${says} (${n.by}): `] }), whole ? n.text : n.text.split("\n")[0]],
  });
}

/** Whether a turn changed files, and Odnu has recorded them: one that just ended is still
    "open". */
export const changed = (t) => !["open", "empty"].includes(t.review);

/** Undo or Redo, where there is something to take back or to bring back. */
function action({ Text, Button }, at, t, act) {
  if (!changed(t)) return null;
  if (at.doing === key(t)) return Text({ dimColor: true, children: ["one moment"] });
  const does = t.review === "undone" ? "redo" : "undo";
  return Button({ key: `${does} ${key(t)}`, label: does === "undo" ? "Undo" : "Redo", onPress: () => act.review(t, does, false) });
}

/** What the last undo or redo of a turn did, or why it did nothing. */
function said({ Box, Text, Button }, at, t, act) {
  if (at.said?.key !== key(t)) return null;
  const { does, force, r, error } = at.said;
  if (error) return Text({ color: "warning", children: [sentence(error)] });
  if (r.applied) {
    const parts = [
      does === "undo" ? "Undone. Claude hears of it with your next message." : "What it changed is in the files again.",
      r.left?.length && `${some(r.left.length, "file")} of another agent's stayed.`,
      r.skipped?.length && `Left as they are: ${list(r.skipped)}.`,
      force && r.conflicts?.length && `What was there is kept: git restore --source=${r.backup.slice(0, 12)} -- ${r.conflicts.slice(0, 3).map(quoted).join(" ")}`,
    ];
    return Text({ color: "success", children: [parts.filter(Boolean).join(" ")] });
  }
  const verb = does === "undo" ? "Undo" : "Redo";
  const kept = "What is there now is kept in a backup if you go on.";
  const why = r.busy?.length
    ? `${r.busy.includes(t.terminal) ? "Claude" : "Another agent"} is at work in this folder. Better wait until its turn ends.`
    : r.conflicts?.length
      ? `${list(r.conflicts)} changed after this turn. ${kept}`
      : `Another agent wrote ${list(r.shared ?? [])} too. ${kept}`;
  return Box({
    flexDirection: "column",
    children: [
      Text({ color: "warning", children: [`Not ${does === "undo" ? "undone" : "brought back"}: ${why}`] }),
      Box({
        flexDirection: "row", columnGap: 1,
        children: [
          Button({ key: `anyway ${key(t)}`, label: `${verb} anyway`, onPress: () => act.review(t, does, true) }),
          Button({ key: `leave ${key(t)}`, label: "Leave it", onPress: () => act.leave() }),
        ],
      }),
    ],
  });
}

const under = ({ Box }, by, child) => child && Box({ paddingLeft: by, children: [child] });

/** A turn in the list: what it was asked, what it changed, and Undo. */
function row(ui, at, t, act, now) {
  const { Box, Text, Button } = ui;
  const faint = t.review === "undone" || t.review === "empty";
  const state = t.review === "undone" ? "undone, " : at.waits && t.review === "unreviewed" ? "waits for you, " : "";
  const what = t.review === "open" ? [`working on it since ${when(t, now)}`] : [state, ...did(ui, t), `, ${when(t, now)}`];
  return Box({
    flexDirection: "column",
    children: [
      Box({
        flexDirection: "row", justifyContent: "space-between", columnGap: 2,
        children: [
          Box({
            flexGrow: 1, flexShrink: 1,
            children: [Button({
              key: `turn ${key(t)}`, plain: true, label: `${t.turn}. ${asked(t)}`, onPress: () => act.show(t),
              children: [Box({
                flexDirection: "column",
                children: [
                  Text({ wrap: "truncate-end", dimColor: faint, children: [Text({ dimColor: true, children: [`${String(t.turn).padStart(2)}  `] }), asked(t)] }),
                  Text({ wrap: t.review === "empty" ? "truncate-end" : "truncate-middle", dimColor: true, children: ["    ", ...what] }),
                ],
              })],
            })],
          }),
          action(ui, at, t, act),
        ].filter(Boolean),
      }),
      under(ui, 5, verdict(ui, t, false)),
      under(ui, 5, said(ui, at, t, act)),
    ].filter(Boolean),
  });
}

/** The turns here, the latest first. */
function turns(ui, at, act, now) {
  const { Box, Text, Button } = ui;
  const shown = [...at.turns.values()].slice(-at.pane.limit).reverse();
  if (shown.length === 0) {
    return Text({ dimColor: true, children: ["No turns here yet. Each of Claude's shows up here with what it changed in the files, and an Undo of its own."] });
  }
  return Box({
    flexDirection: "column", rowGap: 1,
    children: [
      ...shown.map((t) => row(ui, at, t, act, now)),
      at.earlier && Button({ key: "earlier", label: "Show earlier turns", onPress: () => act.earlier() }),
      shown.some(changed) &&
        Text({ dimColor: true, children: ["Undo takes back what one turn changed and keeps the rest. Click a turn to see its diff."] }),
    ].filter(Boolean),
  });
}

/** One file of a turn, and its diff where it is unfolded. */
function file({ Box, Text, Button, Code }, at, t, f, i, act) {
  const d = at.pane.diffs.get(f.path);
  const path = plain(f.path);
  const what = { A: " new", D: " deleted" }[f.status];
  return Box({
    flexDirection: "column",
    children: [
      Button({
        key: `file ${i}`, plain: true, label: path, onPress: () => act.unfold(t, f.path),
        children: [d ? "▾ " : "▸ ", path, ...lines({ Text }, f), what && Text({ dimColor: true, children: [what] })].filter(Boolean),
      }),
      d?.hunks && Code({ source: d.hunks, format: "diff", path }),
      d?.says && Text({ dimColor: true, children: [`  ${d.says}`] }),
      d?.more > 0 && Text({ dimColor: true, children: [`  ${some(d.more, "more line")}: odnu diff ${t.terminal} ${t.turn} --path ${path}`] }),
    ].filter(Boolean),
  });
}

/** One turn, whole: what it was asked, what Claude said at its end, and its diff. */
function turn(ui, at, t, act, now) {
  const { Box, Text } = ui;
  const state = { undone: "undone", open: "Claude is working on it" }[t.review];
  return Box({
    flexDirection: "column", rowGap: 1,
    children: [
      said(ui, at, t, act),
      Box({
        flexDirection: "column",
        children: [
          Text({ dimColor: true, children: [[`Turn ${t.turn}`, when(t, now), state].filter(Boolean).join(", ")] }),
          Text({ weight: "bold", maxLines: 8, children: [t.input.trim() || asked(t)] }),
        ],
      }),
      t.end_msg && Text({ dimColor: true, maxLines: 6, children: [t.end_msg.trim()] }),
      verdict(ui, t, true),
      t.review !== "open" && t.files.length !== 1 && Text({ children: did(ui, t) }),
      ...t.files.slice(0, FILES).map((f, i) => file(ui, at, t, f, i, act)),
      t.files.length > FILES && Text({ dimColor: true, children: [`${some(t.files.length - FILES, "more file")}: odnu diff ${t.terminal} ${t.turn}`] }),
    ].filter(Boolean),
  });
}

/** The pane: the list, or the turn that was clicked. In a window of its own the app draws
    the pane's title above it. */
export function pane(ui, at, act, now, placement) {
  const { Box, Text, Button } = ui;
  const t = at.turns?.get(at.pane.shows);
  const waits = t && at.waits && t.review === "unreviewed" && at.doing !== key(t);
  const head = t
    ? [
        Button({ key: "back", plain: true, label: "‹ All turns", onPress: () => act.show(null) }),
        Box({ flexDirection: "row", columnGap: 1, children: [waits && Button({ key: `keep ${key(t)}`, label: "Keep", onPress: () => act.review(t, "keep", false) }), action(ui, at, t, act)].filter(Boolean) }),
      ]
    : placement === "full" ? [] : [Text({ weight: "bold", children: ["Turns"] })];
  const body = at.trouble
    ? Text({ color: "warning", children: [at.trouble] })
    : !at.turns
      ? Text({ dimColor: true, children: ["Asking Odnu"] })
      : t ? turn(ui, at, t, act, now) : turns(ui, at, act, now);
  return Box({
    flexDirection: "column", paddingLeft: 1,
    children: [
      Box({ flexDirection: "row", justifyContent: "space-between", paddingRight: 3, marginBottom: 1, children: head }),
      Box({ flexDirection: "column", overflowY: "scroll", paddingRight: 3, children: [body] }),
    ].slice(head.length > 0 ? 0 : 1),
  });
}

/** The line that closes a turn in the conversation, with what the turn changed and Undo at
    its end; or under it, where that doesn't fit in the `room` the line leaves. Without `act`,
    where nothing can be clicked and no line is drawn twice, the command stands for Undo. */
export function closing(ui, theirs, at, t, room, act) {
  const { Box, Text, Button } = ui;
  const name = plain(t.files[0].path.split("/").at(-1));
  const files = t.files.length > 1 ? some(t.files.length, "file") : name.length > 30 ? `${name.slice(0, 14)}…${name.slice(-15)}` : name;
  const what = act && t.review === "undone" ? `undone, ${files}` : files;
  const command = `/odnu:undo ${t.turn}`;
  const changes = [Text({ dimColor: true, children: [what] }), ...lines(ui, t)];
  const ours = Box({
    flexDirection: "row", flexShrink: 0, columnGap: 2, paddingRight: 1,
    children: act
      ? [Button({ key: `see ${key(t)}`, plain: true, label: `Turn ${t.turn}`, onPress: () => act.see(t), children: changes }), action(ui, at, t, act)]
      : [Text({ children: changes }), Text({ dimColor: true, children: [command] })],
  });
  const needs = [what, ...counts(t).map(([, n]) => n), "  ", act ? "[ Undo ]" : command, " "].join("").length;
  const first = needs > room
    ? [theirs, under(ui, 2, ours)]
    : [Box({ flexDirection: "row", alignItems: "flex-end", children: [Box({ flexGrow: 1, flexShrink: 1, children: [theirs] }), ours] })];
  return Box({ flexDirection: "column", children: [...first, act && under(ui, 2, said(ui, at, t, act))].filter(Boolean) });
}
