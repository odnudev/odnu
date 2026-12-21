//! OSC 7501, the Program Status Protocol, revision 0.4, implemented to the letter.
//! termstate's conformance cases, in tests/osc7501, check it.
//!
//! Spec: <https://www.superlogical.com/rex/docs/build/program-status>
//!
//! A program reports `ESC ] 7501 ; key=value:key=value ST`. Records are kept per
//! id exactly as reported. Nothing here infers status from screen text; the
//! inferred `activity` fallback lives elsewhere and is never mixed into records.

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Whole sequence, OSC through ST.
pub const MAX_SEQUENCE: usize = 4096;
pub const MAX_KEY: usize = 16;
pub const MAX_MSG_ENCODED: usize = 2732;
pub const MAX_MSG_DECODED: usize = 2048;
pub const MAX_TITLE_ENCODED: usize = 256;
pub const MAX_TITLE_DECODED: usize = 192;
pub const MAX_APP: usize = 32;
pub const MAX_ID: usize = 128;
pub const MAX_SEGMENT: usize = 32;
pub const MAX_DEPTH: usize = 8;
pub const MAX_RECORDS: usize = 256;

/// The reply to `ESC ] 7501 ; ? ST`. The lists are the spec's fixed defaults.
pub const QUERY_REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

impl State {
    pub fn parse(word: &str) -> Option<State> {
        Some(match word {
            "idle" => State::Idle,
            "working" => State::Working,
            "done" => State::Done,
            "blocked" => State::Blocked,
            "error" => State::Error,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Working => "working",
            State::Done => "done",
            State::Blocked => "blocked",
            State::Error => "error",
        }
    }

    /// Display urgency: blocked > error > done > working > idle.
    pub fn urgency(self) -> u8 {
        match self {
            State::Blocked => 5,
            State::Error => 4,
            State::Done => 3,
            State::Working => 2,
            State::Idle => 1,
        }
    }

    /// Dropped on process exit or a new shell prompt (spec §3).
    fn transient(self) -> bool {
        matches!(self, State::Working | State::Blocked | State::Idle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Permission,
    Question,
    Auth,
}

impl Kind {
    pub fn parse(word: &str) -> Option<Kind> {
        Some(match word {
            "permission" => Kind::Permission,
            "question" => Kind::Question,
            "auth" => Kind::Auth,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Permission => "permission",
            Kind::Question => "question",
            Kind::Auth => "auth",
        }
    }
}

/// One record: exactly the keys from the last report that used its id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

impl Record {
    pub fn new(state: State) -> Record {
        Record {
            state,
            kind: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// Replace the record at `id` ("" is the root).
    Set { id: String, record: Record },
    /// Remove `id` and everything beneath it; "" removes every record.
    Clear { id: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Query,
    Report(Report),
    /// Discarded in full, with the rule that discarded it.
    Ignored(&'static str),
}

fn is_value_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b)
}

fn is_segment_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_.+-".contains(&b)
}

/// `id := segment ("/" segment)*`, `segment := [A-Za-z0-9_.+-]{1,32}`, ≤128 bytes, ≤8 deep.
pub fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_ID {
        return false;
    }
    let mut depth = 0;
    for seg in id.split('/') {
        depth += 1;
        if seg.is_empty() || seg.len() > MAX_SEGMENT || !seg.bytes().all(is_segment_byte) {
            return false;
        }
    }
    depth <= MAX_DEPTH
}

/// `app := [A-Za-z0-9_.+-]{1,32}`
pub fn valid_app(app: &str) -> bool {
    !app.is_empty() && app.len() <= MAX_APP && app.bytes().all(is_segment_byte)
}

/// C0, DEL and C1 controls are refused in decoded text (spec §1, §6).
pub fn has_control(text: &str) -> bool {
    text.chars().any(|c| {
        let u = c as u32;
        u <= 0x1f || u == 0x7f || (0x80..=0x9f).contains(&u)
    })
}

fn decode_text(
    encoded: &str,
    max_encoded: usize,
    max_decoded: usize,
) -> Result<String, &'static str> {
    if encoded.len() > max_encoded {
        return Err("encoded text over limit");
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let bytes = engine
        .decode(encoded)
        .map_err(|_| "base64 failed to decode")?;
    if bytes.len() > max_decoded {
        return Err("decoded text over limit");
    }
    let text = String::from_utf8(bytes).map_err(|_| "decoded text is not UTF-8")?;
    if has_control(&text) {
        return Err("decoded text contains a control character");
    }
    Ok(text)
}

/// Parse the body of an OSC 7501 (everything after `7501;`, before ST).
/// `sequence_len` is the length of the whole sequence, OSC through ST.
pub fn parse(body: &[u8], sequence_len: usize) -> Parsed {
    if sequence_len > MAX_SEQUENCE {
        return Parsed::Ignored("sequence over 4096 bytes");
    }
    let Ok(body) = std::str::from_utf8(body) else {
        return Parsed::Ignored("body is not ASCII");
    };
    if body.trim() == "?" {
        return Parsed::Query;
    }
    // Repeated keys take the last value; unknown keys are kept here and ignored below.
    // Every pair is checked before anything is applied (spec §7): a limit, or the id
    // grammar, discards the report even where a later repeat or a byte outside the
    // value set would leave that value unused.
    let mut pairs: BTreeMap<&str, &str> = BTreeMap::new();
    for pair in body.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue; // malformed: no '='
        };
        let (key, value) = (key.trim(), value.trim());
        if key.is_empty() {
            continue;
        }
        if key.len() > MAX_KEY {
            return Parsed::Ignored("key over 16 bytes");
        }
        if !key.bytes().all(|b| b.is_ascii_lowercase()) {
            continue; // malformed pair, skipped; the rest is still processed
        }
        match key {
            // Skipping a bad id would address the root, letting a malformed id
            // overwrite it, which the spec forbids.
            "id" if !valid_id(value) => return Parsed::Ignored("invalid id"),
            "app" if value.len() > MAX_APP => return Parsed::Ignored("app over 32 bytes"),
            "title" if value.len() > MAX_TITLE_ENCODED => {
                return Parsed::Ignored("encoded text over limit");
            }
            "msg" if value.len() > MAX_MSG_ENCODED => {
                return Parsed::Ignored("encoded text over limit");
            }
            _ => {}
        }
        if !value.bytes().all(is_value_byte) {
            continue; // malformed pair, skipped; the rest is still processed
        }
        pairs.insert(key, value);
    }

    let id = pairs.get("id").map(|id| id.to_string()).unwrap_or_default();
    let app = match pairs.get("app") {
        Some(a) if valid_app(a) => Some(a.to_string()),
        _ => None, // absent, empty or out of set: treated as absent
    };
    // An empty text is the same as none.
    let msg = match pairs.get("msg") {
        None | Some(&"") => None,
        Some(m) => match decode_text(m, MAX_MSG_ENCODED, MAX_MSG_DECODED) {
            Ok(t) => Some(t),
            Err(why) => return Parsed::Ignored(why),
        },
    };
    let title = match pairs.get("title") {
        None | Some(&"") => None,
        Some(t) => match decode_text(t, MAX_TITLE_ENCODED, MAX_TITLE_DECODED) {
            Ok(t) => Some(t),
            Err(why) => return Parsed::Ignored(why),
        },
    };
    let state = match pairs.get("state") {
        None => return Parsed::Ignored("missing state"),
        Some(&"clear") => return Parsed::Report(Report::Clear { id }),
        Some(word) => match State::parse(word) {
            Some(s) => s,
            None => return Parsed::Ignored("unrecognized state"),
        },
    };
    let kind = match state {
        State::Blocked => pairs.get("kind").and_then(|k| Kind::parse(k)),
        _ => None,
    };
    let progress = match state {
        State::Working | State::Blocked => pairs
            .get("progress")
            .and_then(|p| {
                if p.bytes().all(|b| b.is_ascii_digit()) {
                    p.parse::<u8>().ok()
                } else {
                    None
                }
            })
            .filter(|p| *p <= 100),
        _ => None,
    };
    Parsed::Report(Report::Set {
        id,
        record: Record {
            state,
            kind,
            progress,
            app,
            title,
            msg,
        },
    })
}

/// Encode a report, for programs and tests. Text is base64; empty fields are left out.
pub fn encode(id: &str, record: &Record) -> Vec<u8> {
    let mut fields = vec![format!("state={}", record.state.as_str())];
    if !id.is_empty() {
        fields.push(format!("id={id}"));
    }
    if let Some(kind) = record.kind {
        fields.push(format!(
            "kind={}",
            serde_json::to_value(kind).unwrap().as_str().unwrap()
        ));
    }
    if let Some(p) = record.progress {
        fields.push(format!("progress={p}"));
    }
    if let Some(app) = &record.app {
        fields.push(format!("app={app}"));
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    if let Some(title) = &record.title {
        fields.push(format!("title={}", b64.encode(title)));
    }
    if let Some(msg) = &record.msg {
        fields.push(format!("msg={}", b64.encode(msg)));
    }
    format!("\x1b]7501;{}\x1b\\", fields.join(":")).into_bytes()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub record: Record,
    /// Server clock when the record was last written.
    pub at_ms: u64,
    lru: u64,
}

/// The records of one terminal, plus the turn counter waiters use.
#[derive(Clone, Debug, Default)]
pub struct Table {
    records: BTreeMap<String, Entry>,
    lru: u64,
    /// Whether the program ever sent a report.
    pub reported: bool,
    /// Goes up each time the root record leaves `working`, for any reason.
    pub turn: u64,
}

/// A table's records, as one server leaves them for the next.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    /// Each record's id, the record, and when it was written.
    pub records: Vec<(String, Record, u64)>,
    pub reported: bool,
    pub turn: u64,
}

impl Table {
    pub fn save(&self) -> Saved {
        let mut entries: Vec<(&String, &Entry)> = self.records.iter().collect();
        entries.sort_by_key(|(_, e)| e.lru);
        Saved {
            records: entries
                .into_iter()
                .map(|(id, e)| (id.clone(), e.record.clone(), e.at_ms))
                .collect(),
            reported: self.reported,
            turn: self.turn,
        }
    }

    pub fn restored(saved: Saved) -> Table {
        let mut t = Table {
            reported: saved.reported,
            turn: saved.turn,
            ..Table::default()
        };
        for (id, record, at_ms) in saved.records {
            t.lru += 1;
            t.records.insert(
                id,
                Entry {
                    record,
                    at_ms,
                    lru: t.lru,
                },
            );
        }
        t
    }

    fn root_working(&self) -> bool {
        self.records
            .get("")
            .is_some_and(|e| e.record.state == State::Working)
    }

    fn end_turn(&mut self, was_working: bool) {
        if was_working && !self.root_working() {
            self.turn += 1;
        }
    }

    pub fn apply(&mut self, report: Report, now_ms: u64) {
        let was = self.root_working();
        self.reported = true;
        match report {
            Report::Clear { id } => self.remove_subtree(&id),
            Report::Set { id, record } => {
                if !self.records.contains_key(&id) && self.records.len() >= MAX_RECORDS {
                    // Evict the least recently updated record.
                    if let Some(oldest) = self
                        .records
                        .iter()
                        .min_by_key(|(_, e)| e.lru)
                        .map(|(k, _)| k.clone())
                    {
                        self.records.remove(&oldest);
                    }
                }
                self.lru += 1;
                self.records.insert(
                    id,
                    Entry {
                        record,
                        at_ms: now_ms,
                        lru: self.lru,
                    },
                );
            }
        }
        self.end_turn(was);
    }

    /// `id` and every record beneath it; "" clears everything.
    pub fn remove_subtree(&mut self, id: &str) {
        if id.is_empty() {
            self.records.clear();
            return;
        }
        let child = format!("{id}/");
        self.records
            .retain(|k, _| k != id && !k.starts_with(&child));
    }

    /// Process exit or a new shell prompt (OSC 133 A): working and blocked MUST
    /// be dropped, idle MAY be (we drop it), done and error MUST survive.
    pub fn on_exit_or_prompt(&mut self) -> bool {
        let was = self.root_working();
        let before = self.records.len();
        self.records.retain(|_, e| !e.record.state.transient());
        self.end_turn(was);
        self.records.len() != before
    }

    /// RIS removes all records; DECSTR does not.
    pub fn reset(&mut self) -> bool {
        let was = self.root_working();
        let had = !self.records.is_empty();
        self.records.clear();
        self.end_turn(was);
        had
    }

    pub fn root(&self) -> Option<&Entry> {
        self.records.get("")
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.records.iter()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// `app` is inherited from the nearest ancestor that has one (spec §2, §4).
    pub fn effective_app(&self, id: &str) -> Option<String> {
        let mut cur = id.to_string();
        loop {
            if let Some(app) = self.records.get(&cur).and_then(|e| e.record.app.clone()) {
                return Some(app);
            }
            if cur.is_empty() {
                return None;
            }
            cur = match cur.rfind('/') {
                Some(i) => cur[..i].to_string(),
                None => String::new(),
            };
        }
    }

    /// The most urgent record; ties go to the most recently updated.
    pub fn most_urgent(&self) -> Option<(&String, &Entry)> {
        self.records
            .iter()
            .max_by_key(|(_, e)| (e.record.state.urgency(), e.lru))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }

    fn report(body: &str) -> Parsed {
        parse(body.as_bytes(), body.len() + 9)
    }

    fn set(body: &str) -> (String, Record) {
        match report(body) {
            Parsed::Report(Report::Set { id, record }) => (id, record),
            other => panic!("expected a report, got {other:?}"),
        }
    }

    #[test]
    fn the_spec_example_parses() {
        let (id, r) = set(&format!(
            "state=blocked:kind=permission:app=terraform:msg={}",
            b64("Apply 3 changes?")
        ));
        assert_eq!(id, "");
        assert_eq!(r.state, State::Blocked);
        assert_eq!(r.kind, Some(Kind::Permission));
        assert_eq!(r.app.as_deref(), Some("terraform"));
        assert_eq!(r.msg.as_deref(), Some("Apply 3 changes?"));
    }

    #[test]
    fn query_is_recognized() {
        assert_eq!(report("?"), Parsed::Query);
        assert_eq!(report(" ? "), Parsed::Query);
    }

    #[test]
    fn whitespace_is_stripped_and_repeated_keys_take_the_last_value() {
        let (_, r) = set(" state = idle : state=working ");
        assert_eq!(r.state, State::Working);
    }

    #[test]
    fn malformed_pairs_are_skipped_not_fatal() {
        // no '=', empty key, uppercase key, byte outside the value set
        let (_, r) = set("garbage:=x:App=x:app=bad!value:state=done:app=cargo");
        assert_eq!(r.state, State::Done);
        assert_eq!(r.app.as_deref(), Some("cargo"));
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let (_, r) = set("state=idle:future=1:colour=red");
        assert_eq!(r, Record::new(State::Idle));
    }

    #[test]
    fn missing_or_unknown_state_ignores_the_report() {
        assert!(matches!(report("app=cargo"), Parsed::Ignored(_)));
        // A newer state must not degrade to idle on an older terminal.
        assert!(matches!(report("state=paused"), Parsed::Ignored(_)));
    }

    #[test]
    fn padding_is_optional() {
        let padded = b64("hi"); // "aGk="
        let (_, r) = set(&format!(
            "state=working:msg={}",
            padded.trim_end_matches('=')
        ));
        assert_eq!(r.msg.as_deref(), Some("hi"));
    }

    #[test]
    fn control_characters_discard_the_whole_report() {
        for text in [
            "line\nbreak",
            "tab\there",
            "bell\x07",
            "del\x7f",
            "c1\u{85}",
        ] {
            assert!(
                matches!(
                    report(&format!("state=done:msg={}", b64(text))),
                    Parsed::Ignored(_)
                ),
                "{text:?}"
            );
        }
        assert!(matches!(
            report(&format!("state=done:title={}", b64("a\rb"))),
            Parsed::Ignored(_)
        ));
    }

    #[test]
    fn bad_base64_discards_the_whole_report() {
        assert!(
            matches!(report("state=done:msg=!!!"), Parsed::Report(_)),
            "'!' is outside the value set, so the pair is skipped"
        );
        assert!(
            matches!(report("state=done:msg=a"), Parsed::Ignored(_)),
            "one base64 char cannot decode"
        );
    }

    #[test]
    fn limits_are_hard_caps() {
        let long_msg = b64(&"x".repeat(MAX_MSG_DECODED + 1));
        assert!(matches!(
            report(&format!("state=done:msg={long_msg}")),
            Parsed::Ignored(_)
        ));
        let ok_msg = b64(&"x".repeat(MAX_MSG_DECODED));
        assert!(matches!(
            report(&format!("state=done:msg={ok_msg}")),
            Parsed::Report(_)
        ));
        let long_title = b64(&"t".repeat(MAX_TITLE_DECODED + 1));
        assert!(matches!(
            report(&format!("state=done:title={long_title}")),
            Parsed::Ignored(_)
        ));
        assert!(matches!(
            report(&format!("state=idle:app={}", "a".repeat(33))),
            Parsed::Ignored(_)
        ));
        assert!(matches!(
            report(&format!("state=idle:{}=1", "k".repeat(17))),
            Parsed::Ignored(_)
        ));
        assert!(matches!(
            parse(b"state=idle", MAX_SEQUENCE + 1),
            Parsed::Ignored(_)
        ));
    }

    #[test]
    fn invalid_ids_ignore_the_report_instead_of_hitting_the_root() {
        for id in [
            "",
            "a//b",
            "a,b",
            "a=b",
            &"s".repeat(33),
            "1/2/3/4/5/6/7/8/9",
        ] {
            assert!(
                matches!(report(&format!("state=idle:id={id}")), Parsed::Ignored(_)),
                "{id:?}"
            );
        }
        let (id, _) = set("state=idle:id=build/test");
        assert_eq!(id, "build/test");
    }

    #[test]
    fn kind_and_progress_are_honored_only_where_the_spec_says() {
        let (_, r) = set("state=working:kind=permission:progress=40");
        assert_eq!((r.kind, r.progress), (None, Some(40)));
        let (_, r) = set("state=blocked:kind=sideways:progress=101");
        assert_eq!((r.kind, r.progress), (None, None));
        let (_, r) = set("state=done:progress=50");
        assert_eq!(r.progress, None);
        let (_, r) = set("state=working:progress=+5");
        assert_eq!(r.progress, None);
    }

    #[test]
    fn out_of_set_app_is_treated_as_absent() {
        let (_, r) = set("state=idle:app=a,b");
        assert_eq!(r.app, None);
    }

    #[test]
    fn each_report_replaces_its_record_completely() {
        let mut t = Table::default();
        let (id, r) = set(&format!("state=working:app=cargo:msg={}", b64("Building")));
        t.apply(Report::Set { id, record: r }, 1);
        let (id, r) = set("state=done");
        t.apply(Report::Set { id, record: r }, 2);
        let root = &t.root().unwrap().record;
        assert_eq!(root.state, State::Done);
        assert_eq!(root.app, None, "omitted keys are gone");
        assert_eq!(root.msg, None);
    }

    #[test]
    fn clear_removes_a_subtree_or_everything() {
        let mut t = Table::default();
        for id in ["", "build", "build/test", "build/lint", "deploy"] {
            t.apply(
                Report::Set {
                    id: id.into(),
                    record: Record::new(State::Working),
                },
                1,
            );
        }
        t.apply(Report::Clear { id: "build".into() }, 2);
        let ids: Vec<_> = t.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(ids, vec!["", "deploy"]);
        t.apply(Report::Clear { id: String::new() }, 3);
        assert!(t.is_empty());
    }

    #[test]
    fn exit_and_prompt_keep_only_done_and_error() {
        let mut t = Table::default();
        for (id, s) in [
            ("", State::Working),
            ("a", State::Blocked),
            ("b", State::Idle),
            ("c", State::Done),
            ("d", State::Error),
        ] {
            t.apply(
                Report::Set {
                    id: id.into(),
                    record: Record::new(s),
                },
                1,
            );
        }
        assert!(t.on_exit_or_prompt());
        let ids: Vec<_> = t.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(ids, vec!["c", "d"]);
        assert_eq!(t.turn, 1, "the root left working");
    }

    #[test]
    fn turn_counts_each_time_the_root_leaves_working() {
        let mut t = Table::default();
        let mut go = |s| {
            t.apply(
                Report::Set {
                    id: String::new(),
                    record: Record::new(s),
                },
                1,
            )
        };
        go(State::Working);
        go(State::Working);
        go(State::Blocked);
        go(State::Working);
        go(State::Idle);
        assert_eq!(t.turn, 2);
    }

    #[test]
    fn records_are_capped_by_evicting_the_least_recently_updated() {
        let mut t = Table::default();
        for i in 0..MAX_RECORDS {
            t.apply(
                Report::Set {
                    id: format!("r{i}"),
                    record: Record::new(State::Idle),
                },
                1,
            );
        }
        // Touch r0 so r1 becomes the oldest.
        t.apply(
            Report::Set {
                id: "r0".into(),
                record: Record::new(State::Done),
            },
            2,
        );
        t.apply(
            Report::Set {
                id: "new".into(),
                record: Record::new(State::Idle),
            },
            3,
        );
        assert_eq!(t.iter().count(), MAX_RECORDS);
        assert!(t.iter().any(|(k, _)| k == "r0"));
        assert!(!t.iter().any(|(k, _)| k == "r1"));
    }

    #[test]
    fn app_is_inherited_from_the_nearest_ancestor() {
        let mut t = Table::default();
        let mut r = Record::new(State::Idle);
        r.app = Some("cargo".into());
        t.apply(
            Report::Set {
                id: String::new(),
                record: r,
            },
            1,
        );
        t.apply(
            Report::Set {
                id: "build/test".into(),
                record: Record::new(State::Working),
            },
            1,
        );
        assert_eq!(t.effective_app("build/test").as_deref(), Some("cargo"));
    }

    #[test]
    fn encode_round_trips() {
        let mut r = Record::new(State::Blocked);
        r.kind = Some(Kind::Question);
        r.app = Some("fake-agent".into());
        r.msg = Some("Which branch?".into());
        let bytes = encode("ask/1", &r);
        let body = &bytes[7..bytes.len() - 2];
        assert_eq!(
            parse(body, bytes.len()),
            Parsed::Report(Report::Set {
                id: "ask/1".into(),
                record: r
            })
        );
    }

    #[test]
    fn most_urgent_prefers_blocked_then_recency() {
        let mut t = Table::default();
        t.apply(
            Report::Set {
                id: String::new(),
                record: Record::new(State::Working),
            },
            1,
        );
        t.apply(
            Report::Set {
                id: "x".into(),
                record: Record::new(State::Blocked),
            },
            2,
        );
        t.apply(
            Report::Set {
                id: "y".into(),
                record: Record::new(State::Done),
            },
            3,
        );
        assert_eq!(t.most_urgent().unwrap().0, "x");
    }

    /// termstate's conformance cases for revision 0.4, in tests/osc7501 with where they
    /// come from, run against `parse`, the emulator that finds reports in a terminal's
    /// output, and `Table`. Odnu reads the spec as they do, but where `DIFFERS` says.
    mod conformance {
        use super::*;
        use crate::term::{Effect, Emulator};
        use serde_json::{Value, json};

        /// Cases Odnu answers differently, on purpose, and why.
        const DIFFERS: &[(&str, &str)] = &[
            (
                "process_exit drops working and blocked",
                "Odnu drops idle records too, which the spec allows",
            ),
            (
                "prompt drops working and blocked",
                "Odnu drops idle records too, which the spec allows",
            ),
        ];

        fn cases(json: &str) -> Vec<Value> {
            let all: Value = serde_json::from_str(json).unwrap();
            all["cases"].as_array().unwrap().clone()
        }

        /// What Odnu makes of a body, written as the cases write it.
        fn message(parsed: &Parsed) -> Value {
            match parsed {
                Parsed::Query => json!({"feature": {
                    "states": ["idle", "working", "done", "blocked", "error"],
                    "kinds": ["permission", "question", "auth"],
                }}),
                Parsed::Ignored(_) => json!({"discard": true}),
                Parsed::Report(Report::Clear { id }) if id.is_empty() => json!({"clear": {}}),
                Parsed::Report(Report::Clear { id }) => json!({"clear": {"id": id}}),
                Parsed::Report(Report::Set { id, record }) => {
                    let mut r = serde_json::to_value(record).unwrap();
                    if !id.is_empty() {
                        r["id"] = json!(id);
                    }
                    json!({ "report": r })
                }
            }
        }

        #[test]
        fn every_body_reads_as_the_cases_say() {
            let mut checked = 0;
            for case in cases(include_str!("../tests/osc7501/parse.json")) {
                // A terminal's reply to the probe: Odnu is the terminal, and reads none.
                if case.get("direction").is_some() {
                    continue;
                }
                assert_eq!(
                    message(&report(case["body"].as_str().unwrap())),
                    case["expect"],
                    "{}",
                    case["name"]
                );
                checked += 1;
            }
            assert_eq!(checked, 139);
        }

        /// The reports, clears and probes Odnu acts on in `stream`, read in two pieces
        /// cut at `at`.
        fn acted_on(stream: &[u8], at: usize) -> Vec<Value> {
            let mut e = Emulator::new(24, 80);
            let mut effects = e.feed(&stream[..at]);
            effects.extend(e.feed(&stream[at..]));
            effects
                .into_iter()
                .filter_map(|effect| match effect {
                    Effect::Status(r) => Some(message(&Parsed::Report(r))),
                    Effect::Reply(r) if r == QUERY_REPLY => Some(message(&Parsed::Query)),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn every_stream_reads_as_the_cases_say_however_it_is_split() {
            let all = cases(include_str!("../tests/osc7501/scan.json"));
            for case in &all {
                let stream = case["stream"].as_str().unwrap().as_bytes();
                let want: Vec<Value> = case["expect"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|event| event.get("sequence").cloned())
                    .collect();
                for at in 0..=stream.len() {
                    assert_eq!(acted_on(stream, at), want, "{} cut at {at}", case["name"]);
                }
            }
            assert_eq!(all.len(), 21);
        }

        /// The records, as the cases list them.
        fn listed(t: &Table) -> Vec<Value> {
            t.iter()
                .map(|(id, entry)| {
                    let mut r = serde_json::to_value(&entry.record).unwrap();
                    r["id"] = if id.is_empty() {
                        Value::Null
                    } else {
                        json!(id)
                    };
                    if let Some(app) = t.effective_app(id) {
                        r["effective_app"] = json!(app);
                    }
                    r
                })
                .collect()
        }

        #[test]
        fn records_are_kept_as_the_cases_say() {
            let mut checked = 0;
            for case in cases(include_str!("../tests/osc7501/store.json")) {
                // Odnu keeps 256 records, as "full cap of 256" checks.
                if case.get("capacity").is_some() {
                    continue;
                }
                let name = case["name"].as_str().unwrap();
                let mut t = Table::default();
                for step in case["steps"].as_array().unwrap() {
                    if let Some(body) = step.get("report") {
                        if let Parsed::Report(r) = report(body.as_str().unwrap()) {
                            t.apply(r, 0);
                        }
                    } else if step.get("event") == Some(&json!("reset")) {
                        t.reset();
                    } else if step.get("event").is_some() {
                        t.on_exit_or_prompt();
                    }
                    // `drop_idle` is how Odnu always works.
                }
                let got = listed(&t);
                let expect = &case["expect"];
                if let Some(Value::Array(want)) = expect.get("records") {
                    let want: Vec<Value> = if DIFFERS.iter().any(|(n, _)| *n == name) {
                        let after_a_prompt = |r: &&Value| r["state"] != "idle";
                        want.iter().filter(after_a_prompt).cloned().collect()
                    } else {
                        want.clone()
                    };
                    assert_eq!(got, want, "{name}");
                }
                if let Some(count) = expect.get("count") {
                    assert_eq!(json!(got.len()), *count, "{name}");
                }
                for (key, kept) in [("present", true), ("absent", false)] {
                    for id in expect
                        .get(key)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        assert_eq!(got.iter().any(|r| r["id"] == *id), kept, "{name}: {id}");
                    }
                }
                checked += 1;
            }
            assert_eq!(checked, 16);
        }
    }
}
