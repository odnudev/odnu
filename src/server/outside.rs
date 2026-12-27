//! Agents in a window of their own: a terminal, an editor or an app that Odnu runs
//! nothing in. Their hooks say what happens in them (`agent.event`, which `odnu hook`
//! sends), and each has a terminal here like any other agent's, with its status, its
//! turns and what needs you. Only its screen and its keyboard are elsewhere: what shows
//! here is what it said, and nothing is typed into it or ended from here.
//!
//! What hooks leave out (a prompt answered, an interrupt an older agent has no hook for,
//! a window closed) is read from the agent's process and its own files, as each agent
//! keeps them (`agentlog.rs`).

use super::*;
use agentlog::{Doing, Stands};

/// How long an answer waits for the snapshot of its turn's start, or of its end. An
/// agent whose hook waits for the answer changes nothing before then.
const SNAPSHOT_WAIT: Duration = Duration::from_secs(3);
/// An agent idle this long, by its own files, with nothing said of its turn's end, was
/// interrupted.
const UNSAID_MS: u64 = 1_000;
/// An agent that said its turn is over and stays busy, saying nothing more: something of
/// its own still runs (another hook, say). After this long the turn is over all the same.
const ENDING_MS: u64 = 60_000;
/// A turn open for less than this when a hook answers a prompt is that prompt's.
const JUST_OPENED_MS: u64 = 3_000;
/// An agent that asks says so in its own files well within this.
const ASKING_MS: u64 = 2_000;
/// A prompt that an agent in a terminal was given reaches its hooks well within this.
const JUST_GIVEN_MS: u64 = 10_000;
/// Codex's background process, once gone, is back well within this if Codex replaced it.
const REPLACED_MS: u64 = 20_000;
/// The most of a prompt, and of an agent's last words, its screen here shows.
const SHOWN_MAX: usize = 8_000;
/// The most of its last words, or of what it asks, that goes with its status.
const MSG_MAX: usize = 1_000;

/// What Odnu keeps of an agent in a window of its own, besides its terminal.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub(super) struct Outside {
    /// Its name as its hooks give it (`claude-code`).
    app: String,
    /// Its own id for its conversation, where one process has several.
    pub(super) conversation: Option<String>,
    /// Its process is one that Codex replaces when it updates, and then goes on.
    replaced: bool,
    pid: u32,
    /// When its process started ([`agentlog::born`]).
    born: u64,
    /// The folder it works in now, which its turns are taken in.
    pub(super) cwd: PathBuf,
    /// Its own id for the turn it is in, or was in last: a prompt that comes with the
    /// same one is a message in that turn.
    turn: Option<String>,
    /// When it last said something. What its files say from before then is old.
    #[serde(skip)]
    heard_ms: u64,
    /// How long its log was then.
    #[serde(skip)]
    log_len: u64,
    /// How long its log was when it was last looked at in full.
    #[serde(skip)]
    looked_len: u64,
    /// When this server last saw its process run. Another may take its place soon after.
    #[serde(skip)]
    ran_ms: u64,
    /// It said its turn is over, and its own files say it is still busy.
    #[serde(skip)]
    ending: Option<Ending>,
}

#[derive(Clone, Debug)]
struct Ending {
    state: State,
    said: Option<String>,
    since_ms: u64,
}

impl Outside {
    /// Its process, if it is still that one.
    fn runs(&self) -> bool {
        agentlog::born(self.pid) == Some(self.born)
    }

    /// The process it runs in, for a server that finds it in the last one's layout. One
    /// that Codex may be replacing now gets the time that takes (`goes_on`).
    pub(super) fn still_runs(&self) -> Option<u32> {
        (self.runs() || self.replaced).then_some(self.pid)
    }

    /// The same, for the server that takes it over now.
    pub(super) fn taken_over(self, now: u64) -> Outside {
        Outside {
            ran_ms: now,
            ..self
        }
    }
}

