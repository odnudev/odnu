// A terminal's line, as `terminal.history` gives it, made into runs a page can draw.
//
// Each line holds only the codes Odnu writes one with: colours and attributes (SGR),
// "move right", "erase characters" and "erase to the end". Everything else is text, and
// it is only ever drawn as text.

const BOLD = 1;
const DIM = 2;
const ITALIC = 4;
const UNDERLINE = 8;
const INVERSE = 16;

/** How many cells a character takes: 0 joins the one before it. */
export function width(cp) {
  if (cp < 0x300) return 1;
  const c = String.fromCodePoint(cp);
  if (cp === 0x200d || /^[\p{Mn}\p{Me}]$/u.test(c)) return 0;
  const wide =
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2e80 && cp <= 0x303e) ||
    (cp >= 0x3041 && cp <= 0x33ff) ||
    (cp >= 0x3400 && cp <= 0x4dbf) ||
    (cp >= 0x4e00 && cp <= 0x9fff) ||
    (cp >= 0xa000 && cp <= 0xa4cf) ||
    (cp >= 0xa960 && cp <= 0xa97f) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe30 && cp <= 0xfe6f) ||
    (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6) ||
    (cp >= 0x20000 && cp <= 0x3fffd) ||
    /^\p{Emoji_Presentation}$/u.test(c);
  return wide ? 2 : 1;
}

/** SGR parameters onto what is set now: `{fg, bg, on}`, colours as numbers or #rrggbb. */
function sgr(look, params) {
  const p = params.split(";").map((n) => Number.parseInt(n, 10) || 0);
  const now = { ...look };
  for (let i = 0; i < p.length; i++) {
    const n = p[i];
    if (n === 0) Object.assign(now, { fg: null, bg: null, on: 0 });
    else if (n === 1) now.on |= BOLD;
    else if (n === 2) now.on |= DIM;
    else if (n === 3) now.on |= ITALIC;
    else if (n === 4) now.on |= UNDERLINE;
    else if (n === 7) now.on |= INVERSE;
    else if (n === 22) now.on &= ~(BOLD | DIM);
    else if (n === 23) now.on &= ~ITALIC;
    else if (n === 24) now.on &= ~UNDERLINE;
    else if (n === 27) now.on &= ~INVERSE;
    else if (n >= 30 && n <= 37) now.fg = n - 30;
    else if (n >= 90 && n <= 97) now.fg = n - 90 + 8;
    else if (n >= 40 && n <= 47) now.bg = n - 40;
    else if (n >= 100 && n <= 107) now.bg = n - 100 + 8;
    else if (n === 39) now.fg = null;
    else if (n === 49) now.bg = null;
    else if (n === 38 || n === 48) {
      const which = n === 38 ? "fg" : "bg";
      if (p[i + 1] === 5) {
        now[which] = p[i + 2] & 255;
        i += 2;
      } else if (p[i + 1] === 2) {
        const hex = [p[i + 2], p[i + 3], p[i + 4]].map((v) => ((v ?? 0) & 255).toString(16).padStart(2, "0"));
        now[which] = `#${hex.join("")}`;
        i += 4;
      }
    }
  }
  return now;
}

const PLAIN = { fg: null, bg: null, on: 0 };
const same = (a, b) => a.fg === b.fg && a.bg === b.bg && a.on === b.on;
const blank = (look) => ({ text: " ", wide: false, look: { fg: null, bg: look.bg, on: look.on & INVERSE } });

