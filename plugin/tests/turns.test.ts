import { describe, expect, test } from "claude-code/testing";
import { read } from "../hooks/diff.js";
import { plain } from "../hooks/odnu.js";
import { DIFF, nothing, odnu, turn } from "./odnu";

const WIDE = { columns: 150, rows: 40, isFullscreen: true };

/** The line that closes a turn, as Claude Code asks for it. */
const line = (id: string, durationMs: number, viewport = WIDE) =>
  ({ plugin: "odnu", component: "TurnDuration", requestId: id, surface: "terminal", viewport, props: { word: "Baked", durationMs } }) as const;

const pane = (surface = "terminal", viewport = WIDE) =>
  ({
    plugin: "odnu", component: "Pane", requestId: "odnu-turns", surface, viewport,
    props: { title: "Turns", isFocused: false, bodyColumns: 64, placement: "dock", scroll: { offset: 0, bodyRows: 30 }, view: {} },
  }) as any;

/** A turn starts, and Odnu has it open. */
async function starts($: any, it: any, t: any) {
  it.turns.push({ ...t, state: "open", review: "open", files: [], ended_ms: undefined });
  await $.turn.start({ text: t.input, turnId: `id-${t.turn}` });
  await it.clock.settle();
}

/** It ends, and Odnu has it as `t`: its hook runs after this hears of the end, and what the
    turn changed is known a moment after that. */
async function ends($: any, it: any, t: any, durationMs: number, reason = "answer") {
  await $.turn.complete({ turnId: `id-${t.turn}`, reason, answer: "", durationMs, isAborted: reason === "aborted" });
  it.turns[it.turns.length - 1] = { ...t, review: "open", files: [], added: 0, removed: 0 };
  await it.clock.advance(150);
  it.turns[it.turns.length - 1] = t;
  await it.clock.advance(200);
}

async function plays($: any, it: any, t: any, durationMs: number) {
  await starts($, it, t);
  await ends($, it, t, durationMs);
}

/** How many buttons that line has. */
async function buttons($: any, asked: any) {
  const ui = await $.ui.mount(asked);
  const found = await ui.findAll({ type: "Button" });
  await ui.unmount();
  return found.length;
}

const command = ($: any, name: string, args = "", presentation = WIDE) => $.command.run({ command: name, args, presentation });