/// Why something can't be done to an agent in a window of its own.
pub(super) fn elsewhere(t: &Term, what: &str) -> (i64, String) {
    (
        code::PARAMS,
        format!(
            "{} {} is in a window of its own: {what} there",
            t.name,
            t.label()
        ),
    )
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EventParams {
    app: String,
    event: String,
    pid: u32,
    name: Option<String>,
    cwd: Option<String>,
    text: Option<String>,
    kind: Option<String>,
    turn: Option<String>,
    log: Option<String>,
    /// Its own id for the conversation, for an agent whose one process can have several,
    /// each in a window of its own. Each gets a terminal.
    conversation: Option<String>,
    /// The prompt is the agent's own (something it started has ended), not a person's.
    own: bool,
    /// The terminal its environment names. It runs in that one unless its process session
    /// is another: an editor or a tmux started from a terminal has the name too.
    terminal: Option<String>,
}

/// `agent.event`. A process Odnu doesn't know yet gets its terminal with its first
/// `start` or `prompt`; anything else from one is nothing to record. The answer to a
/// prompt comes once the files its turn starts from are in the ledger, and says which of
/// the agent's turns were undone or redone since it was last told.
///
/// `answered` says that a hook answered a prompt itself (`/odnu:undo`), so the agent never
/// got it. In a terminal of Odnu's its status said it works all the same: the turn that
/// opened is taken back.
///
/// Two agents aren't taken in. One that runs in a terminal here reports in it: its prompt is
/// only answered with what was undone. One that another agent here started works in that
/// one's turn, and is part of it.
///
/// Codex has one background process for all its windows, which runs the hooks of each. That
/// process and its environment say nothing of the window, so its conversation does: it is
/// in a terminal here if its prompt was just typed there ([`typed_here`]).
pub(super) async fn agent_event(shared: &Shared, p: Value) -> Reply {
    let q: EventParams = params(p)?;
    if !status::valid_app(&q.app) {
        return Err((code::PARAMS, "app must match [A-Za-z0-9_.+-]{1,32}".into()));
    }
    const EVENTS: [&str; 9] = [
        "start", "prompt", "answered", "blocked", "working", "done", "idle", "error", "exit",
    ];
    if !EVENTS.contains(&q.event.as_str()) {
        return Err((
            code::PARAMS,
            format!(
                "event must be one of {}, not {:?}",
                EVENTS.join(", "),
                q.event
            ),
        ));
    }
    let many = q.conversation.is_some() && agentlog::serves_many(q.pid);
    {
        let mut core = lock(shared);
        let leader = agentlog::session(q.pid);
        let here = match many {
            true => typed_here(&mut core, &q),
            false => q.terminal.as_deref().and_then(|k| core.find(k)),
        };
        let runs_here = |t: &Term| many || t.outside.is_none() && leader == t.pid();
        let here = here.filter(|id| core.terms.get(id).is_some_and(runs_here));
        if let Some(t) = here.and_then(|id| core.terms.get_mut(&id)) {
            if !many && leader.is_some_and(|l| under_an_agent(q.pid, l)) {
                return Ok(json!({ "terminal": null, "within": t.label() }));
            }
            let id = t.id;
            let news = match q.event.as_str() {
                "prompt" => {
                    if t.says_prompt(q.text.as_deref().unwrap_or("")) {
                        core.emit(id, "updated", vec!["turns"]);
                    }
                    core.terms.get_mut(&id).unwrap().news()
                }
                "answered" => {
                    if t.never_got(q.text.as_deref().unwrap_or(""), now_ms()) {
                        core.emit(id, "updated", vec!["turns"]);
                    }
                    json!({})
                }
                _ => json!({}),
            };
            // It had a terminal of its own until it was found here.
            let twice = core.terms.values().find(|t| t.has_conversation(&q));
            if let Some(twice) = twice.map(|t| t.id) {
                ended(&mut core, shared, twice);
            }
            return Ok(answer_of(&core.terms[&id], &news));
        }
    }
    let Some(born) = agentlog::born(q.pid).filter(|_| q.pid > 1) else {
        return Err((code::PARAMS, format!("no process {} of yours runs", q.pid)));
    };
    let cwd = match q.cwd.as_deref().map(PathBuf::from) {
        Some(d) if d.is_dir() => Some(d),
        _ => agentlog::proc_cwd(q.pid).map(PathBuf::from),
    };
    let now = now_ms();
    let (id, mut answer, turn) = {
        let mut core = lock(shared);
        if core.stopping {
            return Err((code::STOPPING, "the server is stopping".into()));
        }
        let known = core
            .terms
            .values()
            .find(|t| match q.conversation {
                Some(_) => t.has_conversation(&q),
                None => {
                    let o = t.outside.as_ref();
                    o.is_some_and(|o| o.pid == q.pid && o.born == born)
                }
            })
            .map(|t| t.id);
        // A conversation taken up again may begin with a prompt that a hook answers.
        let known_before = q.event == "answered" && had_before(&core, &q).is_some();
        let id = match (known, q.event.as_str()) {
            (Some(id), _) => id,
            (None, event) if matches!(event, "start" | "prompt") || known_before => {
                if let Some(within) = runs_within(&core, q.pid).filter(|_| !many) {
                    return Ok(json!({ "terminal": null, "within": within }));
                }
                let Some(cwd) = cwd.clone() else {
                    return Err((code::PARAMS, "cwd is not a directory".into()));
                };
                take_in(&mut core, &q, born, cwd)
            }
            (None, _) => return Ok(json!({ "terminal": null })),
        };
        let t = core.terms.get_mut(&id).unwrap();
        if let Some(log) = &q.log {
            t.agent_log = Some(PathBuf::from(log));
        }
        let log_len = t
            .agent_log
            .as_ref()
            .and_then(|l| l.metadata().ok())
            .map_or(0, |m| m.len());
        // A conversation can go on in another process.
        t.life = Life::Running { pid: q.pid };
        let o = t.outside.as_mut().unwrap();
        if o.pid != q.pid {
            o.replaced = is_replaced(&q);
        }
        (o.pid, o.born, o.ran_ms) = (q.pid, born, now);
        if let Some(cwd) = cwd {
            o.cwd = cwd;
        }
        let mut news = json!({});
        match q.event.as_str() {
            // A window just opened, or cleared for something else. In the middle of a turn
            // it only made room in its memory.
            "start" => {
                if core.terms[&id].open_turn.is_none() {
                    say(&mut core, id, State::Idle, None, None);
                }
            }
            "prompt" => news = prompted(&mut core, id, &q),
            // It said nothing of that prompt here, so there is no turn to take back.
            "answered" => {
                if root_state(&core.terms[&id]).is_none() {
                    say(&mut core, id, State::Idle, None, None);
                }
            }
            "blocked" | "working" => {
                let state = State::parse(&q.event).unwrap();
                if carries_on(&mut core, id, &q) {
                    let kind = q.kind.as_deref().and_then(Kind::parse);
                    say(&mut core, id, state, kind, q.text.as_deref());
                }
            }
            "done" | "idle" | "error" => {
                let state = State::parse(&q.event).unwrap();
                if carries_on(&mut core, id, &q) {
                    let t = &core.terms[&id];
                    let busy = matches!(
                        t.agent_log
                            .as_deref()
                            .and_then(|l| agentlog::doing(l, q.pid)),
                        Some((Doing::Working, _))
                    );
                    // Busy still: another hook may yet have it carry on. `look` ends
                    // the turn as soon as the agent is idle.
                    if state == State::Done && busy {
                        core.terms
                            .get_mut(&id)
                            .unwrap()
                            .outside
                            .as_mut()
                            .unwrap()
                            .ending = Some(Ending {
                            state,
                            said: q.text.clone(),
                            since_ms: now,
                        });
                    } else {
                        end_turn(&mut core, id, state, q.text.as_deref());
                    }
                }
            }
            _ => ended(&mut core, shared, id),
        }
        let Some(t) = core.terms.get_mut(&id) else {
            // It ended, with no turns to keep.
            return Ok(json!({ "terminal": format!("t{id}"), "turn": null }));
        };
        if let Some(o) = t.outside.as_mut() {
            o.heard_ms = now;
            o.log_len = log_len;
        }
        let answer = answer_of(t, &news);
        // The end of a turn is waited for too, when no one else would: an agent that
        // keeps no file of what it does may be gone a moment later, and what comes after
        // it isn't its doing.
        let waits = match q.event.as_str() {
            "prompt" => true,
            "done" | "idle" | "error" => {
                t.outside.as_ref().is_some_and(|o| o.ending.is_none())
                    && t.open_turn.is_none()
                    && !t.turns.is_empty()
            }
            _ => false,
        };
        (
            id,
            answer,
            waits.then_some(t.turns.len()).filter(|n| *n > 0),
        )
    };
    let Some(n) = turn else {
        return Ok(answer);
    };
    let until = Instant::now() + SNAPSHOT_WAIT;
    loop {
        {
            let core = lock(shared);
            let turn = core.terms.get(&id).and_then(|t| t.turns.get(n - 1));
            let taken = turn.is_some_and(|x| match q.event.as_str() {
                "prompt" => x.base.is_some(),
                _ => x.head.is_some(),
            });
            let why = turn.and_then(|x| x.error.clone());
            if taken || why.is_some() || turn.is_none() || Instant::now() >= until {
                answer["recorded"] = json!(taken);
                if let Some(why) = why {
                    answer["error"] = json!(why);
                }
                return Ok(answer);
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// What an agent hears back: its terminal, its latest turn, and with a prompt its news.
fn answer_of(t: &Term, news: &Value) -> Value {
    let mut answer = json!({
        "terminal": t.label(),
        "name": t.name,
        "turn": t.turns.last().map(|x| x.n),
    });
    for (k, v) in news.as_object().into_iter().flatten() {
        answer[k.as_str()] = v.clone();
    }
    answer
}

/// The processes above this one, the nearest first.
fn above(pid: u32) -> impl Iterator<Item = u32> {
    std::iter::successors(agentlog::parent(pid), |p| agentlog::parent(*p))
        .take_while(|p| *p > 1)
        .take(64)
}

/// Whether another agent in the terminal led by `leader` started this process. What only
/// launched it (`node …/codex.js`) is the same agent.
fn under_an_agent(pid: u32, leader: u32) -> bool {
    let within: Vec<u32> = match pid == leader {
        true => Vec::new(),
        false => above(pid).collect(),
    };
    let last = within.iter().position(|p| *p == leader);
    let name = |p: u32| {
        let argv = agentlog::proc_argv(p)?;
        program_name(&argv).map(str::to_string)
    };
    let own = name(pid);
    within[..last.map_or(0, |i| i + 1)]
        .iter()
        .map(|p| name(*p))
        .skip_while(|n| own.is_some() && *n == own)
        .any(|n| n.is_some_and(|n| AGENTS.contains(&n.as_str())))
}

/// The terminal of Odnu's that a conversation is in, where the process that runs its hooks
/// can't tell: the one whose turns come from its log, or for a prompt, the one it was just
/// given in. That terminal keeps its log from then on.
fn typed_here(core: &mut Core, q: &EventParams) -> Option<u64> {
    let log = q.log.as_deref().map(PathBuf::from);
    let asked = matches!(q.event.as_str(), "prompt" | "answered");
    let prompt = q.text.as_deref().unwrap_or("").trim();
    let now = now_ms();
    let mut given = None;
    for t in core.terms.values_mut() {
        let Some(leader) = t.pid().filter(|_| t.outside.is_none()) else {
            continue;
        };
        let same_log = log.is_some() && t.agent_log == log;
        let just = now.saturating_sub(t.given_ms()) < JUST_GIVEN_MS;
        if !same_log && !(asked && just && given.is_none()) {
            continue;
        }
        let codex = agentlog::codex_in(leader);
        if same_log && !codex.is_empty() {
            given = Some(t.id);
            break;
        }
        if asked && given.is_none() && t.was_given(&codex, prompt, q.cwd.as_deref()) {
            given = Some(t.id);
        }
    }
    let t = core.terms.get_mut(&given?).unwrap();
    if asked {
        t.told_ms = now;
    }
    if log.is_some() {
        t.agent_log = log;
    }
    given
}

/// The terminal whose agent started this process, if one did. What a process with many
/// windows runs is told which conversation it is for.
fn runs_within(core: &Core, pid: u32) -> Option<String> {
    let told = || agentlog::proc_environ(pid)?.remove("CODEX_SESSION_ID");
    above(pid).find_map(|p| {
        let named = agentlog::serves_many(p).then(told).flatten();
        let its = |t: &&Term| t.pid().is_some() && t.conversation() == named;
        let t = match named {
            Some(_) => core.terms.values().find(its)?,
            None => core.terms.values().find(|t| t.pid() == Some(p))?,
        };
        (t.outside.is_some() || t.runs_agent()).then(|| t.label())
    })
}

/// Whether an event is from the background process that Codex replaces when it updates.
fn is_replaced(q: &EventParams) -> bool {
    let log = q.log.as_deref().map(Path::new);
    log.and_then(agentlog::codex_daemon) == Some(q.pid)
}

/// The terminal a conversation had before, when the agent was in another process.
fn had_before(core: &Core, q: &EventParams) -> Option<u64> {
    let log = q.log.as_deref().map(Path::new)?;
    let its = |t: &&Term| {
        let last = t.turns.last();
        t.restored && last.is_some_and(|x| x.log.as_deref() == Some(log))
    };
    core.terms.values().filter(its).map(|t| t.id).next_back()
}

/// A terminal for an agent Odnu hears of for the first time: the one its conversation
/// had before, if the agent took it up again in another process, or else a new one.
fn take_in(core: &mut Core, q: &EventParams, born: u64, cwd: PathBuf) -> u64 {
    let base = base_name(None, &[q.name.clone().unwrap_or_else(|| q.app.clone())]);
    let before = had_before(core, q);
    let outside = Outside {
        app: q.app.clone(),
        conversation: q.conversation.clone(),
        replaced: is_replaced(q),
        pid: q.pid,
        born,
        cwd: cwd.clone(),
        ..Outside::default()
    };
    let new = before.is_none();
    let id = before.unwrap_or(core.next_id);
    let name = core.unique_name_except(&base, Some(id));
    if new {
        core.next_id += 1;
        let spec = Spec {
            argv: vec![base.clone()],
            cwd: cwd.clone(),
            env: Vec::new(),
        };
        let t = Term::new(
            id,
            name.clone(),
            spec,
            BTreeMap::new(),
            None,
            Restart::Never,
            (24, 80),
            true,
        );
        core.terms.insert(id, t);
    }
    let started_ms = core.started_ms;
    let t = core.terms.get_mut(&id).unwrap();
    t.name = name;
    t.auto_base = base;
    t.named = false;
    t.restored = false;
    t.stop_requested = false;
    t.outside = Some(outside);
    t.project = Some(project_for(&cwd));
    t.project_dir = cwd;
    t.generation += 1;
    t.life = Life::Running { pid: q.pid };
    t.started = Instant::now();
    t.started_ms = now_ms();
    t.status = Table::default();
    if t.session.is_none() {
        t.session = Some(session_key(t, started_ms));
    }
    let hello = format!(
        "\x1b[2m{} runs in a window of its own: type to it there.\r\nOdnu records its turns. What it was asked and what it said last show here.\x1b[0m\r\n",
        t.name
    );
    core.show(id, &hello);
    core.emit(id, "created", vec![]);
    core.save_layout();
    id
}

/// A prompt: a turn starts, unless it came with the id of the turn the agent is in, as
/// a message sent while it works does. Returns what was undone and redone since the
/// agent was last told.
fn prompted(core: &mut Core, id: u64, q: &EventParams) -> Value {
    let t = core.terms.get_mut(&id).unwrap();
    if !q.own {
        t.last_input_ms = now_ms();
        core.phone.someone_types();
    }
    let t = core.terms.get_mut(&id).unwrap();
    let text = q.text.as_deref().unwrap_or("").trim();
    let asked = format!("\r\n\x1b[1m> {}\x1b[0m\r\n", shown(text));
    let same = q.turn.is_some() && t.outside.as_ref().is_some_and(|o| o.turn == q.turn);
    if t.open_turn.is_some() && !same {
        // The last one's end is only heard of now.
        let ending = t.outside.as_mut().unwrap().ending.take();
        let (state, said) = ending.map_or((State::Idle, None), |e| (e.state, e.said));
        end_turn(core, id, state, said.as_deref());
    }
    let t = core.terms.get_mut(&id).unwrap();
    let o = t.outside.as_mut().unwrap();
    o.ending = None;
    o.turn = q.turn.clone();
    let news = t.news();
    if t.open_turn.is_none() {
        t.pending_input = visible::printed(text.as_bytes())
            .chars()
            .take(INPUT_MAX)
            .collect();
    }
    core.show(id, &asked);
    // A turn starts as the agent goes from idle to working.
    let t = core.terms.get_mut(&id).unwrap();
    if t.open_turn.is_none() {
        t.status.remove_subtree("");
    }
    say(core, id, State::Working, None, None);
    // A server that crashes in this turn leaves the next one what it needs to go on.
    core.save_layout();
    news
}

/// Whether the agent is in a turn. One that says it still works, asks or has finished
/// after its turn was over took the turn up again: a hook of its own had it carry on.
fn carries_on(core: &mut Core, id: u64, q: &EventParams) -> bool {
    let t = core.terms.get_mut(&id).unwrap();
    if t.open_turn.is_some() {
        return true;
    }
    let same = q.turn.is_some() && t.outside.as_ref().is_some_and(|o| o.turn == q.turn);
    let taken_up = same
        && t.turns.last().is_some_and(|x| {
            x.auto_kept || matches!(x.review, Review::Open | Review::Unreviewed | Review::Empty)
        });
    if taken_up {
        t.take_up(t.turns.len() - 1);
        core.emit(id, "updated", vec!["turns"]);
    }
    taken_up
}

/// The agent's turn is over: its last words show, and go with its status.
fn end_turn(core: &mut Core, id: u64, state: State, said: Option<&str>) {
    if let Some(o) = core.terms.get_mut(&id).and_then(|t| t.outside.as_mut()) {
        o.ending = None;
    }
    let said = said.map(str::trim).filter(|s| !s.is_empty());
    let words = match (said, state) {
        (Some(s), _) => format!("\r\n{}\r\n", shown(s)),
        (None, State::Idle) => "\r\n\x1b[2minterrupted\x1b[0m\r\n".into(),
        _ => String::new(),
    };
    core.show(id, &words);
    say(core, id, state, None, said);
}

/// The agent's status, as it would report it from a terminal of Odnu's (OSC 7501):
/// turns start and end with it.
fn say(core: &mut Core, id: u64, state: State, kind: Option<Kind>, msg: Option<&str>) {
    let now = now_ms();
    if state == State::Blocked {
        let asks = msg.map(shown).unwrap_or_else(|| "it waits for you".into());
        core.show(id, &format!("\r\n\x1b[33m? {asks}\x1b[0m\r\n"));
    }
    let Some(t) = core.terms.get_mut(&id) else {
        return;
    };
    let app = t.outside.as_ref().map(|o| o.app.clone());
    let record = Record {
        state,
        kind: kind.filter(|_| state == State::Blocked),
        progress: None,
        app,
        title: None,
        msg: msg.map(one_line).filter(|m| !m.is_empty()),
    };
    let before = root_state(t);
    t.status.apply(
        status::Report::Set {
            id: String::new(),
            record,
        },
        now,
    );
    let mut changes = vec!["status"];
    if turn_hook(t, &core.jobs, id, before, false, true) {
        changes.push("turns");
    }
    core.emit(id, "updated", changes);
}

/// The agent's process is gone, or says it goes: a turn it was in ends with it. The
/// turns it made stay, as an earlier run's do; with none, nothing of it does.
fn ended(core: &mut Core, shared: &Shared, id: u64) {
    let Some(t) = core.terms.get_mut(&id) else {
        return;
    };
    if let Some(e) = t.outside.as_mut().and_then(|o| o.ending.take()) {
        end_turn(core, id, e.state, e.said.as_deref());
    }
    let epoch = core.terms[&id].generation;
    core.on_exit(shared, id, epoch, Some(0), None);
    let t = core.terms.get_mut(&id).unwrap();
    t.outside = None;
    t.restored = true;
    t.life = Life::Stopped;
    t.status = Table::default();
    t.seen_ms = now_ms();
    let none = t.turns.is_empty();
    // To whoever follows the terminals it is gone, as an earlier run's never show there.
    core.emit(id, "removed", vec![]);
    if none {
        core.terms.remove(&id);
    }
    core.save_layout();
}

/// What the agents in windows of their own do, by their processes and their own files,
/// where their hooks said nothing.
pub(super) fn look(core: &mut Core, shared: &Shared, now: u64) {
    let agents: Vec<(u64, Outside)> = core
        .terms
        .values()
        .filter(|t| matches!(t.life, Life::Running { .. }))
        .filter_map(|t| Some((t.id, t.outside.clone()?)))
        .collect();
    for (id, o) in agents {
        if !goes_on(core, id, now) {
            ended(core, shared, id);
            continue;
        }
        if o.conversation.is_some() && by_its_log(core, id, now) {
            continue;
        }
        let t = &core.terms[&id];
        if t.open_turn.is_none() {
            continue;
        }
        let blocked = root_state(t) == Some(State::Blocked);
        let log = t.agent_log.clone().unwrap_or_default();
        let new = |at: u64| at > o.heard_ms;
        let since = o.ending.as_ref().map_or(now, |e| e.since_ms);
        match (agentlog::doing(&log, o.pid), o.ending) {
            // It said its turn is over, and so it is.
            (Some((Doing::Idle, _)) | None, Some(e)) => {
                end_turn(core, id, e.state, e.said.as_deref());
            }
            (Some((Doing::Working, _)), Some(e)) => {
                if agentlog::went_on(&log, o.log_len, e.since_ms) {
                    let o = core.terms.get_mut(&id).unwrap().outside.as_mut();
                    o.unwrap().ending = None;
                } else if now.saturating_sub(since) >= ENDING_MS {
                    end_turn(core, id, e.state, e.said.as_deref());
                }
            }
            (Some((Doing::Idle, at)), None) => {
                if new(at) && now.saturating_sub(at) >= UNSAID_MS {
                    end_turn(core, id, State::Idle, None);
                }
            }
            // Answered; or its hook told of it late, after it was.
            (Some((Doing::Working, at)), None) => {
                if blocked && (new(at) || now.saturating_sub(o.heard_ms) >= ASKING_MS) {
                    say(core, id, State::Working, None, None);
                }
            }
            (Some((Doing::Waiting(kind), at)), _) => {
                if !blocked && new(at) {
                    say(core, id, State::Blocked, kind, None);
                }
            }
            (None, None) => {
                let asks = t.status.root().and_then(|e| e.record.msg.as_deref());
                if blocked
                    && (agentlog::went_on(&log, o.log_len, o.heard_ms)
                        || asks.is_some_and(|asks| agentlog::allowed(o.pid, asks)))
                {
                    say(core, id, State::Working, None, None);
                }
            }
        }
    }
}

/// Whether an agent runs, or goes on though its process is gone: Codex replaces its
/// background process as it updates, and the new one opens the conversations again whose
/// windows are still there.
fn goes_on(core: &mut Core, id: u64, now: u64) -> bool {
    let t = core.terms.get_mut(&id).unwrap();
    let o = t.outside.as_mut().unwrap();
    if o.runs() {
        o.ran_ms = now;
        return true;
    }
    if !o.replaced {
        return false;
    }
    let log = t.agent_log.as_deref();
    let open = log.filter(|log| agentlog::codex_has_open(log));
    let next = open.and_then(agentlog::codex_daemon);
    if let Some((pid, born)) = next.and_then(|pid| Some((pid, agentlog::born(pid)?))) {
        (o.pid, o.born, o.ran_ms) = (pid, born, now);
        t.life = Life::Running { pid };
        core.save_layout();
        return true;
    }
    now.saturating_sub(o.ran_ms) < REPLACED_MS
}

/// What Codex's log says of its turns that no hook does: an error ended one, or Codex went
/// on by itself. Whether it said something new.
fn by_its_log(core: &mut Core, id: u64, now: u64) -> bool {
    let t = core.terms.get_mut(&id).unwrap();
    let open = t.open_turn.is_some();
    let o = t.outside.as_mut().unwrap();
    let log = t.agent_log.clone().unwrap_or_default();
    let len = log.metadata().map_or(0, |m| m.len());
    if len == o.looked_len {
        return false;
    }
    let Some(last) = agentlog::codex_latest(&log).filter(|x| x.at_ms > o.heard_ms) else {
        o.looked_len = len;
        return false;
    };
    let same = last.turn.is_some() && last.turn == o.turn;
    if same && open && matches!(last.stands, Stands::Over(..)) {
        // Its hook may be on its way.
        if now.saturating_sub(last.at_ms) < UNSAID_MS {
            return false;
        }
    }
    o.looked_len = len;
    match last.stands {
        Stands::Over(state, said) if same && open => {
            end_turn(core, id, state, said.as_deref());
            true
        }
        // What was cut short goes on, as another turn of Codex's.
        Stands::Began(Some(_)) if !same && open => {
            o.turn = last.turn;
            true
        }
        Stands::Began(Some(why)) if !same => {
            let own = EventParams {
                text: Some(why.into()),
                turn: last.turn,
                own: true,
                ..EventParams::default()
            };
            (o.heard_ms, o.log_len) = (now, len);
            prompted(core, id, &own);
            true
        }
        _ => false,
    }
}

impl Core {
    /// Put text of Odnu's own on a terminal's screen, for whoever looks at it.
    fn show(&mut self, id: u64, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(t) = self.terms.get_mut(&id) {
            t.emu.feed(text.as_bytes());
            let _ = t.output.send(Out::Data(Arc::from(t.emu.fed())));
            t.last_output_ms = now_ms();
        }
    }
}

impl Term {
    /// Whether it is the conversation that an event is from, in a window of its own.
    fn has_conversation(&self, q: &EventParams) -> bool {
        let o = self.outside.as_ref();
        o.is_some_and(|o| {
            o.conversation.is_some() && o.conversation == q.conversation && o.app == q.app
        })
    }

    /// When the agent here was last given something: typed, or with the command it was
    /// started with.
    fn given_ms(&self) -> u64 {
        let opened = self.open_turn.map_or(0, |i| self.turns[i].started_ms);
        self.last_input_ms.max(self.started_ms).max(opened)
    }

    /// Whether a prompt that Codex's hooks came with is the one that was just given to the
    /// Codex here. Each is one conversation's only.
    fn was_given(&mut self, codex: &[Vec<String>], prompt: &str, cwd: Option<&str>) -> bool {
        if codex.is_empty() || prompt.is_empty() || self.told_ms >= self.given_ms() {
            return false;
        }
        let typed = match self.open_turn {
            Some(i) => self.turns[i].input.clone(),
            None => clean_input(&self.pending_input),
        };
        // `codex "Fix it"` has its first prompt from its command.
        let mut arguments = codex.iter().flatten();
        if agentlog::same_prompt(&typed, prompt) || arguments.any(|a| a.trim() == prompt) {
            return true;
        }
        // One completed with Tab, picked from the ones before, or a command of Codex's that
        // stands for a longer text (`/init`).
        let words_unknown = typed.is_empty() || typed.starts_with('/');
        let same_folder = cwd.is_some_and(|d| self.work_dir() == Path::new(d));
        self.shows(prompt) || self.open_turn.is_some() && words_unknown && same_folder
    }

    /// The words of the prompt it was just given, where they weren't typed here: they came
    /// with the command it was started with, or from the ones before. Whether they go with
    /// a turn that is open.
    fn says_prompt(&mut self, prompt: &str) -> bool {
        let words = || -> String {
            let printed = visible::printed(prompt.trim().as_bytes());
            printed.chars().take(INPUT_MAX).collect()
        };
        match self.open_turn {
            Some(i) if self.turns[i].input.is_empty() => {
                self.turns[i].input = words();
                true
            }
            None if clean_input(&self.pending_input).is_empty() => {
                self.pending_input = words();
                false
            }
            _ => false,
        }
    }

    /// Whether the start of this text is on its screen, however it is wrapped there.
    fn shows(&mut self, text: &str) -> bool {
        let packed = |s: &str| s.split_whitespace().collect::<String>();
        let start: String = packed(text).chars().take(40).collect();
        !start.is_empty() && packed(&self.emu.text(0)).contains(&start)
    }

    /// A hook answered this prompt itself, so the agent never got it: the turn that just
    /// opened with it is none, and neither is one that opens with it a moment later. A
    /// turn that has been open longer is another, which the prompt came in the middle of.
    fn never_got(&mut self, prompt: &str, now: u64) -> bool {
        let last = self.turns.len().checked_sub(1);
        let young = self.open_turn.is_some()
            && self.open_turn == last
            && now.saturating_sub(self.turns[last.unwrap()].started_ms) < JUST_OPENED_MS;
        if young {
            self.turns.pop();
            self.open_turn = None;
        } else if self.open_turn.is_none() {
            self.hooked = Some((now, prompt.to_string()));
        }
        young
    }

    /// Whether the turn that is about to open is a prompt that a hook just answered: the
    /// agent's status came a moment after its hook.
    pub(super) fn was_hooked(&mut self, now: u64) -> bool {
        let Some((at, prompt)) = self.hooked.take() else {
            return false;
        };
        let it = now.saturating_sub(at) < JUST_OPENED_MS
            && agentlog::same_prompt(&clean_input(&self.pending_input), &prompt);
        if it {
            self.pending_input.clear();
        }
        it
    }

    /// The turns undone and redone since its agent was last told, which it is now.
    fn news(&mut self) -> Value {
        let undone: BTreeSet<u64> = self
            .turns
            .iter()
            .filter(|x| x.review == Review::Undone)
            .map(|x| x.started_ms)
            .collect();
        let of = |turns: &[Turn], which: Vec<&u64>| -> Vec<Value> {
            turns
                .iter()
                .filter(|x| which.contains(&&x.started_ms))
                .map(|x| {
                    json!({
                        "turn": x.n,
                        "input": proto::first_line(&x.input, proto::BRIEF_MAX),
                        "files": x.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
                    })
                })
                .collect()
        };
        let news = json!({
            "undone": of(&self.turns, undone.difference(&self.told).collect()),
            "redone": of(&self.turns, self.told.difference(&undone).collect()),
        });
        self.told = undone;
        news
    }
}

/// Text to put on a screen, no more than [`SHOWN_MAX`] of it: the escape codes in it do
/// nothing there, and its hidden characters show.
fn shown(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in visible::printed(text.as_bytes()).chars().enumerate() {
        if i == SHOWN_MAX {
            out.push('…');
            break;
        }
        match c {
            '\n' => out.push_str("\r\n"),
            '\t' => out.push_str("    "),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Text on one line, as a status carries it: at most [`MSG_MAX`] characters.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().filter(|c| !c.is_control()));
        if out.chars().count() > MSG_MAX {
            out = out.chars().take(MSG_MAX).collect();
            out.push('…');
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_agent_said_shows_and_does_nothing_to_the_screen() {
        let text = "two\nlines\tand \u{1b}[2Jno escape\r";
        let s = shown(text);
        assert_eq!(s, "two\r\nlines    and no escape");
        let long = shown(&"a".repeat(SHOWN_MAX + 5));
        assert_eq!(long.chars().count(), SHOWN_MAX + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_prompt_the_agent_never_got_is_no_turn_and_a_turn_under_way_stays() {
        let spec = Spec {
            argv: vec!["claude".into()],
            cwd: PathBuf::from("/"),
            env: Vec::new(),
        };
        let labels = BTreeMap::new();
        let mut t = Term::new(
            1,
            "claude".into(),
            spec,
            labels,
            None,
            Restart::Never,
            (24, 80),
            true,
        );
        assert!(!t.never_got("Fix it", 10_000), "no turn at all");
        t.turns.push(Turn::new(1, 1_000, "Fix it".into(), None));
        t.open_turn = Some(0);
        let later = 1_000 + JUST_OPENED_MS;
        assert!(!t.never_got("Fix it", later), "at work for a while");
        assert_eq!((t.turns.len(), t.open_turn), (1, Some(0)));
        assert!(t.never_got("Fix it", later - 1));
        assert_eq!((t.turns.len(), t.open_turn), (0, None));
    }

    #[test]
    fn its_last_words_go_with_its_status_on_one_line() {
        assert_eq!(one_line("  Done.\n\n- a\n- b\u{7} "), "Done. - a - b");
        let long = one_line(&"word ".repeat(MSG_MAX));
        assert_eq!(long.chars().count(), MSG_MAX + 1);
        assert!(!status::has_control(&long) && long.len() <= status::MAX_MSG_DECODED);
    }
}
