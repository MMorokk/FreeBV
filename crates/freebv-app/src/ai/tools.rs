//! The tools AI help may call. They read the board through
//! [`crate::ext::context`] (plain data, by name), change the view only
//! by queueing [`Action`]s, like any panel or plugin, and draw on the
//! board only through the panel's own [`Marks`] overlay.

use freebv_ai::{ToolCall, ToolOutput, ToolSpec};
use serde_json::{json, Value};

use super::marks::{Mark, Marks, Target, Tone, MAX_LABEL};
use super::walk::{WalkStep, Walkthrough, MAX_STEPS};
use crate::app::Action;
use crate::ext::{context, SelectionInfo};
use crate::scene::Scene;

/// What a tool may read and change.
pub struct ToolCx<'a> {
    pub scene: Option<&'a Scene>,
    pub selection: &'a SelectionInfo,
    pub actions: &'a mut Vec<Action>,
    pub marks: &'a mut Marks,
    /// A walkthrough the tool started, for the panel to show.
    pub walk: &'a mut Option<Walkthrough>,
}

/// Most pins listed for one net; ground nets can have thousands.
const MAX_NET_PINS: usize = 300;
/// Most names one search returns per kind.
const MAX_FOUND: usize = 40;

fn spec(name: &str, description: &str, input_schema: Value) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema,
    }
}

fn name_input(what: &str) -> Value {
    json!({
        "type": "object",
        "properties": {"name": {"type": "string", "description": what}},
        "required": ["name"],
        "additionalProperties": false,
    })
}

/// Tool definitions, in a fixed order (keeps the prompt cache warm).
pub fn specs() -> Vec<ToolSpec> {
    let empty = json!({"type": "object", "properties": {}, "additionalProperties": false});
    vec![
        spec(
            "board_overview",
            "The open board: file name, format, and how many parts, pins and nets it has. \
             Call this first to learn whether a board is open.",
            empty.clone(),
        ),
        spec(
            "get_selection",
            "What the user has selected on the board now: a net, a pin and/or parts, \
             with their connections.",
            empty,
        ),
        spec(
            "get_part",
            "One part by reference designator (e.g. U7000, C42): value, package, side, \
             and every pin with its pin name and net.",
            name_input("Reference designator"),
        ),
        spec(
            "get_net",
            "One net by name (e.g. PP3V3_S5): whether it is ground, and every part pin on it \
             (long nets are cut short).",
            name_input("Net name"),
        ),
        spec(
            "find",
            "Search part names, part values and net names that contain some text \
             (case-insensitive). Use it before get_part/get_net when unsure of exact names.",
            json!({
                "type": "object",
                "properties": {
                    "text": {"type": "string"},
                    "kind": {"type": "string", "enum": ["parts", "nets", "both"]}
                },
                "required": ["text"],
                "additionalProperties": false,
            }),
        ),
        spec(
            "show_part",
            "Select a part on the board and zoom to it, so the user can see it.",
            name_input("Reference designator"),
        ),
        spec(
            "show_net",
            "Highlight a net on the board and zoom to fit it, so the user can see it.",
            name_input("Net name"),
        ),
        spec(
            "mark",
            "Draw on the board: outline parts, ring every pad of a net, or ring single pins, \
             each with an optional short label (e.g. \"1\", \"3.3 V?\", \"short?\"). Marks stay \
             until replaced or cleared, so use them to point at several things at once. \
             Tones: focus (look here, default), good (checked, fine), bad (suspect or \
             faulty), info (related, for context).",
            json!({
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 20,
                        "items": target_schema(json!({
                            "label": {"type": "string", "description": "Up to 32 characters shown on the board"},
                            "tone": {"type": "string", "enum": ["focus", "good", "bad", "info"]}
                        })),
                    },
                    "replace": {
                        "type": "boolean",
                        "description": "Clear the earlier marks first (default true)"
                    }
                },
                "required": ["items"],
                "additionalProperties": false,
            }),
        ),
        spec(
            "clear_marks",
            "Remove every mark you drew on the board.",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        ),
        spec(
            "start_walkthrough",
            "Guide the user through checks one step at a time. FreeBV shows a card with \
             the current step, its target zoomed and marked on the board, and buttons to \
             record each result (as expected / not / skipped, plus what they measured); \
             the user then sends you the results. Use it for an ordered diagnosis with \
             several measurements. One action per step; give the meter mode in the text \
             and a typical good value in expect. Starting a new one replaces the old.",
            json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "A few words, e.g. \"No 3.3 V rail\""},
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_STEPS,
                        "items": target_schema(json!({
                            "text": {"type": "string", "description": "What to do, one or two sentences"},
                            "expect": {"type": "string", "description": "What a good result looks like"}
                        })),
                    }
                },
                "required": ["title", "steps"],
                "additionalProperties": false,
            }),
        ),
    ]
}

