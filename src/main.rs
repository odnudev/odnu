/// `print!` for what a command prints: a reader that stops reading (`odnu ls | head`)
/// ends the command quietly instead of with a panic. See `cli::out`.
macro_rules! out {
    ($($arg:tt)*) => {
        $crate::cli::out(format_args!($($arg)*))
    };
}

/// `println!`, the same way.
macro_rules! outln {
    () => {
        $crate::cli::out(format_args!("\n"))
    };
    ($($arg:tt)*) => {
        $crate::cli::out(format_args!("{}\n", format_args!($($arg)*)))
    };
}

mod agentlog;
mod autostart;
mod cli;
mod click;
mod client;
#[cfg(windows)]
mod conpty;
mod far;
mod flags;
mod hold;
mod hook;
mod ipc;
mod ledger;
mod machines;
mod mcp;
mod notify;
mod paths;
mod phone;
#[cfg(any(target_os = "macos", test))]
mod procs;
mod proto;
mod replay;
mod review;
mod sandbox;
mod server;
mod status;
mod supervise;
mod sys;
mod term;
mod termaxa;
mod tui;
mod visible;
mod worktree;
#[cfg(unix)]
mod wrap;
#[cfg(windows)]
#[path = "wrap_windows.rs"]
mod wrap;

use clap::{Parser, Subcommand};

