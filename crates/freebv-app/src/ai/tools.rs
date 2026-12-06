//! The tools AI help may call. They read the board through
//! [`crate::ext::context`] (plain data, by name) and change the view only
//! by queueing [`Action`]s, like any panel or plugin.

use freebv_ai::{ToolCall, ToolOutput, ToolSpec};
use serde_json::{json, Value};

use crate::app::Action;
use crate::ext::{context, SelectionInfo};
use crate::scene::Scene;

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
    ]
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

fn not_found(scene: &Scene, kind: &str, name: &str) -> Result<Value, String> {
    let (p, n) = (kind == "part", kind == "net");
    let near = found(scene, name, p, n);
    Err(format!(
        "No {kind} named {name:?} on this board. Similar names: {near}"
    ))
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

fn run_inner(
    scene: Option<&Scene>,
    sel: &SelectionInfo,
    call: &ToolCall,
    actions: &mut Vec<Action>,
) -> Result<Value, String> {
    let Some(scene) = scene else {
        return Err("No board is open. Ask the user to open one (File > Open).".into());
    };
    let b = &scene.board;
    let parts = || b.parts.iter().map(|p| p.name.as_str());
    let nets = || b.nets.iter().map(|n| n.name.as_str());
    match call.name.as_str() {
        "board_overview" => Ok(json!(context::overview(scene))),
        "get_selection" => Ok(json!(context::selection(scene, sel))),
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
        other => Err(format!("Unknown tool {other:?}.")),
    }
}

/// Runs one tool call.
pub fn run(
    scene: Option<&Scene>,
    sel: &SelectionInfo,
    call: &ToolCall,
    actions: &mut Vec<Action>,
) -> ToolOutput {
    let (content, is_error) = match run_inner(scene, sel, call, actions) {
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

    #[test]
    fn tools_read_the_board_by_name() {
        let s = scene();
        let sel = SelectionInfo::default();
        let mut acts = Vec::new();
        let mut go = |name, input| run(Some(&s), &sel, &call(name, input), &mut acts);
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
        let mut acts = Vec::new();
        let sel = SelectionInfo::default();
        let o = run(
            Some(&s),
            &sel,
            &call("show_net", json!({"name": "PP3V3"})),
            &mut acts,
        );
        assert!(!o.is_error);
        assert!(matches!(
            acts.as_slice(),
            [Action::SelectNet(_), Action::ZoomNet(_)]
        ));
        let o = run(
            None,
            &sel,
            &call("show_part", json!({"name": "C1"})),
            &mut acts,
        );
        assert!(o.is_error);
    }

    #[test]
    fn every_tool_has_a_schema_and_a_description() {
        for t in specs() {
            assert_eq!(t.input_schema["type"], "object");
            assert!(describe(&call(&t.name, json!({}))).len() > 3);
        }
    }
}
