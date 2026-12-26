// One file's diff, as the pane shows it.

/** The most lines of one file's diff that are drawn, and the most of one line. */
const LINES = 400;
const WIDE = 500;

/** What a diff says that has no lines to show, by how a line of it begins. */
const WITHOUT = [
  ["Binary files ", "Not text: nothing to show here."],
  ["new file mode ", "An empty file."],
  ["deleted file mode ", "It was empty."],
  ["new mode ", "Only its permissions changed."],
];

/** What git's diff of one file says, as `{ hunks, more }`: its hunks, and how many lines
    were left out; or as `{ says }` where there are no lines to show. */
export function read(text, most = LINES) {
  const lines = text.split("\n");
  if (lines.at(-1) === "") lines.pop();
  const start = lines.findIndex((l) => l.startsWith("@@ "));
  if (start < 0) {
    const [, says] = WITHOUT.find(([begins]) => lines.some((l) => l.startsWith(begins))) ?? [];
    return { says: says ?? "No lines changed." };
  }
  const body = lines.slice(start);
  const hunks = body.slice(0, most);
  if (hunks.length < body.length) close(hunks);
  const cut = (l) => (l.length > WIDE ? `${l.slice(0, WIDE)}…` : l);
  return { hunks: hunks.map(cut).join("\n"), more: body.length - hunks.length };
}

/** Makes the last hunk's header count the lines that are left of it, or the hunk can't be
    read as one. */
function close(hunks) {
  const at = hunks.findLastIndex((l) => l.startsWith("@@ "));
  const rest = hunks.slice(at + 1);
  const count = (...marks) => rest.filter((l) => marks.includes(l[0])).length;
  const [, from, to, tail] = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? (@@.*)$/.exec(hunks[at]);
  hunks[at] = `@@ -${from},${count(" ", "-")} +${to},${count(" ", "+")} ${tail}`;
}