/// An object naming a part, a pin of a part or a net, plus `extra`.
fn target_schema(extra: Value) -> Value {
    let mut props = json!({
        "part": {"type": "string", "description": "Reference designator, e.g. U7"},
        "pin": {"type": "string", "description": "Pin number or pin name of that part (needs part)"},
        "net": {"type": "string", "description": "Net name (instead of part)"}
    });
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    json!({"type": "object", "properties": props, "additionalProperties": false})
}

/// Exact name, else the only case-insensitive match.
fn resolve<'a>(names: impl Iterator<Item = &'a str> + Clone, want: &str) -> Option<&'a str> {
    if let Some(n) = names.clone().find(|n| *n == want) {
        return Some(n);
    }
    let mut ci = names.filter(|n| n.eq_ignore_ascii_case(want));
    match (ci.next(), ci.next()) {
        (Some(n), None) => Some(n),
        _ => None,
    }
}

fn found(scene: &Scene, text: &str, parts: bool, nets: bool) -> Value {
    let t = text.to_lowercase();
    let b = &scene.board;
    let mut out = json!({});
    if parts {
        let hits: Vec<Value> = (b.parts.iter())
            .filter(|p| {
                p.name.to_lowercase().contains(&t)
                    || (p.value.as_deref()).is_some_and(|v| v.to_lowercase().contains(&t))
            })
            .take(MAX_FOUND)
            .map(|p| json!({"name": p.name, "value": p.value}))
            .collect();
        out["parts"] = Value::Array(hits);
    }
    if nets {
        let hits: Vec<&str> = (b.nets.iter())
            .filter(|n| n.name.to_lowercase().contains(&t))
            .take(MAX_FOUND)
            .map(|n| n.name.as_str())
            .collect();
        out["nets"] = json!(hits);
    }
    out
}

fn missing(scene: &Scene, kind: &str, name: &str) -> String {
    let (p, n) = (kind == "part", kind == "net");
    let near = found(scene, name, p, n);
    format!("No {kind} named {name:?} on this board. Similar names: {near}")
}

fn not_found(scene: &Scene, kind: &str, name: &str) -> Result<Value, String> {
    Err(missing(scene, kind, name))
}

fn net_value(scene: &Scene, name: &str) -> Value {
    let mut v = context::net(scene, name)
        .map(|n| json!(n))
        .unwrap_or_default();
    if let Some(pins) = v["pins"].as_array_mut() {
        let total = pins.len();
        if total > MAX_NET_PINS {
            pins.truncate(MAX_NET_PINS);
            v["pins_total"] = json!(total);
            v["note"] = json!(format!(
                "Only the first {MAX_NET_PINS} of {total} pins are listed."
            ));
        }
    }
    v
}

fn input_name(input: &Value, key: &str) -> Result<String, String> {
    match input[key].as_str().map(str::trim) {
        Some(s) if !s.is_empty() => Ok(s.to_owned()),
        _ => Err(format!("Missing {key:?}.")),
    }
}

/// The part, pin or net an object names (see [`target_schema`]).
fn target(scene: &Scene, v: &Value) -> Result<Target, String> {
    let b = &scene.board;
    let text = |k: &str| (v[k].as_str().map(str::trim)).filter(|s| !s.is_empty());
    let parts = || b.parts.iter().map(|p| p.name.as_str());
    let nets = || b.nets.iter().map(|n| n.name.as_str());
    match (text("part"), text("pin"), text("net")) {
        (Some(part), pin, _) => {
            let Some(id) = resolve(parts(), part).and_then(|n| b.find_part(n)) else {
                return Err(missing(scene, "part", part));
            };
            let Some(pin) = pin else {
                return Ok(Target::Part(id));
            };
            if let Some(p) = b.find_pin(id, pin) {
                return Ok(Target::Pin(p));
            }
            // By pin name, when only one pin has it.
            let mut named = (b.part(id).pins.iter().copied()).filter(|&p| {
                b.pin(p)
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(pin))
            });
            match (named.next(), named.next()) {
                (Some(p), None) => Ok(Target::Pin(p)),
                _ => {
                    let list: Vec<&str> = (b.part(id).pins.iter())
                        .take(40)
                        .map(|&p| b.pin(p).number.as_str())
                        .collect();
                    Err(format!(
                        "{} has no pin {pin:?}. Its pins: {}",
                        b.part(id).name,
                        list.join(", ")
                    ))
                }
            }
        }
        (None, Some(_), _) => Err("A pin needs its part too.".into()),
        (None, None, Some(net)) => match resolve(nets(), net).and_then(|n| b.find_net(n)) {
            Some(id) => Ok(Target::Net(id)),
            None => Err(missing(scene, "net", net)),
        },
        (None, None, None) => Err("Name a part, a pin of a part, or a net.".into()),
    }
}

