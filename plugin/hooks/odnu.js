// What the pane and the commands ask the Odnu on this computer. The pane speaks the one
// protocol every client of Odnu's speaks: https://odnu.dev/docs/protocol.html

export const INSTALL = "https://odnu.dev/docs/install.html";

/** No terminal by that id, or no turn by that number. */
const NOT_FOUND = 1;

const MISSING = `This needs the odnu program, which isn't on this computer. Install it: ${INSTALL}`;

/** Runs `odnu` with these arguments and this input. What goes wrong here is told as a
    sentence to show. */
export async function run($, args, stdin) {
  if (await windows($)) return runOnWindows($, args, stdin);
  const r = await $.process.run(["sh", `${$.plugin.root}/scripts/odnu.sh`, ...args], { stdin });
  if (r.exitCode === 127) throw new Error(MISSING);
  return r;
}

/** Whether Claude Code runs on Windows itself, where there's no `sh` it can start. Windows
    names itself in OS, for every program; WSL is Linux, and doesn't. */
let onWindows = null;

async function windows($) {
  onWindows ??= (await $.env.get("OS")) === "Windows_NT";
  return onWindows;
}

/** The odnu.exe that answered last, on Windows. */
let exe = null;

/** On Windows the module runs odnu.exe itself: the one it ran last, or else the first that
    starts of those `places` finds. */
async function runOnWindows($, args, stdin) {
  if (exe) {
    try {
      return await $.process.run([exe, ...args], { stdin });
    } catch {
      exe = null; // gone since: look again
    }
  }
  for (const odnu of await places($)) {
    try {
      const r = await $.process.run([odnu, ...args], { stdin });
      exe = odnu;
      return r;
    } catch {
      // Not there, or it doesn't start: the next one.
    }
  }
  throw new Error(MISSING);
}

/** Where odnu.exe may be on Windows, in order: on PATH, then where install.ps1 and cargo put
    it. Never in the folder Claude Code works in, where Windows would look first for a bare
    name: where.exe looks on PATH alone. */
async function places($) {
  const system = (await $.env.get("SystemRoot")) || "C:\\Windows";
  const home = await $.env.get("USERPROFILE");
  const found = [];
  try {
    const where = await $.process.run([`${system}\\System32\\where.exe`, "$PATH:odnu.exe"]);
    if (where.exitCode === 0) found.push(...where.stdout.split(/\r?\n/).filter((line) => line.trim() !== ""));
  } catch {
    // No where.exe: the places install.ps1 and cargo use.
  }
  if (home) found.push(`${home}\\.local\\bin\\odnu.exe`, `${home}\\.cargo\\bin\\odnu.exe`);
  return found;
}

/** Text as it can be shown. What nobody can see is left out, or where words can hide in it,
    marked: the same as Odnu does everywhere else (src/visible.rs). */
export const plain = (text) =>
  text
    .replace(/[\u200b\u2060\ufeff\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu, (c) => `⟨U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}⟩`)
    .replace(/[^\P{Cc}\t\n]|[\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/gu, "");

/** All text in an answer is made plain, but for paths, which Odnu is asked about again. Only
    a diff keeps its tabs. */
const shown = (name, value) => {
  if (typeof value !== "string" || name === "path") return value;
  return name === "diff" ? plain(value) : plain(value).replaceAll("\t", "  ");
};

/** What Odnu answers to each request, `[method, params]`: `{ result }` or `{ error }`. */
export async function call($, requests) {
  const lines = requests.map(([method, params], id) => JSON.stringify({ jsonrpc: "2.0", id, method, params }));
  const { stdout, stderr } = await run($, ["connect"], `${lines.join("\n")}\n`);
  const answers = stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line, shown));
  return requests.map((_, id) => {
    const answer = answers.find((a) => a.id === id);
    if (!answer) throw new Error(stderr.trim().replace(/^odnu: /, "") || "Odnu didn't answer.");
    return answer;
  });
}

/** The terminal Odnu records this Claude Code as: the one with its process, or the one of
    Odnu's own that it runs in. */
async function own($) {
  const { CLAUDE_PID } = await $.process.hookEnv();
  const named = await $.env.get("ODNU_TERMINAL_ID");
  const [hello, terminals] = await call($, [["hello", { client: "claude-code" }], ["terminal.list", {}]]);
  if (!hello.result.features.includes("agent.event")) {
    throw new Error(`This needs Odnu 0.28 or later, and ${hello.result.version} is running. Update it (${INSTALL}), then run \`odnu server stop\` once: what runs in Odnu keeps running.`);
  }
  const all = terminals.result;
  return all.find((t) => String(t.pid) === CLAUDE_PID) ?? all.find((t) => t.id === named) ?? null;
}

let me = null;

/** The latest turns of this Claude Code, at most this many, the latest last. `waits` says
    whether they wait for a person's review, as in Odnu's own terminals. */
export async function latest($, limit) {
  for (const again of [true, false]) {
    me ??= await own($);
    if (!me) break;
    const [{ result, error }] = await call($, [["turns.list", { id: me.id, limit }]]);
    if (result) return { turns: result, waits: !me.outside };
    // Removed since, and it may be recorded as another one by now.
    if (error.code !== NOT_FOUND) throw new Error(error.message);
    me = null;
    if (!again) break;
  }
  return { turns: [], waits: false };
}
