// Odnu's plugin for OpenCode, in OpenCode's server: it tells Odnu when a turn of yours
// starts and how it ends, keeps what each turn ran where Odnu reads it, and gives the model
// Odnu's word of an undo with the next message. The commands are in tui.js.

import fs from "node:fs";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { FOLDER, tell, told, transcript as log } from "./odnu.js";

// The most of a value those files keep.
const KEEP = 2000;
// How long they are kept: a turn has read what it ran long before.
const DAYS = 30;

export default {
  id: "odnu",
  server: async ({ client, directory }) => {
    const base = { pid: process.pid, cwd: directory };
    const subagents = new Set();
    // The messages of the model's: their words are what a turn said last.
    const answers = new Set();
    // The sessions with a turn under way, what each said last, and the calls written.
    const open = new Set();
    const said = new Map();
    const calls = new Map();
    // Odnu hears of nothing before the first prompt, which names the session: one that goes
    // on from a window that has closed goes on in that one's terminal.
    prune();

    const subagent = async (session) => {
      if (subagents.has(session)) return true;
      try {
        const got = await client.session.get({ path: { id: session } });
        if (got?.data?.parentID) subagents.add(session);
      } catch {}
      return subagents.has(session);
    };

    const end = (session, hookEventName, text) => {
      if (!open.delete(session)) return;
      tell({ ...base, hookEventName, sessionID: session, text, transcriptPath: log(session) });
    };

    // A call is written once it has its input, and how it went once it is over. One that is
    // still running when its turn ends, stopped with it, has no end in the file.
    const part = (p) => {
      if (!p || !open.has(p.sessionID)) return;
      if (p.type === "text") {
        if (!p.synthetic && answers.has(p.messageID) && p.text) said.set(p.sessionID, p.text);
        return;
      }
      if (p.type !== "tool") return;
      const state = p.state ?? {};
      const seen = calls.get(p.sessionID) ?? new Map();
      calls.set(p.sessionID, seen);
      if (!seen.has(p.callID) && state.status !== "pending") {
        seen.set(p.callID, "called");
        write(p.sessionID, {
          opencode: "call",
          at: state.time?.start ?? Date.now(),
          id: p.callID,
          tool: p.tool,
          input: kept(state.input ?? {}),
        });
      }
      if ((state.status === "completed" || state.status === "error") && seen.get(p.callID) !== "over") {
        seen.set(p.callID, "over");
        write(p.sessionID, {
          opencode: "result",
          at: state.time?.end ?? Date.now(),
          id: p.callID,
          tool: p.tool,
          status: state.status,
          exit: state.metadata?.exit ?? null,
          output: kept(state.output ?? ""),
          error: kept(state.error ?? ""),
        });
      }
    };

    return {
      // The window closes, or `opencode run` ends as soon as its turn has: Odnu hears of
      // that first, and of the window closing.
      dispose: () => {
        tell({ ...base, hookEventName: "SessionEnd" });
        return told();
      },

      "chat.message": async (_input, output) => {
        const message = output.message;
        const session = message.sessionID;
        // A subagent's prompt is part of the turn that started it.
        if (await subagent(session)) return;
        const texts = (synthetic) =>
          output.parts
            .filter((p) => p.type === "text" && !p.synthetic === !synthetic)
            .map((p) => p.text)
            .join("\n")
            .trim();
        const typed = texts(false);
        // What OpenCode sends on by itself, as after it compacts a session, is no prompt typed.
        const prompt = typed || texts(true);
        const answer = await tell({
          ...base,
          hookEventName: "UserPromptSubmit",
          sessionID: session,
          messageID: message.id,
          prompt,
          own: !typed,
          transcriptPath: log(session),
        });
        const note = (text) =>
          output.parts.push({
            id: partID(),
            sessionID: session,
            messageID: message.id,
            type: "text",
            text,
            synthetic: true,
          });
        // One of Odnu's commands, typed: OpenCode sends it to the model, and Odnu has
        // answered it already.
        if (typeof answer?.answered === "string") {
          if (typeof answer.news === "string") note(answer.news);
          toast(client, answer.answered);
          return;
        }
        open.add(session);
        said.delete(session);
        calls.delete(session);
        if (typed) write(session, { opencode: "prompt", at: message.time?.created ?? Date.now(), text: typed });
        if (typeof answer?.news === "string") note(answer.news);
      },

      event: async ({ event }) => {
        const p = event.properties ?? {};
        switch (event.type) {
          case "session.created":
          case "session.updated":
            if (p.info?.parentID) subagents.add(p.info.id);
            return;
          case "message.updated":
            if (p.info?.role === "assistant") answers.add(p.info.id);
            return;
          case "message.part.updated":
            return part(p.part);
          case "permission.asked":
            tell({
              ...base,
              hookEventName: "PermissionRequest",
              sessionID: p.sessionID,
              permission: p.permission,
              patterns: p.patterns,
              metadata: p.metadata,
            });
            return;
          case "question.asked":
            tell({ ...base, hookEventName: "QuestionAsked", sessionID: p.sessionID, questions: p.questions });
            return;
          case "permission.replied":
          case "question.replied":
          case "question.rejected":
            tell({ ...base, hookEventName: "Answered", sessionID: p.sessionID, reply: p.reply });
            return;
          case "session.error":
            if (!p.sessionID || subagents.has(p.sessionID)) return;
            if (p.error?.name === "MessageAbortedError") return end(p.sessionID, "Interrupted");
            return end(p.sessionID, "Error", p.error?.data?.message ?? p.error?.name);
          case "session.idle":
            return end(p.sessionID, "Stop", said.get(p.sessionID));
        }
      },
    };
  },
};