fn mark(scene: &Scene, input: &Value, marks: &mut Marks) -> Result<Value, String> {
    let items = (input["items"].as_array()).ok_or("Missing \"items\".")?;
    let mut done = Vec::new();
    let mut new = Vec::new();
    let mut errors = Vec::new();
    for it in items.iter().take(20) {
        match target(scene, it) {
            Ok(t) => {
                let tone = serde_json::from_value(it["tone"].clone()).unwrap_or(Tone::Focus);
                let label = (it["label"].as_str().map(str::trim))
                    .filter(|l| !l.is_empty())
                    .map(|l| l.chars().take(MAX_LABEL).collect());
                done.push(t.name(scene));
                new.push(Mark {
                    target: t,
                    tone,
                    label,
                });
            }
            Err(e) => errors.push(e),
        }
    }
    if new.is_empty() {
        return Err(errors.join(" "));
    }
    if input["replace"].as_bool().unwrap_or(true) {
        marks.list.clear();
    }
    for m in new {
        marks.add(m);
    }
    let mut out = json!({"marked": done});
    if !errors.is_empty() {
        out["not_marked"] = json!(errors);
    }
    Ok(out)
}

fn walkthrough(scene: &Scene, input: &Value) -> Result<Walkthrough, String> {
    let title = input_name(input, "title")?;
    let steps = (input["steps"].as_array()).ok_or("Missing \"steps\".")?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!("Give 1 to {MAX_STEPS} steps."));
    }
    let mut out = Vec::new();
    for (i, st) in steps.iter().enumerate() {
        let text = input_name(st, "text").map_err(|e| format!("Step {}: {e}", i + 1))?;
        let named = ["part", "pin", "net"]
            .iter()
            .any(|k| st[*k].as_str().is_some());
        let target = if named {
            Some(target(scene, st).map_err(|e| format!("Step {}: {e}", i + 1))?)
        } else {
            None
        };
        let expect = (st["expect"].as_str().map(str::trim))
            .filter(|e| !e.is_empty())
            .map(str::to_owned);
        out.push(WalkStep {
            text,
            expect,
            target,
        });
    }
    Ok(Walkthrough::new(title, out))
}

fn run_inner(cx: &mut ToolCx<'_>, call: &ToolCall) -> Result<Value, String> {
    let Some(scene) = cx.scene else {
        return Err("No board is open. Ask the user to open one (File > Open).".into());
    };
    let b = &scene.board;
    let parts = || b.parts.iter().map(|p| p.name.as_str());
    let nets = || b.nets.iter().map(|n| n.name.as_str());
    let actions = &mut *cx.actions;
    match call.name.as_str() {
        "board_overview" => Ok(json!(context::overview(scene))),
        "get_selection" => Ok(json!(context::selection(scene, cx.selection))),
        "get_part" => {
            let name = input_name(&call.input, "name")?;
            match resolve(parts(), &name) {
                Some(n) => Ok(json!(context::part(scene, n))),
                None => not_found(scene, "part", &name),
            }
        }
        "get_net" => {
            let name = input_name(&call.input, "name")?;
            match resolve(nets(), &name) {
                Some(n) => Ok(net_value(scene, n)),
                None => not_found(scene, "net", &name),
            }
        }
        "find" => {
            let text = input_name(&call.input, "text")?;
            let kind = call.input["kind"].as_str().unwrap_or("both");
            Ok(found(scene, &text, kind != "nets", kind != "parts"))
        }
        "show_part" => {
            let name = input_name(&call.input, "name")?;
            let Some(id) = resolve(parts(), &name).and_then(|n| b.find_part(n)) else {
                return not_found(scene, "part", &name);
            };
            actions.push(Action::SelectPart {
                part: id,
                add: false,
            });
            actions.push(Action::ZoomPart(id));
            Ok(json!({"shown": b.part(id).name}))
        }
        "show_net" => {
            let name = input_name(&call.input, "name")?;
            let Some(id) = resolve(nets(), &name).and_then(|n| b.find_net(n)) else {
                return not_found(scene, "net", &name);
            };
            actions.push(Action::SelectNet(id));
            actions.push(Action::ZoomNet(id));
            Ok(json!({"shown": b.net(id).name}))
        }
        "mark" => mark(scene, &call.input, cx.marks),
        "clear_marks" => {
            cx.marks.list.clear();
            Ok(json!({"cleared": true}))
        }
        "start_walkthrough" => {
            let w = walkthrough(scene, &call.input)?;
            w.show(cx.marks, actions);
            let n = w.steps.len();
            let title = w.title.clone();
            *cx.walk = Some(w);
            Ok(json!({"started": title, "steps": n, "note": "The user now sees step 1."}))
        }
        other => Err(format!("Unknown tool {other:?}.")),
    }
}

