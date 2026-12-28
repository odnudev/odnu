import { describe, expect, test } from "claude-code/testing";
import { odnu } from "./odnu";

const WIDE = { columns: 150, rows: 40, isFullscreen: true };
const command = ($: any, name: string, args = "") => $.command.run({ command: name, args, presentation: WIDE });

/** Claude Code on Windows itself: no `sh` it can start, so odnu.exe is run by its path. */
function windows(on: any, known: object) {
  const it = odnu(on, known);
  it.env = { OS: "Windows_NT", SystemRoot: "C:\\Windows", USERPROFILE: "C:\\Users\\ann" };
  return it;
}

describe("on Windows", () => {
  test("runs the odnu.exe on PATH by its path, and then that one each time", async ($, on) => {
    const it = windows(on, { where: ["C:\\Tools\\odnu.exe"], exes: ["C:\\Tools\\odnu.exe"] });
    expect(await command($, "odnu:undo", "2")).toEqual({ text: "Undone: turn 2.", isTextDisplayOnly: true });
    expect(await command($, "odnu:redo", "2")).toEqual({ text: "Undone: turn 2.", isTextDisplayOnly: true });
    // where.exe once, first, and from then on the odnu.exe it found.
    const [first, ...then] = it.ran.map(([program]) => program);
    expect(first).toBe("C:\\Windows\\System32\\where.exe");
    expect(then.length).toBeGreaterThan(1);
    expect(new Set(then)).toEqual(new Set(["C:\\Tools\\odnu.exe"]));
  });

  test("finds it where install.ps1 or cargo put it, when it isn't on PATH", async ($, on) => {
    const cargo = "C:\\Users\\ann\\.cargo\\bin\\odnu.exe";
    const it = windows(on, { exes: [cargo] });
    expect(await command($, "odnu:undo", "2")).toEqual({ text: "Undone: turn 2.", isTextDisplayOnly: true });
    expect(it.ran.map(([program]) => program)).toEqual([
      "C:\\Windows\\System32\\where.exe",
      "C:\\Users\\ann\\.local\\bin\\odnu.exe",
      cargo,
    ]);
  });

  test("never runs a bare odnu, which Windows would look for in the project first", async ($, on) => {
    const it = windows(on, {});
    const missing = "This needs the odnu program, which isn't on this computer. Install it: https://odnu.dev/docs/install.html";
    expect(await command($, "odnu:undo", "2")).toEqual({ text: missing, isTextDisplayOnly: true });
    // Installed since: it is found then.
    it.exes.push("C:\\Users\\ann\\.local\\bin\\odnu.exe");
    expect(await command($, "odnu:undo", "2")).toEqual({ text: "Undone: turn 2.", isTextDisplayOnly: true });
    for (const [program] of it.ran) expect(program).toMatch(/^C:\\/);
  });
});