describe("the line that closes a turn", () => {
  test("ends with what the turn changed, and an Undo that takes back that turn", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    const first = await $.ui.mount(line("a", 1000));
    await plays($, it, turn(2, { files: [{ path: "a", status: "M", added: 1, removed: 0 }, { path: "b", status: "D", added: 0, removed: 4 }], added: 1, removed: 4 }), 2000);
    const second = await $.ui.mount(line("b", 2000));
    expect((await first.find({ key: "see t1/1" }))?.text).toBe("1.txt +2 −1");
    expect((await second.find({ key: "see t1/2" }))?.text).toBe("2 files +1 −4");
    await first.press({ key: "undo t1/1" });
    expect(it.reviews()).toEqual([{ id: "t1", turn: 1, action: "undo", force: false }]);
    expect(await first.find({ text: "Undone. Claude hears of it with your next message." })).toBeDefined();
    expect((await first.find({ key: "see t1/1" }))?.text).toBe("undone, 1.txt +2 −1");
    await first.press({ key: "redo t1/1" });
    expect(it.reviews().at(-1)).toEqual({ id: "t1", turn: 1, action: "redo", force: false });
    expect(await second.find({ key: "undo t1/2" })).toBeDefined();
  });

  test("has a row of its own for that where it doesn't fit", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    // "Baked" and what follows takes 39 columns, and "1.txt +2 −1  [ Undo ] " 22.
    for (const [columns, first] of [[60, "engine"], [61, "Box"]] as const) {
      const ui = await $.ui.mount(line("a", 1000, { ...WIDE, columns }));
      expect((await ui.drawn()).children[0].type).toBe(first);
      await ui.unmount();
    }
  });

  test("names the command where nothing can be clicked, and says the same from then on", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    await plays($, it, turn(2), 2000);
    const ui = await $.ui.mount(line("b", 2000, { ...WIDE, isFullscreen: false }));
    expect(await ui.findAll({ type: "Button" })).toHaveLength(0);
    expect(await ui.find({ type: "Text", text: "/odnu:undo 2" })).toBeDefined();
    const drawn = await ui.drawn();
    it.turns[1] = turn(2, { review: "undone" });
    await command($, "odnu:undo");
    expect(await ui.drawn()).toEqual(drawn);
  });

  test("isn't given an earlier turn's Undo when Odnu didn't hear of this one", async ($, on) => {
    const it = odnu(on, { turns: [turn(1)] });
    const unheard = async (durationMs: number) => {
      await $.turn.start({ text: "Unheard", turnId: "x" });
      await it.clock.settle();
      await $.turn.complete({ turnId: "x", reason: "answer", answer: "", durationMs, isAborted: false });
      await it.clock.advance(150);
    };
    await unheard(1000);
    expect(await buttons($, line("a", 1000))).toBe(0);
    await plays($, it, turn(2, { started_ms: it.clock.now() }), 2000);
    expect(await buttons($, line("b", 2000))).toBe(2);
    await unheard(3000);
    expect(await buttons($, line("c", 3000))).toBe(0);
  });

  test("stays Claude Code's own where there is nothing to undo, or no telling which turn it closed", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1, nothing), 1000);
    expect(await buttons($, line("a", 1000))).toBe(0);
    await plays($, it, turn(2), 2000);
    expect(await buttons($, line("from before", 77))).toBe(0);
    expect(await buttons($, line("b", 2000))).toBe(2);
    expect(await buttons($, line("another", 2000))).toBe(0);
  });

  test("has its Undo too when it is drawn a moment before the turn is said to be over", async ($, on) => {
    const it = odnu(on);
    await starts($, it, turn(1));
    const ui = await $.ui.mount(line("a", 1000));
    await ends($, it, turn(1), 1000);
    expect(await ui.findAll({ type: "Button" })).toHaveLength(2);
    expect([...it.kept]).toEqual([["a", "t1/1"]]);
  });

  test("has its Undo again when the conversation is taken up again", async ($, on) => {
    const it = odnu(on, { turns: [turn(1), turn(2, { review: "undone" }), turn(3)], kept: new Map([["a", "t1/1"], ["b", "t1/2"], ["d", "t9/1"]]) });
    const lines = await Promise.all(["a", "b", "c", "d"].map((id) => $.ui.mount(line(id, 1000))));
    await it.clock.advance(20);
    const drawn = await Promise.all(lines.map(async (ui) => (await ui.findAll({ type: "Button" })).map((b) => b.key)));
    expect(drawn).toEqual([["see t1/1", "undo t1/1"], ["see t1/2", "redo t1/2"], [], []]);
    expect(it.runs).toBe(1);
  });

  test("is kept for that only with a turn that changed files, and not for ever", async ($, on) => {
    const it = odnu(on, { kept: new Map(Array.from({ length: 2000 }, (_, i) => [`line ${i}`, "t0/1"])) });
    await plays($, it, turn(1, nothing), 1000);
    expect(await buttons($, line("a", 1000))).toBe(0);
    expect(it.kept.has("a")).toBe(false);
    await plays($, it, turn(2), 2000);
    expect(await buttons($, line("b", 2000))).toBe(2);
    expect([it.kept.size, it.kept.has("line 0"), it.kept.get("b")]).toEqual([2000, false, "t1/2"]);
  });

  test("has its Undo once a large repository is recorded, also while the next turn runs", async ($, on) => {
    const it = odnu(on);
    await starts($, it, turn(1));
    await $.turn.complete({ turnId: "id-1", reason: "answer", answer: "", durationMs: 1000, isAborted: false });
    const ui = await $.ui.mount(line("a", 1000));
    await starts($, it, turn(2));
    await it.clock.advance(20_000);
    expect(await ui.findAll({ type: "Button" })).toHaveLength(0);
    it.turns[0] = turn(1);
    await it.clock.advance(5_000);
    expect(await ui.findAll({ type: "Button" })).toHaveLength(2);
    expect([...it.kept]).toEqual([["a", "t1/1"]]);
    const { runs } = it;
    await it.clock.advance(20_000);
    expect(it.runs).toBe(runs);
  });

  test("is of the turn a person asked for, not of a subagent's in it", async ($, on) => {
    const it = odnu(on);
    await starts($, it, turn(1));
    await $.turn.start({ text: "Look around", turnId: "sub", agentId: "a1" });
    await $.turn.complete({ turnId: "sub", reason: "answer", answer: "", durationMs: 500, isAborted: false, agentId: "a1" });
    await ends($, it, turn(1), 1000);
    expect(await buttons($, line("a", 1000))).toBe(2);
  });
});