/// Runs one tool call.
pub fn run(cx: &mut ToolCx<'_>, call: &ToolCall) -> ToolOutput {
    let (content, is_error) = match run_inner(cx, call) {
        Ok(v) => (v.to_string(), false),
        Err(e) => (e, true),
    };
    ToolOutput {
        id: call.id.clone(),
        content,
        is_error,
    }
}

/// A short line for the transcript, e.g. "Looked at net PP3V3".
pub fn describe(call: &ToolCall) -> String {
    let arg = |k: &str| call.input[k].as_str().unwrap_or("?").to_owned();
    match call.name.as_str() {
        "board_overview" => "Looked at the board".into(),
        "get_selection" => "Looked at your selection".into(),
        "get_part" => format!("Looked at part {}", arg("name")),
        "get_net" => format!("Looked at net {}", arg("name")),
        "find" => format!("Searched for \u{201c}{}\u{201d}", arg("text")),
        "show_part" => format!("Showed part {}", arg("name")),
        "show_net" => format!("Showed net {}", arg("name")),
        "mark" => {
            let n = call.input["items"].as_array().map_or(0, Vec::len);
            if n == 1 {
                "Marked 1 thing on the board".into()
            } else {
                format!("Marked {n} things on the board")
            }
        }
        "clear_marks" => "Cleared the marks".into(),
        "start_walkthrough" => format!("Started the walkthrough \u{201c}{}\u{201d}", arg("title")),
        other => format!("Used {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Side};

    fn scene() -> Scene {
        let mut b = BoardBuilder::new();
        let mut c1 = PartSpec::new("C1", Side::Top);
        c1.value = Some("10uF".into());
        let c1 = b.add_part(c1);
        for net in ["PP3V3", "GND"] {
            b.add_pin(
                c1,
                PinSpec {
                    net: Some(net.into()),
                    ..Default::default()
                },
            );
        }
        let gnd = b.add_part(PartSpec::new("U1", Side::Bottom));
        for _ in 0..(MAX_NET_PINS + 5) {
            b.add_pin(
                gnd,
                PinSpec {
                    net: Some("GND".into()),
                    ..Default::default()
                },
            );
        }
        Scene::new(b.finish(), "t.brd".into(), "Testlink BRD")
    }

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "t".into(),
            name: name.into(),
            input,
        }
    }

    /// Runs `name` with `input` on `scene`, keeping marks and actions.
    #[derive(Default)]
    struct Env {
        acts: Vec<Action>,
        marks: Marks,
        walk: Option<Walkthrough>,
    }

    impl Env {
        fn go(&mut self, scene: Option<&Scene>, name: &str, input: Value) -> ToolOutput {
            let sel = SelectionInfo::default();
            let mut cx = ToolCx {
                scene,
                selection: &sel,
                actions: &mut self.acts,
                marks: &mut self.marks,
                walk: &mut self.walk,
            };
            run(&mut cx, &call(name, input))
        }
    }

    #[test]
    fn tools_read_the_board_by_name() {
        let s = scene();
        let mut env = Env::default();
        let mut go = |name, input| env.go(Some(&s), name, input);
        let o = go("board_overview", json!({}));
        assert!(!o.is_error);
        assert!(o.content.contains("\"parts\":2"));
        // Case-insensitive when there is one match.
        let o = go("get_part", json!({"name": "c1"}));
        assert!(o.content.contains("PP3V3"), "{}", o.content);
        let o = go("get_net", json!({"name": "GND"}));
        let v: Value = serde_json::from_str(&o.content).unwrap();
        assert_eq!(v["pins"].as_array().unwrap().len(), MAX_NET_PINS);
        assert_eq!(v["pins_total"], MAX_NET_PINS + 6);
        let o = go("find", json!({"text": "10u"}));
        assert!(o.content.contains("C1"));
        // Unknown names are errors that offer real names only.
        let o = go("get_net", json!({"name": "PP3V"}));
        assert!(o.is_error);
        assert!(o.content.contains("PP3V3"));
        let o = go("nope", json!({}));
        assert!(o.is_error);
    }

    #[test]
    fn show_tools_queue_actions() {
        let s = scene();
        let mut env = Env::default();
        let o = env.go(Some(&s), "show_net", json!({"name": "PP3V3"}));
        assert!(!o.is_error);
        assert!(matches!(
            env.acts.as_slice(),
            [Action::SelectNet(_), Action::ZoomNet(_)]
        ));
        let o = env.go(None, "show_part", json!({"name": "C1"}));
        assert!(o.is_error);
    }

    #[test]
    fn marks_name_real_things_only() {
        let s = scene();
        let mut env = Env::default();
        let o = env.go(
            Some(&s),
            "mark",
            json!({"items": [
                {"part": "C1", "label": "1", "tone": "bad"},
                {"part": "C1", "pin": "2"},
                {"net": "PP3V3", "tone": "good"},
                {"part": "C9"}
            ]}),
        );
        assert!(!o.is_error, "{}", o.content);
        assert!(o.content.contains("C1 pin 2"), "{}", o.content);
        // The missing part is reported with real names to pick from.
        assert!(o.content.contains("not_marked") && o.content.contains("C1"));
        assert_eq!(env.marks.list.len(), 3);
        assert_eq!(env.marks.list[0].tone, Tone::Bad);
        assert_eq!(env.marks.list[0].label.as_deref(), Some("1"));
        assert!(matches!(env.marks.list[1].target, Target::Pin(_)));
        // Replaces by default, adds on request.
        env.go(Some(&s), "mark", json!({"items": [{"part": "U1"}]}));
        assert_eq!(env.marks.list.len(), 1);
        let more = json!({"items": [{"net": "GND"}], "replace": false});
        env.go(Some(&s), "mark", more);
        assert_eq!(env.marks.list.len(), 2);
        // Nothing real: an error, and the marks stay.
        let o = env.go(
            Some(&s),
            "mark",
            json!({"items": [{"part": "C1", "pin": "99"}]}),
        );
        assert!(
            o.is_error && o.content.contains("Its pins: 1, 2"),
            "{}",
            o.content
        );
        assert_eq!(env.marks.list.len(), 2);
        env.go(Some(&s), "clear_marks", json!({}));
        assert!(env.marks.list.is_empty());
    }

    #[test]
    fn walkthroughs_start_on_step_one() {
        let s = scene();
        let mut env = Env::default();
        let o = env.go(
            Some(&s),
            "start_walkthrough",
            json!({"title": "No 3.3 V", "steps": [
                {"text": "Measure C1 pin 1 in DC volts.", "part": "C1", "pin": "1", "expect": "3.3 V"},
                {"text": "Look for heat."}
            ]}),
        );
        assert!(!o.is_error, "{}", o.content);
        let w = env.walk.as_ref().unwrap();
        assert_eq!(w.steps.len(), 2);
        assert_eq!(w.steps[0].expect.as_deref(), Some("3.3 V"));
        assert!(w.steps[1].target.is_none());
        assert!(matches!(env.marks.step, Some((1, Target::Pin(_)))));
        assert!(matches!(
            env.acts.as_slice(),
            [Action::SelectPin(_), Action::ZoomPin(_)]
        ));
        // A step naming something not on the board fails the whole call.
        let o = env.go(
            Some(&s),
            "start_walkthrough",
            json!({"title": "x", "steps": [{"text": "Check R9", "part": "R9"}]}),
        );
        assert!(
            o.is_error && o.content.starts_with("Step 1:"),
            "{}",
            o.content
        );
        assert_eq!(env.walk.as_ref().unwrap().title, "No 3.3 V");
    }

    #[test]
    fn every_tool_has_a_schema_and_a_description() {
        for t in specs() {
            assert_eq!(t.input_schema["type"], "object");
            assert!(describe(&call(&t.name, json!({}))).len() > 3);
        }
    }
}
