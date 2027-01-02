// Odnu's plugin for OpenCode, in OpenCode's screen: /odnu:undo, /odnu:redo and /odnu:turns
// in its menu of commands. Odnu answers them itself: the model never gets them, so they
// take no turn and no tokens. What the model is told of an undo is in server.js.

import { tell, transcript } from "./odnu.js";

const MISSING =
  "Odnu didn't answer. Install it, or update it: https://odnu.dev/docs/install.html";

export default {
  id: "odnu.tui",
  tui: async (api) => {
    const where = () => {
      const route = api.route.current;
      const session = route.name === "session" ? route.params?.sessionID : undefined;
      return {
        pid: process.pid,
        cwd: api.state.path.directory,
        sessionID: session,
        transcriptPath: session ? transcript(session) : undefined,
      };
    };
    // OpenCode draws no message over one it showed on another screen, as its first screen
    // before a session opens: it keeps the old one and draws neither. So the one it has is
    // let go first, in a millisecond, and this one shown once it has gone.
    const show = (message) => {
      const toast = { title: "Odnu", message, variant: "info" };
      api.ui.toast({ ...toast, duration: 1 });
      setTimeout(() => api.ui.toast({ ...toast, duration: 8000 }), 20);
    };
    const ask = (asked) => tell({ ...where(), hookEventName: "Command", asked });
    const run = async (asked) => {
      const answer = await ask(asked);
      show(answer?.text ?? MISSING);
    };
    // The turns, the latest first: the one picked is undone, or brought back if it was.
    const turns = async () => {
      const answer = await ask("turns");
      const listed = answer?.turns;
      if (!Array.isArray(listed) || listed.length === 0) return show(answer?.text ?? MISSING);
      api.ui.dialog.replace(() =>
        api.ui.DialogSelect({
          title: "Odnu: pick a turn to undo, or one to bring back",
          options: listed.map((t) => ({
            title: `${t.turn}  ${t.input}`,
            description: t.changed,
            value: t,
          })),
          onSelect: (option) => {
            api.ui.dialog.clear();
            const t = option.value;
            run(`${t.undone ? "redo" : "undo"} ${t.turn}`);
          },
        }),
      );
    };
    const commands = [
      {
        name: "odnu.undo",
        title: "Undo the latest turn that changed files",
        slash: "odnu:undo",
        run: () => run("undo"),
      },
      {
        name: "odnu.redo",
        title: "Bring back the turn undone last",
        slash: "odnu:redo",
        run: () => run("redo"),
      },
      {
        name: "odnu.turns",
        title: "The turns here: undo one, or bring one back",
        slash: "odnu:turns",
        run: turns,
      },
    ];
    if (api.keymap?.registerLayer) {
      api.keymap.registerLayer({
        commands: commands.map((c) => ({
          namespace: "palette",
          name: c.name,
          title: c.title,
          category: "Odnu",
          slashName: c.slash,
          run: c.run,
        })),
      });
    } else if (api.command) {
      api.command.register(() =>
        commands.map((c) => ({
          title: c.title,
          value: c.name,
          category: "Odnu",
          slash: { name: c.slash },
          onSelect: c.run,
        })),
      );
    }
    // Once on each computer: that turns are recorded here, and how to take one back.
    tell({ ...where(), hookEventName: "Hello" }).then((answer) => {
      if (typeof answer?.hello === "string") show(answer.hello);
    });
  },
};
