// How the phone's page draws a terminal's line: `node --test tests/phone/lines.test.mjs`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { cells, colour, draw, runs, width } from "../../src/phone/page/lines.mjs";

const text = (line, cols = 40) => cells(line, cols).map((c) => (c ? c.text : "")).join("");

test("the codes Odnu writes a line with are read, and never shown", () => {
  const line = "\x1b[31mred\x1b[m \x1b[1;38;5;208mx\x1b[22;39m\x1b[38;2;1;2;255my\x1b[7mz";
  assert.equal(text(line), "red xyz");
  assert.deepEqual(
    runs(line, 40).map((r) => [r.text, r.look.fg, r.look.on]),
    [["red", 1, 0], [" ", null, 0], ["x", 208, 1], ["y", "#0102ff", 0], ["z", "#0102ff", 16]],
  );
  assert.equal(text("a\x1b[5Cb"), "a     b", "moved right");
  assert.equal(text("a\x1b[Cb"), "a b");
  // Erased in a colour, then moved over, as a coloured bar is drawn.
  const bar = runs("a\x1b[44m\x1b[3X\x1b[3C\x1b[mb", 40);
  assert.deepEqual(bar.map((r) => [r.text, r.look.bg]), [["a", null], ["   ", 4], ["b", null]]);
  assert.equal(runs("a\x1b[44m\x1b[K", 6).at(-1).cells, 5, "erased to the end");
  assert.equal(text("bell\x07 and\x00 null"), "bell and null");
  assert.equal(text("cut off \x1b[3"), "cut off [3");
});

test("a character takes the cells a terminal gives it", () => {
  for (const [c, w] of [["a", 1], ["é", 1], ["漢", 2], ["한", 2], ["🚀", 2], ["⏺", 1], ["❯", 1], ["✻", 1], ["─", 1], ["ｆ", 2]]) {
    assert.equal(width(c.codePointAt(0)), w, c);
  }
  assert.equal(cells("漢b", 10).length, 3);
  // An accent of its own joins its letter; so does what follows a wide one.
  assert.deepEqual(cells("e\u0301x", 10).map((c) => c.text), ["e\u0301", "x"]);
  assert.equal(cells("漢\ufe00x", 10)[0].text, "漢\ufe00");
});

test("what a phone's font may lack stays in its own cell", () => {
  const r = runs("ab❯cd", 40);
  assert.deepEqual(r.map((x) => [x.text, Boolean(x.boxed)]), [["ab", false], ["❯", true], ["cd", false]]);
  assert.equal(runs("漢", 4)[0].cells, 2);
});

test("a rule is one run, and a box's sides are one cell each", () => {
  const top = runs(`╭${"─".repeat(30)}╮`, 40);
  assert.deepEqual(top.map((r) => r.cells), [1, 30, 1]);
  assert.equal(runs("││", 4).length, 2);
  assert.equal(runs("███", 4).length, 1);
  assert.equal(runs("▌▌", 4).length, 2, "half a cell each: together they aren't one half");
});

test("the end of a line is left out, but not what can be seen there", () => {
  assert.deepEqual(runs("done     ", 20).map((r) => r.text), ["done"]);
  assert.deepEqual(runs("         ", 20), []);
  assert.equal(runs("x\x1b[7m  \x1b[m", 20).at(-1).text, "  ", "inverse blanks");
});

test("the cursor is a cell of its own, wherever it is", () => {
  const at = (line, c) => runs(line, 20, c).map((r) => (r.cursor ? `[${r.text}]` : r.text)).join("");
  assert.equal(at("> hi", 2), "> [h]i");
  assert.equal(at("> hi", 6), "> hi  [ ]");
  assert.equal(at("", 0), "[ ]");
  assert.equal(at("漢x", 1), "[漢]x", "on the second half of a wide one");
});

test("colours are the ones a terminal means", () => {
  assert.equal(colour(null), null);
  assert.equal(colour("#0a0b0c"), "#0a0b0c");
  assert.equal(colour(16), "rgb(0 0 0)");
  assert.equal(colour(196), "rgb(255 0 0)");
  assert.equal(colour(244), "rgb(128 128 128)");
});

// As much of a document as `draw` needs.
const doc = {
  createTextNode: (data) => ({ text: data }),
  createElement: (tag) => ({ tag, style: {}, textContent: "" }),
};
function drawn(line, cols = 40, cursor = -1) {
  let kids = [];
  draw({ ownerDocument: doc, replaceChildren: (...k) => (kids = k) }, line, cols, cursor);
  return kids;
}

test("whatever a program prints is put on the page as text", () => {
  const evil = "<img src=x onerror=alert(1)>";
  assert.deepEqual(drawn(evil), [{ text: evil }]);
  const [bold] = drawn(`\x1b[1m${evil}`);
  assert.equal(bold.tag, "i");
  assert.equal(bold.textContent, evil);
  assert.equal(drawn("")[0].tag, "br", "an empty line keeps its height");
});

test("a colour can't carry anything else into a style", () => {
  const [x] = drawn("\x1b[38;2;999;0;0;48;5;4096mx");
  assert.match(x.style.color, /^#[0-9a-f]{6}$/);
  assert.match(x.style.backgroundColor, /^(#[0-9a-f]{6}|rgb\(\d+ \d+ \d+\))$/);
});