describe("a turn that has no such line", () => {
  test("because it was stopped or cut off, gets one of its own", async ($, on) => {
    const it = odnu(on);
    for (const [n, reason] of [[1, "aborted"], [2, "error"]] as const) {
      await starts($, it, turn(n));
      await ends($, it, turn(n), 1000, reason);
    }
    expect(it.placed).toEqual(["t1-1", "t1-2"]);
    const row = { plugin: "odnu", component: "Placed", requestId: "row", surface: "terminal", viewport: WIDE, props: { plugin: "odnu", id: "t1-2" } } as const;
    const ui = await $.ui.mount(row);
    await ui.press({ key: "undo t1/2" });
    expect(it.reviews()).toEqual([{ id: "t1", turn: 2, action: "undo", force: false }]);
    await ui.unmount();
    expect(await buttons($, { ...row, props: { plugin: "another", id: "t1-2" } })).toBe(0);
  });

  test("gets none where nothing changed, where it has a line after all, or under the next turn", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    await starts($, it, turn(2));
    await ends($, it, turn(2, nothing), 2000, "aborted");
    await starts($, it, turn(3));
    await $.ui.mount(line("c", 3000));
    await ends($, it, turn(3), 3000, "aborted");
    await starts($, it, turn(4));
    await $.turn.complete({ turnId: "id-4", reason: "aborted", answer: "", durationMs: 4000, isAborted: true });
    await starts($, it, turn(5));
    it.turns[3] = turn(4);
    await it.clock.advance(1000);
    expect(it.placed).toEqual([]);
  });
});