/** The line's cells, one per column: `{text, wide, look}`, or null under a wide one. */
export function cells(line, cols) {
  const row = [];
  let look = PLAIN;
  let at = 0;
  const put = (i, cell) => {
    while (row.length < i) row.push({ text: " ", wide: false, look: PLAIN });
    row[i] = cell;
  };
  const code = /\x1b\[([0-9;]*)([A-Za-z])/y;
  for (let i = 0; i < line.length; ) {
    code.lastIndex = i;
    const m = line[i] === "\x1b" ? code.exec(line) : null;
    if (m) {
      i = code.lastIndex;
      const n = Math.min(Number.parseInt(m[1], 10) || 1, cols);
      if (m[2] === "m") look = sgr(look, m[1]);
      else if (m[2] === "C") at += n;
      else if (m[2] === "X") for (let k = 0; k < n && at + k < cols; k++) put(at + k, blank(look));
      else if (m[2] === "K") for (let k = at; k < cols; k++) put(k, blank(look));
      continue;
    }
    const cp = line.codePointAt(i);
    const c = String.fromCodePoint(cp);
    i += c.length;
    if (cp < 0x20 || cp === 0x7f) continue;
    const w = width(cp);
    if (w === 0) {
      const last = row[at - 1] ?? row[at - 2];
      if (last) last.text += c;
      continue;
    }
    put(at, { text: c, wide: w === 2, look });
    if (w === 2) put(at + 1, null);
    at += w;
  }
  return row;
}

// Lines and blocks are drawn, not written: a phone's font may not have them, or not at
// one cell's width, and a box has to close.
const UP = 1;
const RIGHT = 2;
const DOWN = 4;
const LEFT = 8;
const ARMS = new Map([
  ["─━┄┅┈┉╌╍═", LEFT | RIGHT],
  ["│┃┆┇┊┋╎╏║", UP | DOWN],
  ["┌┍┎┏╔╒╓╭", DOWN | RIGHT],
  ["┐┑┒┓╗╕╖╮", DOWN | LEFT],
  ["└┕┖┗╚╘╙╰", UP | RIGHT],
  ["┘┙┚┛╝╛╜╯", UP | LEFT],
  ["├┝┞┟┠┡┢┣╠╞╟", UP | DOWN | RIGHT],
  ["┤┥┦┧┨┩┪┫╣╡╢", UP | DOWN | LEFT],
  ["┬┭┮┯┰┱┲┳╦╤╥", DOWN | LEFT | RIGHT],
  ["┴┵┶┷┸┹┺┻╩╧╨", UP | LEFT | RIGHT],
  ["┼┽┾┿╀╁╂╃╄╅╆╇╈╉╊╋╬╪╫", UP | DOWN | LEFT | RIGHT],
  ["╴╸", LEFT],
  ["╵╹", UP],
  ["╶╺", RIGHT],
  ["╷╻", DOWN],
]);
const SHAPES = new Map();
for (const [chars, arms] of ARMS) for (const c of chars) SHAPES.set(c, { arms });
// Parts of a cell, as [left, top, width, height] in eighths.
const parts = (c, ...boxes) => SHAPES.set(c, { boxes });
parts("█", [0, 0, 8, 8]);
parts("▀", [0, 0, 8, 4]);
parts("▔", [0, 0, 8, 1]);
parts("▕", [7, 0, 1, 8]);
parts("▐", [4, 0, 4, 8]);
[..."▁▂▃▄▅▆▇"].forEach((c, i) => parts(c, [0, 7 - i, 8, i + 1]));
[..."▏▎▍▌▋▊▉"].forEach((c, i) => parts(c, [0, 0, i + 1, 8]));
const [NW, NE, SW, SE] = [[0, 0, 4, 4], [4, 0, 4, 4], [0, 4, 4, 4], [4, 4, 4, 4]];
parts("▖", SW);
parts("▗", SE);
parts("▘", NW);
parts("▝", NE);
parts("▙", NW, SW, SE);
parts("▚", NW, SE);
parts("▛", NW, NE, SW);
parts("▜", NW, NE, SE);
parts("▞", NE, SW);
parts("▟", NE, SW, SE);
[..."░▒▓"].forEach((c, i) => SHAPES.set(c, { shade: (i + 1) / 4 }));

// These join up with themselves across: a run of one is drawn as one.
for (const s of SHAPES.values()) {
  s.across = Boolean(s.shade) || s.arms === (LEFT | RIGHT) || Boolean(s.boxes?.every((b) => b[0] === 0 && b[2] === 8));
}

/** The shape a character draws, if it is a line or a block. */
export const shape = (c) => SHAPES.get(c);

/** Characters every monospace font has, at one cell's width. */
const sure = (text) => /^[\x20-\x7e\xa1-\xff]$/.test(text);

/**
 * The line as runs, left to right: `{text, look, cells}`, plus `shape` when it is drawn,
 * `boxed` when it needs a cell of its own to stay in line, and `cursor` where that is.
 * What is blank to the end of the line is left out.
 */
export function runs(line, cols, cursor = -1) {
  const row = cells(line, cols);
  if (cursor >= 0) while (row.length <= cursor) row.push({ text: " ", wide: false, look: PLAIN });
  const out = [];
  row.forEach((cell, i) => {
    if (!cell) return;
    const here = i === cursor || (cell.wide && i + 1 === cursor);
    const drawn = shape(cell.text);
    const boxed = !drawn && !sure(cell.text);
    const last = out.at(-1);
    const joins = last && !here && !last.cursor && same(last.look, cell.look);
    if (joins && !drawn && !boxed && !last.shape && !last.boxed) {
      last.text += cell.text;
      last.cells += 1;
    } else if (joins && drawn?.across && last.shape === drawn) {
      last.cells += 1;
    } else {
      const run = { text: cell.text, look: cell.look, cells: cell.wide ? 2 : 1 };
      if (drawn) run.shape = drawn;
      if (boxed) run.boxed = true;
      if (here) run.cursor = true;
      out.push(run);
    }
  });
  while (out.length > 0) {
    const last = out.at(-1);
    if (last.cursor || last.shape || last.boxed || last.look.bg !== null || last.look.on & (INVERSE | UNDERLINE)) break;
    last.text = last.text.trimEnd();
    if (last.text) break;
    out.pop();
  }
  return out;
}

const BASE = [
  "#5b6572", "#ff7b72", "#7ee787", "#e3b341", "#79c0ff", "#d2a8ff", "#56d4dd", "#c9d1d9",
  "#838d9a", "#ffa198", "#a5f0ac", "#f2cc60", "#a5d6ff", "#e2c5ff", "#8be4ea", "#f0f6fc",
];

/** A colour as CSS has it; null is the terminal's own. */
export function colour(c) {
  if (c === null || typeof c === "string") return c;
  if (c < 16) return BASE[c];
  if (c >= 232) {
    const v = 8 + (c - 232) * 10;
    return `rgb(${v} ${v} ${v})`;
  }
  const n = c - 16;
  const level = (v) => (v === 0 ? 0 : 55 + v * 40);
  return `rgb(${level(Math.floor(n / 36))} ${level(Math.floor(n / 6) % 6)} ${level(n % 6)})`;
}

const TEXT = "#c9d1d9";
const PAPER = "#0c0f13";
const LINE = "max(1px, 0.07em)";

function shapeImages({ arms, boxes, shade }) {
  const fill = "linear-gradient(currentColor, currentColor)";
  if (shade) return [[fill, "0 0", "100% 100%"]];
  if (boxes) {
    // A background's position is where its own point falls on the cell's same point.
    const place = (from, size) => (size === 8 ? "0" : `${(100 * from) / (8 - size)}%`);
    return boxes.map(([x, y, w, h]) => [
      fill,
      `${place(x, w)} ${place(y, h)}`,
      `${w * 12.5}% ${h * 12.5}%`,
    ]);
  }
  if (arms === (LEFT | RIGHT)) return [[fill, "0 50%", `100% ${LINE}`]];
  const half = `calc(50% + ${LINE} / 2)`;
  return [
    arms & UP && [fill, "50% 0", `${LINE} ${half}`],
    arms & DOWN && [fill, "50% 100%", `${LINE} ${half}`],
    arms & LEFT && [fill, "0 50%", `${half} ${LINE}`],
    arms & RIGHT && [fill, "100% 50%", `${half} ${LINE}`],
  ].filter(Boolean);
}

/** Draw a line into `el`, replacing what it showed. */
export function draw(el, line, cols, cursor = -1) {
  const doc = el.ownerDocument;
  const made = runs(line, cols, cursor).map((run) => {
    const { fg, bg, on } = run.look;
    const inverse = Boolean(on & INVERSE) !== Boolean(run.cursor);
    const ink = colour(fg) ?? TEXT;
    const paper = colour(bg);
    if (!run.shape && !run.boxed && !run.cursor && fg === null && bg === null && on === 0) {
      return doc.createTextNode(run.text);
    }
    const i = doc.createElement("i");
    if (run.shape) {
      const images = shapeImages(run.shape);
      i.className = "cell";
      i.style.backgroundImage = images.map((x) => x[0]).join(", ");
      i.style.backgroundPosition = images.map((x) => x[1]).join(", ");
      i.style.backgroundSize = images.map((x) => x[2]).join(", ");
      if (run.shape.shade) i.style.opacity = run.shape.shade;
    } else {
      i.textContent = run.text;
      if (run.boxed) i.className = "cell";
    }
    if (run.shape || run.boxed) i.style.width = `${run.cells}ch`;
    i.style.color = inverse ? (paper ?? PAPER) : ink;
    if (inverse) i.style.backgroundColor = run.cursor && fg === null ? "#ffb547" : ink;
    else if (paper) i.style.backgroundColor = paper;
    if (on & BOLD) i.style.fontWeight = "700";
    if (on & DIM && !run.shape) i.style.opacity = "0.62";
    if (on & ITALIC) i.style.fontStyle = "italic";
    if (on & UNDERLINE) i.style.textDecoration = "underline";
    return i;
  });
  // An empty line keeps its height.
  el.replaceChildren(...(made.length > 0 ? made : [doc.createElement("br")]));
}
