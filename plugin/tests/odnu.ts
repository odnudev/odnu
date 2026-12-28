// A stand-in for the odnu on this computer. It answers `odnu connect` as the real one does
// (docs/PROTOCOL.md), from the turns it is given, and keeps what it was asked.

import { mock } from "claude-code/testing";

const NOW = Date.UTC(2026, 11, 26, 9, 30);

/** A turn as Odnu lists it. It changed one file, unless told otherwise. */
export function turn(n: number, more: object = {}) {
  return {
    terminal: "t1", name: "claude", turn: n, state: "finished", review: "kept",
    started_ms: NOW + n * 60_000, ended_ms: NOW + n * 60_000 + 5_000,
    input: `Prompt ${n}`, end_msg: `Done with ${n}.`,
    files: [{ path: `src/${n}.txt`, status: "M", added: 2, removed: 1 }], added: 2, removed: 1,
    ...more,
  };
}

export const nothing = { files: [], added: 0, removed: 0, review: "empty" };

export const DIFF = `diff --git a/x b/x
index 0000001..0000002 100644
--- a/x
+++ b/x
@@ -1,2 +1,3 @@
 stays
-goes
+comes
+comes too
`;

/** What is asked of it, and what it knows, for a test to change. */
export function odnu(on: any, known: { turns?: any[]; [k: string]: any } = {}) {
  const it = {
    turns: [] as any[],
    terminals: [{ id: "t1", name: "claude", pid: 4242, outside: true }] as any[],
    features: ["agent.event"],
    /** Why the next undo is refused: `{ conflicts: [...] }`. */
    refuses: null as any,
    /** How long the next answers take, in milliseconds, the next one first. */
    slow: [] as number[],
    /** What `odnu hook` answers a command. */
    says: "Undone: turn 2.",
    exitCode: 0,
    diff: DIFF,
    asked: [] as [string, any][],
    /** How often it was run. */
    runs: 0,
    env: {} as Record<string, string>,
    toOpen: { isPlaced: true } as any,
    opened: [] as any[],
    open: false,
    /** Another pane is in front of this one. */
    behind: false,
    /** The rows of its own that the conversation has. */
    placed: [] as string[],
    /** The turns of lines, kept from one session to the next. */
    kept: new Map<string, string>(),
    clock: null as any,
    /** On Windows: what where.exe finds on PATH, and the odnu.exe files that start. */
    where: [] as string[],
    exes: [] as string[],
    /** Every command run, as Claude Code was asked to start it. */
    ran: [] as string[][],
    ...known,
  };
  const answers: Record<string, (p: any) => any> = {
    hello: () => ({ version: "0.28.1", features: it.features }),
    "terminal.list": () => it.terminals,
    "turns.list": ({ id, limit = 1, turn: n }) => {
      if (!it.terminals.some((t) => t.id === id)) throw { code: 1, message: `no terminal ${id}` };
      return it.turns.filter((t) => t.terminal === id && (!n || t.turn === n)).slice(-limit);
    },
    "turns.diff": () => ({ diff: it.diff }),
    "turns.review": ({ turn: n, action, force }) => {
      const t = it.turns.find((x) => x.turn === n);
      if (it.refuses && !force) return { applied: false, busy: [], conflicts: [], shared: [], turn: t, ...it.refuses };
      t.review = { undo: "undone", redo: "kept", keep: "kept" }[action as string];
      return { applied: true, busy: [], conflicts: [], shared: [], left: [], backup: "0123456789abcdef", turn: t, ...(it.refuses ?? {}) };
    },
  };
  const answer = (method: string, params: any) => {
    try {
      return { result: answers[method](params) };
    } catch (error) {
      return { error };
    }
  };
  on("process.run", async ($: any, e: any) => {
    it.ran.push(e.argv);
    const [program, ...rest] = e.argv;
    let args: string[];
    if (program === "sh") {
      const [script, ...more] = rest;
      if (!script.endsWith("/scripts/odnu.sh")) throw new Error(`ran ${e.argv}`);
      args = more;
    } else if (program === "C:\\Windows\\System32\\where.exe") {
      // It looks on PATH alone, and says so with its exit code.
      if (rest.join(" ") !== "$PATH:odnu.exe") throw new Error(`ran ${e.argv}`);
      const stdout = it.where.map((path) => `${path}\r\n`).join("");
      return { value: { exitCode: stdout ? 0 : 1, stdout, stderr: "", isStdoutTruncated: false, isStderrTruncated: false } };
    } else if (it.exes.includes(program)) {
      args = rest;
    } else {
      throw new Error(`${program} doesn't start`);
    }
    it.runs += 1;
    let stdout = "";
    if (it.exitCode === 0 && args[0] === "hook") {
      it.asked.push(["hook", JSON.parse(e.init.stdin)]);
      stdout = JSON.stringify({ decision: "block", reason: it.says });
    } else if (it.exitCode === 0) {
      const lines = e.init.stdin.trim().split("\n").map((l: string) => JSON.parse(l));
      stdout = lines.map(({ id, method, params }: any) => {
        it.asked.push([method, params]);
        return JSON.stringify({ jsonrpc: "2.0", id, ...answer(method, params) }) + "\n";
      }).join("");
    }
    const wait = it.slow.shift();
    if (wait) await it.clock.sleep(wait);
    return { value: { exitCode: it.exitCode, stdout, stderr: "", isStdoutTruncated: false, isStderrTruncated: false } };
  });
  on("process.hookEnv", () => ({ value: { CLAUDE_PID: "4242" } }));
  on("env.get", ($: any, e: any) => ({ value: it.env[e.name] }));
  on("session.surfaces", () => ({ value: ["terminal"] }));
  on("session.cwd", () => ({ value: "/work" }));
  on("ui.open", ($: any, e: any) => {
    it.opened.push(e);
    // One that is open stays where it is. One that isn't placed is open too, and waits.
    if (!it.open) it.behind = false;
    it.open = true;
    return { value: it.toOpen };
  });
  on("ui.panes", () => {
    const { isPlaced } = it.toOpen;
    return { value: it.open ? [{ id: "odnu-turns", title: "Turns", isShown: isPlaced && !it.behind, isFocused: false, isPlaced }] : [] };
  });
  on("ui.close", () => {
    it.open = false;
    return { value: undefined };
  });
  on("ui.place", ($: any, e: any) => {
    it.placed.push(e.id);
    return { value: { isPlaced: true, requestId: e.id } };
  });
  on("store.get", ($: any, e: any) => ({ value: it.kept.get(e.key) }));
  on("store.set", ($: any, e: any) => ({ value: void it.kept.set(e.key, e.value) }));
  on("store.delete", ($: any, e: any) => ({ value: void it.kept.delete(e.key) }));
  on("store.keys", () => ({ value: [...it.kept.keys()] }));
  on("ui.scroll", { plugin: "odnu" }, () => ({}));
  on("ui.focus", { plugin: "odnu" }, () => ({}));
  on("turn.start", ($: any, e: any) => ({ turnId: e.turnId }));
  on("turn.complete", () => ({ text: "" }));
  it.clock = mock.clock(on, { now: NOW + 3_600_000 });
  return Object.assign(it, { reviews: () => it.asked.filter(([m]) => m === "turns.review").map(([, p]) => p) });
}
