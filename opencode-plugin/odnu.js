// How Odnu's plugin for OpenCode asks Odnu: each event goes to `odnu hook opencode` on its
// standard input, one after another in the order they happened, and Odnu's answer, if it
// has one, comes back as JSON on its standard output. Whatever goes wrong, OpenCode goes on
// without it: an event that finds no Odnu gets no answer.

import { spawn } from "node:child_process";
import os from "node:os";
import path from "node:path";

// What each session's turns ran, a file for each, which Odnu reads: OpenCode keeps its own
// in a database.
export const FOLDER = path.join(
  process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share"),
  "opencode",
  "odnu",
);

/** The file of what a session's turns ran. */
export function transcript(session) {
  return path.join(FOLDER, `${String(session).replace(/[^A-Za-z0-9_-]/g, "")}.jsonl`);
}

// How long an answer may take: a prompt waits for the snapshot of the files it starts from,
// which the first time may have to start Odnu's server.
const WITHIN_MS = 10_000;

let queue = Promise.resolve();

/** Tells Odnu of an event, after those told before it. Resolves to its answer, or null. */
export function tell(event) {
  const answer = queue.then(() => once(event));
  queue = answer.catch(() => null);
  return answer;
}

/** Resolves once Odnu has had every event told so far. */
export function told() {
  return queue;
}

function once(event) {
  return new Promise((resolve) => {
    let child;
    try {
      child = spawn("odnu", ["hook", "opencode"], {
        stdio: ["pipe", "pipe", "ignore"],
        windowsHide: true,
      });
    } catch {
      resolve(null);
      return;
    }
    let out = "";
    let over = false;
    const done = (answer) => {
      if (over) return;
      over = true;
      clearTimeout(timer);
      resolve(answer);
    };
    const timer = setTimeout(() => {
      try {
        child.kill();
      } catch {}
      done(null);
    }, WITHIN_MS);
    child.on("error", () => done(null));
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (d) => {
      out += d;
    });
    child.on("close", () => {
      try {
        done(out.trim() ? JSON.parse(out) : null);
      } catch {
        done(null);
      }
    });
    child.stdin.on("error", () => {});
    child.stdin.end(JSON.stringify(event));
  });
}