describe("the pane", () => {
  test("opens with /odnu:turns or /odnu alone, lists the latest first, and closes with the same", async ($, on) => {
    const it = odnu(on, { turns: [turn(1, { review: "unreviewed" }), turn(2, nothing), turn(3, { review: "undone" })] });
    for (const name of ["odnu:turns", "odnu:odnu"]) {
      expect(await command($, name)).toEqual({});
      expect(it.open).toBe(true);
      const ui = await $.ui.mount(pane());
      const titles = (await ui.findAll({ type: "Button", text: /Prompt/ })).map((b) => b.text);
      expect(titles.map((t) => t.replace(/, \d.*$/, ""))).toEqual([
        " 3  Prompt 3     undone, src/3.txt +2 −1", " 2  Prompt 2     changed no files", " 1  Prompt 1     src/1.txt +2 −1",
      ]);
      expect(await ui.find({ key: "redo t1/3" })).toBeDefined();
      expect(await ui.find({ key: "undo t1/2" })).toBeUndefined();
      await ui.unmount();
      expect(await command($, name)).toEqual({});
      expect(it.open).toBe(false);
    }
  });

  test("leaves /odnu with words after it to Claude", async ($, on) => {
    const it = odnu(on);
    on("command.run", ($, e) => ({ text: `the skill: ${e.args}` }));
    expect((await command($, "odnu:odnu", "undo the last turn")).text).toBe("the skill: undo the last turn");
    expect(it.asked).toEqual([]);
  });

  test("answers with text where nothing can draw it", async ($, on) => {
    const it = odnu(on, { toOpen: { isPlaced: false, reason: "no-surface" }, says: "The turns here" });
    expect(await command($, "odnu:turns")).toEqual({ text: "The turns here", isTextDisplayOnly: true });
    expect(it.open).toBe(false);
    expect(it.asked[0]).toEqual(["hook", { hook_event_name: "UserPromptSubmit", prompt: "/odnu:turns ", cwd: "/work", answer_as: "markdown" }]);
  });

  test("stays beside the conversation, or takes a small terminal until Escape", async ($, on) => {
    const it = odnu(on);
    const small = { focus: true, closeOnEscape: true };
    for (const [presentation, seat] of [
      [WIDE, {}],
      [{ ...WIDE, columns: 100 }, { ...small, placement: "full" }],
      [{ ...WIDE, isFullscreen: false }, { ...small, rows: 16 }],
    ]) {
      await command($, "odnu:turns", "", presentation as any);
      expect(it.opened.at(-1)).toEqual({ id: "odnu-turns", title: "Turns", ...seat });
      await command($, "odnu:turns");
    }
  });

  test("shows a turn's diff, its first files unfolded", async ($, on) => {
    const files = [{ path: "a.txt", status: "A", added: 150, removed: 0 }, { path: "b.txt", status: "M", added: 60, removed: 1 }];
    const it = odnu(on, { turns: [turn(1, { files })] });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    await ui.press({ key: "turn t1/1" });
    expect(it.asked.at(-1)).toEqual(["turns.diff", { id: "t1", turn: 1, path: "a.txt" }]);
    expect((await ui.findAll({ type: "Code" })).map((c) => c.props.source)).toEqual([DIFF.slice(DIFF.indexOf("@@"), -1)]);
    await ui.press({ key: "file 1" });
    expect(it.asked.at(-1)).toEqual(["turns.diff", { id: "t1", turn: 1, path: "b.txt" }]);
    expect(await ui.findAll({ type: "Code" })).toHaveLength(2);
    await ui.press({ key: "file 0" });
    expect(await ui.findAll({ type: "Code" })).toHaveLength(1);
    await ui.press({ key: "back" });
    expect(await ui.find({ key: "turn t1/1" })).toBeDefined();
  });

  test("draws no more of a turn than an app can", async ($, on) => {
    const files = Array.from({ length: 250 }, (_, i) => ({ path: `${i}.txt`, status: "M", added: 1, removed: 0 }));
    const it = odnu(on, { turns: [turn(1, { files })] });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    await ui.press({ key: "turn t1/1" });
    expect(it.asked.filter(([m]) => m === "turns.diff")).toHaveLength(20);
    expect(await ui.findAll({ type: "Button", text: /[▾▸]/ })).toHaveLength(200);
    expect(await ui.find({ text: "50 more files: odnu diff t1 1" })).toBeDefined();
  });

  test("shows text as it can be seen, and asks for a file by its own name", async ($, on) => {
    const files = [{ path: "a\u200b.txt", status: "M", added: 1, removed: 0 }];
    const it = odnu(on, { turns: [turn(1, { files, input: "Fix\tit\x1b[2J" })], diff: "@@ -1 +1 @@\n-\ta\r\n+\tb\r\n" });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    expect(await ui.find({ type: "Button", text: "Fix  it[2J" })).toBeDefined();
    await ui.press({ key: "turn t1/1" });
    expect(await ui.find({ type: "Button", text: "a⟨U+200B⟩.txt" })).toBeDefined();
    expect(it.asked.at(-1)).toEqual(["turns.diff", { id: "t1", turn: 1, path: "a\u200b.txt" }]);
    expect((await ui.find({ type: "Code" }))?.props.source).toBe("@@ -1 +1 @@\n-\ta\n+\tb");
  });

  test("opens on the turn whose line was clicked", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    await plays($, it, turn(2), 2000);
    const first = await $.ui.mount(line("a", 1000));
    expect(await first.findAll({ type: "Button" })).toHaveLength(0);
    // Claude Code's own diff opens beside the conversation, which has 80 of the 150 columns then.
    const beside = { ...WIDE, columns: 80 };
    for (const viewport of [WIDE, beside]) {
      const hint = await $.ui.mount({ plugin: "claude-code", component: "PromptHint", requestId: "hint", surface: "terminal", viewport, props: { isDraft: false, isWorking: false, hint: "" } } as any);
      await hint.unmount();
    }
    const second = await $.ui.mount(line("b", 2000, beside));
    await second.press({ key: "see t1/2" });
    expect(it.opened).toEqual([{ id: "odnu-turns", title: "Turns" }]);
    const ui = await $.ui.mount(pane());
    expect(await ui.find({ text: "Prompt 2" })).toBeDefined();
    expect(await ui.find({ key: "back" })).toBeDefined();
  });

  test("comes in front of another pane when it is asked for", async ($, on) => {
    const it = odnu(on);
    await plays($, it, turn(1), 1000);
    const first = await $.ui.mount(line("a", 1000));
    await first.press({ key: "see t1/1" });
    const ui = await $.ui.mount(pane());
    for (const [asks, shows] of [[() => first.press({ key: "see t1/1" }), "back"], [() => command($, "odnu:turns"), "turn t1/1"]] as const) {
      it.behind = true;
      await asks();
      expect([it.open, it.behind]).toEqual([true, false]);
      expect(await ui.find({ key: shows })).toBeDefined();
    }
    await command($, "odnu:turns");
    expect(it.open).toBe(false);
  });

  test("says why an undo was refused, and does it anyway only when asked", async ($, on) => {
    const it = odnu(on, { turns: [turn(1)], refuses: { conflicts: ["src/1.txt", "it's.txt"] } });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    await ui.press({ key: "undo t1/1" });
    expect(await ui.find({ text: "Not undone: src/1.txt, it's.txt changed after this turn." })).toBeDefined();
    await ui.press({ key: "leave t1/1" });
    expect(await ui.find({ key: "anyway t1/1" })).toBeUndefined();
    await ui.press({ key: "undo t1/1" });
    await ui.press({ key: "anyway t1/1" });
    expect(it.reviews().map((r) => r.force)).toEqual([false, false, true]);
    expect(await ui.find({ text: "What was there is kept: git restore --source=0123456789ab -- src/1.txt 'it'\\''s.txt'" })).toBeDefined();
  });

  test("lets an undo that Claude's work held up be asked for again when its turn ends", async ($, on) => {
    const it = odnu(on, { turns: [turn(1)], refuses: { busy: ["t1"] } });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    await starts($, it, turn(2));
    await ui.press({ key: "undo t1/1" });
    await $.turn.start({ text: "Look around", turnId: "sub", agentId: "a1" });
    await ui.redraw();
    expect(await ui.find({ text: "Not undone: Claude is at work in this folder." })).toBeDefined();
    await ends($, it, turn(2), 1000);
    expect(await ui.find({ text: "Not undone" })).toBeUndefined();
  });

  test("does one thing at a time, and its answer isn't overtaken by an older one", async ($, on) => {
    const it = odnu(on, { turns: [turn(1), turn(2)] });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    // A read that starts before the undo and is answered after it.
    it.slow = [900, 500];
    await it.clock.advance(4000);
    const undoes = ui.press({ key: "undo t1/1" });
    await it.clock.advance(100);
    expect(await ui.find({ text: "one moment" })).toBeDefined();
    expect(await ui.find({ key: "undo t1/1" })).toBeUndefined();
    await ui.press({ key: "undo t1/2" });
    await it.clock.advance(400);
    await undoes;
    expect(it.reviews()).toEqual([{ id: "t1", turn: 1, action: "undo", force: false }]);
    await it.clock.advance(400);
    expect(await ui.find({ key: "redo t1/1" })).toBeDefined();
  });

  test("follows what is undone elsewhere while it is open, and asks nothing once it is closed", async ($, on) => {
    const it = odnu(on, { turns: [turn(1)] });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    await ui.press({ key: "undo t1/1" });
    expect(await ui.find({ text: "Undone." })).toBeDefined();
    it.turns = [turn(1)];
    await it.clock.advance(4000);
    expect(await ui.find({ key: "undo t1/1" })).toBeDefined();
    expect(await ui.find({ text: "Undone." })).toBeUndefined();
    await ui.unmount();
    await command($, "odnu:turns");
    const asked = it.asked.length;
    await it.clock.advance(20_000);
    expect(it.asked).toHaveLength(asked);
  });

  test("goes on with the terminal that takes the place of a removed one", async ($, on) => {
    const it = odnu(on, { turns: [turn(1)] });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    it.terminals = [{ id: "t7", name: "claude", pid: 4242, outside: true }];
    it.turns = [turn(1, { terminal: "t7", input: "Prompt anew" })];
    await it.clock.advance(4000);
    expect(await ui.find({ key: "turn t7/1" })).toBeDefined();
    expect(await ui.find({ key: "undo t7/1" })).toBeDefined();
  });

  test("lists thirty turns, and thirty more each time it is asked to", async ($, on) => {
    const it = odnu(on, { turns: Array.from({ length: 70 }, (_, i) => turn(i + 1)) });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    const listed = async () => (await ui.findAll({ type: "Button", text: /Prompt/ })).map((b) => Number(/^ ?(\d+)/.exec(b.text)[1]));
    expect(await listed()).toEqual(Array.from({ length: 30 }, (_, i) => 70 - i));
    await ui.press({ key: "earlier" });
    await ui.press({ key: "earlier" });
    expect(await listed()).toEqual(Array.from({ length: 70 }, (_, i) => 70 - i));
    expect(await ui.find({ key: "earlier" })).toBeUndefined();
  });

  test("shows what a review found, and lets a turn that waits for one be kept", async ($, on) => {
    const notes = [{ by: "reviewer", verdict: "look", text: "The test is gone.\nSee a.txt.", at_ms: 1 }];
    const it = odnu(on, { turns: [turn(1, { notes, review: "unreviewed" })], terminals: [{ id: "t1", name: "shop", pid: 1 }], env: { ODNU_TERMINAL_ID: "t1" } });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    expect(await ui.find({ text: "Worth a look (reviewer): The test is gone." })).toBeDefined();
    expect(await ui.find({ text: "waits for you" })).toBeDefined();
    await ui.press({ key: "turn t1/1" });
    expect(await ui.find({ text: "See a.txt." })).toBeDefined();
    await ui.press({ key: "keep t1/1" });
    expect(it.reviews()).toEqual([{ id: "t1", turn: 1, action: "keep", force: false }]);
    expect(await ui.find({ key: "keep t1/1" })).toBeUndefined();
  });

  test("draws in every app that has panes", async ($, on) => {
    odnu(on, { turns: [turn(1), turn(2, { state: "open", review: "open", files: [], ended_ms: undefined })] });
    await command($, "odnu:turns");
    for (const surface of ["terminal", "desktop", "vscode"]) {
      const ui = await $.ui.mount(pane(surface));
      expect(await ui.find({ text: "working on it since" })).toBeDefined();
      await ui.press({ key: "turn t1/1" });
      expect(await ui.find({ type: "Code" })).toBeDefined();
      await ui.press({ key: "back" });
      await ui.unmount();
    }
  });
});