function write(session, line) {
  try {
    fs.mkdirSync(FOLDER, { recursive: true });
    fs.appendFileSync(log(session), JSON.stringify(line) + "\n");
  } catch {}
}

function prune() {
  try {
    const before = Date.now() - DAYS * 86_400_000;
    for (const name of fs.readdirSync(FOLDER)) {
      const file = path.join(FOLDER, name);
      if (name.endsWith(".jsonl") && fs.statSync(file).mtimeMs < before) fs.unlinkSync(file);
    }
  } catch {}
}

// A value as the file keeps it: a long text cut short, and of a patch only the lines that
// name its files.
function kept(v) {
  if (typeof v === "string") {
    if (v.length <= KEEP) return v;
    if (v.includes("*** Begin Patch"))
      return v
        .split("\n")
        .filter((l) => l.startsWith("*** "))
        .join("\n");
    return v.slice(0, KEEP);
  }
  if (Array.isArray(v)) return v.slice(0, 100).map(kept);
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, kept(x)]));
  return v;
}

// As in tui.js: the message OpenCode shows is let go first, and this one shown once it has
// gone, so that the window draws it.
async function toast(client, message) {
  const body = { title: "Odnu", message, variant: "info" };
  try {
    await client.tui.showToast({ body: { ...body, duration: 1 } });
    await new Promise((gone) => setTimeout(gone, 20));
    await client.tui.showToast({ body: { ...body, duration: 8000 } });
  } catch {}
}

// A new part's id, as OpenCode makes them: the time, a count, and letters at random.
let last = 0;
let count = 0;
function partID() {
  const now = Date.now();
  if (now !== last) {
    last = now;
    count = 0;
  }
  count += 1;
  const n = BigInt(now) * 4096n + BigInt(count);
  let hex = "";
  for (let i = 0; i < 6; i++) hex += Number((n >> BigInt(40 - 8 * i)) & 255n).toString(16).padStart(2, "0");
  const letters = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
  let rest = "";
  for (const b of randomBytes(14)) rest += letters[b % 62];
  return `prt_${hex}${rest}`;
}