/// Terminals that outlive you, one API for every client, status from OSC 7501.
#[derive(Parser)]
#[command(name = "odnu", version, about, long_about = None)]
pub struct Cli {
    /// Server session name (one socket per session).
    #[arg(long, global = true, default_value = "default")]
    session: String,
    /// Speak the protocol through a command instead of the local socket,
    /// e.g. --via "ssh box odnu connect".
    #[arg(long, global = true)]
    via: Option<String>,
    /// Use the server of a machine in the config ([[machine]], with its name and via).
    /// A terminal there can also be named as NAME:ID, e.g. box:t3.
    #[arg(long, global = true, conflicts_with = "via")]
    machine: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// The TUI: every terminal in a sidebar, the other machines' in the config too,
    /// one attached (default command).
    Ui {
        /// Open on this terminal: an id or name, or a link to one
        /// (`odnu:terminal/SESSION/ID`, what clicking a Windows notification opens).
        /// One that's gone opens the TUI as usual.
        terminal: Option<String>,
        /// This is the window that clicked notifications open in.
        #[arg(long, hide = true)]
        clicks: bool,
    },
    /// Start a program in a new terminal. Without --bg, attach to it (or, when
    /// stdout is not a terminal, wait for it to exit and print its screen).
    Run {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
        /// key=value, repeatable.
        #[arg(long = "label")]
        labels: Vec<String>,
        /// never | on-failure | always
        #[arg(long)]
        restart: Option<String>,
        /// Start it and return its id.
        #[arg(long)]
        bg: bool,
        /// ROWSxCOLS (default: this terminal's size, else 24x80).
        #[arg(long)]
        size: Option<String>,
        /// Don't record agent turns (snapshots and diffs) for this terminal.
        #[arg(long)]
        no_ledger: bool,
        /// Infer its turns from typing and quiet while it reports no status: a turn
        /// opens on an Enter on typed text and ends once output stops. On by itself for
        /// Gemini CLI.
        #[arg(long)]
        infer_turns: bool,
        /// Start it in a git worktree of its own, beside the repository:
        /// REPO.worktrees/NAME, on the branch odnu/NAME, made from the commit checked
        /// out, or found from an earlier run. NAME is the terminal's name unless given
        /// as --worktree=NAME.
        #[arg(long, value_name = "NAME", num_args = 0..=1, require_equals = true, default_missing_value = "")]
        worktree: Option<String>,
        /// Run the agent in a Docker Sandbox, with sbx: odnu run --sandbox -- claude. The
        /// sandbox is named for the agent and the folder, so the next run goes back to
        /// it; --sandbox=NAME names it.
        #[arg(long, value_name = "NAME", num_args = 0..=1, require_equals = true, default_missing_value = "")]
        sandbox: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        argv: Vec<String>,
    },
    /// Run a program in this terminal (a tmux or herdr pane, any window) and record
    /// it like one of Odnu's own: status, attention, and its turns in the ledger.
    /// Every byte passes through unchanged. If no server can be reached, or this is
    /// already one of its terminals, the program just runs.
    Wrap {
        /// Its name in Odnu (default: the program's name).
        #[arg(long)]
        name: Option<String>,
        /// key=value, repeatable.
        #[arg(long = "label")]
        labels: Vec<String>,
        /// Don't record its turns (snapshots and diffs).
        #[arg(long)]
        no_ledger: bool,
        /// Infer its turns from typing and quiet while it reports no status. On by
        /// itself for Gemini CLI.
        #[arg(long)]
        infer_turns: bool,
        /// Run it in a git worktree of its own, as `odnu run --worktree` does:
        /// REPO.worktrees/NAME, on the branch odnu/NAME. NAME is its name in Odnu
        /// unless given as --worktree=NAME.
        #[arg(long, value_name = "NAME", num_args = 0..=1, require_equals = true, default_missing_value = "")]
        worktree: Option<String>,
        /// The program and its arguments, e.g. `-- claude`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        argv: Vec<String>,
    },
    /// List terminals.
    Ls {
        #[arg(long)]
        json: bool,
        #[arg(long = "label")]
        labels: Vec<String>,
        /// Also list earlier runs restored from saved ledgers, which hold turns only,
        /// and the terminals of every machine in the config, as NAME:ID.
        #[arg(long)]
        all: bool,
    },
    /// The machines in the config ([[machine]]), and whether each answers.
    Machines,
    /// One terminal's facts as JSON.
    Get { id: String },
    /// Print the screen, plus --lines of scrollback.
    Read {
        id: String,
        #[arg(long, default_value_t = 0)]
        lines: usize,
    },
    /// Type text into a terminal and press Enter.
    Send {
        id: String,
        text: Vec<String>,
        /// Don't press Enter.
        #[arg(long)]
        no_enter: bool,
        /// Then wait for the turn to end (or output to go quiet).
        #[arg(long)]
        wait: bool,
        /// Seconds; with --wait.
        #[arg(long)]
        timeout: Option<f64>,
    },
    /// Press named keys: enter esc tab up down left right ctrl-c ...
    Keys { id: String, keys: Vec<String> },
    /// Wait until settled (status not working, or quiet), attention, or exit.
    Wait {
        id: String,
        #[arg(long, default_value = "settled")]
        until: String,
        /// Seconds.
        #[arg(long)]
        timeout: Option<f64>,
        #[arg(long)]
        after_turn: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Attach full-screen (Ctrl-b d detaches).
    Attach { id: String },
    /// End a terminal's program and its whole session.
    Kill { id: String },
    /// Kill if running, then start the same command again.
    Restart { id: String },
    /// Forget a finished terminal. Its worktree and branch go too, once merged.
    Rm {
        id: String,
        #[arg(long)]
        force: bool,
    },
    /// Squash an agent's worktree branch into the branch you started it from, as one
    /// commit, committing what it left uncommitted first.
    Merge {
        id: String,
        /// The commit's message, instead of one made from the turns' prompts.
        #[arg(short, long)]
        message: Option<String>,
    },
    /// Mark as looked at (clears notice/done/error/bell attention).
    Ack { id: String },
    /// Name a terminal; the name stays. An empty name ("") gives back its automatic
    /// one: a shell's after what runs in it, any other's its program's.
    Rename { id: String, name: String },
    /// Set labels (key=value) or remove them (key=).
    Label { id: String, pairs: Vec<String> },
    /// Report status for a terminal from outside it (hooks, gates, CI).
    Status {
        id: String,
        /// Who is reporting, e.g. termaxa.
        #[arg(long)]
        source: String,
        /// idle | working | done | blocked | error
        state: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        msg: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        progress: Option<u8>,
        /// A record id under the source (OSC 7501 id grammar).
        #[arg(long)]
        record: Option<String>,
        /// Remove this source's records instead.
        #[arg(long)]
        clear: bool,
    },
    /// Print an OSC 7501 report for the terminal you're in (for scripts):
    /// `odnu emit working --msg "Syncing photos"`.
    Emit {
        /// idle | working | done | blocked | error | clear
        state: String,
        #[arg(long)]
        msg: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        app: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        progress: Option<u8>,
        /// Record id (OSC 7501 id grammar); omit for the root record.
        #[arg(long)]
        id: Option<String>,
    },
    /// Agent turns: what each changed. Without an id, the ones waiting for review, and
    /// the latest kept and undone.
    Turns {
        id: Option<String>,
        /// Without an id: every turn, reviewed or not, and every machine's in the
        /// config too, as NAME:ID.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show what a turn changed (default: the latest finished turn).
    Diff {
        id: String,
        turn: Option<u32>,
        #[arg(long)]
        path: Option<String>,
    },
    /// Write a terminal's turns as one HTML page, to read a run back turn by turn or
    /// publish it: what each was asked, how it ended, what it ran, the notes and flags on
    /// it, and its diff. To `odnu-replay-NAME-ID.html` here, or `--out` (`-`: stdout).
    Replay {
        id: String,
        #[arg(long, short)]
        out: Option<String>,
    },
    /// Show what a turn ran: the agent's tool calls, from its session log (default:
    /// the latest finished turn).
    Ran {
        id: String,
        turn: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    /// Mark a turn as reviewed and kept. With --fine, keep every turn the review found
    /// fine (✓), in each checkout as far as the first turn that has to wait.
    Keep {
        #[arg(required_unless_present = "fine")]
        id: Option<String>,
        turn: Option<u32>,
        #[arg(long, conflicts_with_all = ["id", "turn"])]
        fine: bool,
    },
    /// Put back the files a turn changed. Refuses files changed since unless --force.
    Undo {
        id: String,
        turn: Option<u32>,
        #[arg(long)]
        force: bool,
    },
    /// Undo a turn and every turn after it in the same checkout, any agent's, newest
    /// first. Stops at the first it can't undo; --force undoes over later edits.
    Rewind {
        id: String,
        turn: u32,
        #[arg(long)]
        force: bool,
        /// Only list the turns it would undo.
        #[arg(long)]
        dry_run: bool,
    },
    /// Re-apply an undone turn.
    Redo {
        id: String,
        turn: Option<u32>,
        #[arg(long)]
        force: bool,
    },
    /// Attach a note to a turn: what a review found, and a verdict. The words follow
    /// the turn, or come on stdin with `-`. Inside an Odnu terminal, the note says it
    /// came from that terminal.
    Note {
        id: String,
        turn: u32,
        /// ok, look (worth a look) or problem.
        #[arg(long, value_parser = ["ok", "look", "problem"])]
        verdict: Option<String>,
        /// Who wrote it, if not you or this terminal.
        #[arg(long)]
        by: Option<String>,
        /// The words; `-` reads them from stdin.
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Ask the review command from the config for a second opinion on a turn
    /// (default: the latest finished turn). Its answer comes back as a note.
    Ask {
        id: String,
        turn: Option<u32>,
        /// Wait for the answer, and print it.
        #[arg(long)]
        wait: bool,
    },
    /// Show a turn as a review reads it: what the agent was asked, what it ran, how it
    /// ended, and its diff (default: the latest finished turn).
    Show { id: String, turn: Option<u32> },
    /// Mark the agent in a terminal as the reviewer of the project it works in: each
    /// other agent's turn there that changes files goes to it as a task, and it
    /// answers with notes. Each project has its own. Without an id, show the reviewers
    /// and what waits for each.
    Reviewer {
        id: Option<String>,
        /// That terminal is a reviewer no more; without an id, none is.
        #[arg(long)]
        off: bool,
        /// Start a reviewer for the project this folder is in, in a worktree of its
        /// own, and mark it: Claude Code, made to read and to run the project's own
        /// checks only. A program after `--` runs instead.
        #[arg(long, conflicts_with_all = ["id", "off"])]
        start: bool,
        /// With --start, the program to run, after `--`.
        #[arg(last = true, requires = "start")]
        argv: Vec<String>,
    },
    /// Show the notes on a turn (default: the latest finished turn).
    Notes {
        id: String,
        turn: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    /// Termaxa, offered: whether it watches the Claude Code sessions Odnu starts. With
    /// no word, what is there and what Odnu does with it; `on` watches from the next
    /// session Odnu starts (installing Termaxa first, with Homebrew or cargo, if it
    /// isn't there), `off` stops that.
    Termaxa {
        #[arg(value_parser = ["on", "off"])]
        action: Option<String>,
    },
    /// Odnu on your phone: what needs you, each terminal, and every turn to keep or undo.
    /// With no word, pairs a phone: a code to scan, once Tailscale carries the page to
    /// your own devices (it asks first).
    Phone {
        #[command(subcommand)]
        action: Option<PhoneCmd>,
        /// The page's address on another private network than Tailscale, which you have
        /// put in front of it.
        #[arg(long, value_name = "https://NAME")]
        url: Option<String>,
        /// The page's port on this machine, which nothing else reaches (default: 7501).
        #[arg(long)]
        port: Option<u16>,
        /// Set Tailscale up without asking.
        #[arg(long, short)]
        yes: bool,
    },
    /// The TUI's review queue: every unreviewed turn, with its diff.
    Review,
    /// The TUI's board: every terminal, grouped by what it needs from you.
    Board,
    /// Stream events as JSON lines.
    Events {
        #[arg(long = "label")]
        labels: Vec<String>,
        /// The events of every machine in the config too, their ids NAME:ID.
        #[arg(long)]
        all: bool,
    },
    /// List the API's methods.
    Methods,
    /// Manage the server.
    Server {
        #[command(subcommand)]
        action: ServerCmd,
    },
    /// Bridge stdin/stdout to the local server (for `ssh host odnu connect`).
    Connect,
    /// What an agent's own hooks run, so that its turns are recorded in whatever window
    /// it is in. Odnu's plugins set this up (AGENT: claude-code, codex, copilot, grok,
    /// antigravity, opencode or droid).
    Hook { agent: String },
    /// Odnu's turns as tools, for an agent that speaks the Model Context Protocol (MCP),
    /// on standard input and output.
    Mcp {
        /// Only what a reviewer needs: reading a turn, and noting what it found.
        #[arg(long)]
        review: bool,
    },
    #[command(name = "__print-env", hide = true)]
    PrintEnv,
    /// Keep one terminal's program alive while servers come and go (started by the
    /// server, with the program's spec on stdin).
    #[command(name = "__hold", hide = true)]
    Hold,
    /// What Windows runs when a notification is clicked, with the link it carries.
    #[command(name = "__click", hide = true)]
    Click { link: String },
}

impl Cmd {
    /// The terminal a command is about, when it names one: `NAME:ID` there names a
    /// terminal on a machine in the config.
    fn target(&mut self) -> Option<&mut String> {
        match self {
            Cmd::Get { id }
            | Cmd::Read { id, .. }
            | Cmd::Send { id, .. }
            | Cmd::Keys { id, .. }
            | Cmd::Wait { id, .. }
            | Cmd::Attach { id }
            | Cmd::Kill { id }
            | Cmd::Restart { id }
            | Cmd::Rm { id, .. }
            | Cmd::Merge { id, .. }
            | Cmd::Ack { id }
            | Cmd::Rename { id, .. }
            | Cmd::Label { id, .. }
            | Cmd::Status { id, .. }
            | Cmd::Diff { id, .. }
            | Cmd::Replay { id, .. }
            | Cmd::Ran { id, .. }
            | Cmd::Undo { id, .. }
            | Cmd::Rewind { id, .. }
            | Cmd::Redo { id, .. }
            | Cmd::Note { id, .. }
            | Cmd::Ask { id, .. }
            | Cmd::Show { id, .. }
            | Cmd::Notes { id, .. } => Some(id),
            Cmd::Turns { id, .. } | Cmd::Reviewer { id, .. } | Cmd::Keep { id, .. } => id.as_mut(),
            _ => None,
        }
    }
}

#[derive(Subcommand)]
pub enum ServerCmd {
    /// Run in the foreground.
    Run,
    /// Start in the background if not running.
    Start,
    /// Stop the server. Its terminals keep running, and the next server (started by
    /// any Odnu command) takes them over.
    Stop {
        /// End every terminal too.
        #[arg(long)]
        kill: bool,
    },
    Status,
    /// Start the server whenever you log in (on WSL, when you log in to Windows), so
    /// it's up after the machine restarts. Through a systemd user unit on Linux, a
    /// LaunchAgent on macOS, and on WSL a Windows task, with WSL kept running when no
    /// window is open.
    Autostart {
        /// Undo it.
        #[arg(long)]
        off: bool,
    },
}

#[derive(Subcommand)]
pub enum PhoneCmd {
    /// The page's address, and the phones that may use it.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Unpair a phone, at once: by its name or id, or every one with --all.
    Unpair {
        #[arg(required_unless_present = "all")]
        phone: Option<String>,
        #[arg(long, conflicts_with = "phone")]
        all: bool,
    },
    /// What phones did: typed, answered, kept, undid. What was typed isn't kept.
    Log {
        /// The latest this many.
        #[arg(short = 'n', default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Turn the page off. Paired phones stay paired.
    Off,
}

fn main() {
    let cli = Cli::parse();
    if let Some(Cmd::Emit {
        state,
        msg,
        title,
        app,
        kind,
        progress,
        id,
    }) = &cli.cmd
    {
        std::process::exit(cli::emit(state, msg, title, app, kind, *progress, id));
    }
    if let Some(Cmd::Hold) = cli.cmd {
        std::process::exit(hold::main());
    }
    if let Some(Cmd::PrintEnv) = cli.cmd {
        let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        outln!("{}", serde_json::to_string(&env).unwrap());
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = rt.block_on(cli::dispatch(cli));
    rt.shutdown_timeout(std::time::Duration::from_millis(100));
    std::process::exit(code);
}