describe("without an Odnu that can answer", () => {
  test("the commands and the pane say what is missing", async ($, on) => {
    const it = odnu(on, { exitCode: 127 });
    const missing = "This needs the odnu program, which isn't on this computer. Install it: https://odnu.dev/docs/install.html";
    expect(await command($, "odnu:undo")).toEqual({ text: missing, isTextDisplayOnly: true });
    await command($, "odnu:turns");
    const ui = await $.ui.mount(pane());
    expect(await ui.find({ text: missing })).toBeDefined();
    // Installed since, but an old one.
    Object.assign(it, { exitCode: 0, features: [] });
    await it.clock.advance(4000);
    expect(await ui.find({ text: "This needs Odnu 0.28 or later, and 0.28.1 is running." })).toBeDefined();
  });
});

describe("/odnu:undo and /odnu:redo", () => {
  test("answer what odnu says, to the person alone", async ($, on) => {
    const it = odnu(on);
    for (const name of ["odnu:undo", "odnu:redo"]) {
      expect(await command($, name, "2 --force")).toEqual({ text: "Undone: turn 2.", isTextDisplayOnly: true });
      expect(it.asked.find(([m, e]) => m === "hook" && e.prompt === `/${name} 2 --force`)).toBeDefined();
    }
  });
});

describe("text from a file or an agent", () => {
  test("shows what a person can't see, or leaves it out", () => {
    expect(plain("a\r\n\tb\x1b[31m\x07")).toBe("a\n\tb[31m");
    expect(plain("x\u200by\u202ez\ufeff\u{e0041}")).toBe("x⟨U+200B⟩yz⟨U+FEFF⟩⟨U+E0041⟩");
    expect(plain("👩‍👩‍👧 नमस्ते ❤️")).toBe("👩‍👩‍👧 नमस्ते ❤️");
  });

  test("a long diff is cut where it still reads as one", () => {
    const long = `diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,4 @@ fn a\n a\n-b\n+c\n+d\n e\n@@ -10,2 +11,2 @@\n f\n-g\n+h\n`;
    expect(read(long)).toEqual({ hunks: long.slice(long.indexOf("@@"), -1), more: 0 });
    expect(read(long, 4)).toEqual({ hunks: "@@ -1,2 +1,2 @@ fn a\n a\n-b\n+c", more: 6 });
    expect(read(long, 8)).toEqual({ hunks: "@@ -1,3 +1,4 @@ fn a\n a\n-b\n+c\n+d\n e\n@@ -10,1 +11,1 @@\n f", more: 2 });
  });

  test("a line of any length is cut too", () => {
    const { hunks } = read(`@@ -0,0 +1 @@\n+${"x".repeat(9000)}\n`);
    expect(hunks).toBe(`@@ -0,0 +1 @@\n+${"x".repeat(499)}…`);
  });

  test("a diff with no lines says what changed instead", () => {
    expect(read("diff --git a/x b/x\nindex 1..2\nBinary files a/x and b/x differ\n")).toEqual({ says: "Not text: nothing to show here." });
    expect(read("diff --git a/x b/x\nnew file mode 100644\nindex 0..1\n")).toEqual({ says: "An empty file." });
    expect(read("diff --git a/x b/x\nold mode 100644\nnew mode 100755\n")).toEqual({ says: "Only its permissions changed." });
  });
});
