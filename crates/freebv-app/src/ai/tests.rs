use std::sync::{Arc, Mutex};

use freebv_ai::{AiError, Provider, Request, Response, Usage};
use freebv_core::{BoardBuilder, PartSpec, PinSpec, Side};
use serde_json::{json, Value};

use super::*;
use crate::app::Action;
use crate::ext::SelectionInfo;
use crate::scene::Scene;

/// Canned answers, in order, and the requests seen. Tests that use them
/// hold [`SCRIPTED`] and start by clearing both.
static SCRIPT: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static SEEN: Mutex<Vec<Request>> = Mutex::new(Vec::new());
static SCRIPTED: Mutex<()> = Mutex::new(());

fn script(answers: Vec<Value>) -> std::sync::MutexGuard<'static, ()> {
    let guard = SCRIPTED.lock().unwrap_or_else(|e| e.into_inner());
    SEEN.lock().unwrap().clear();
    *SCRIPT.lock().unwrap() = answers;
    guard
}

struct Scripted;

impl Provider for Scripted {
    fn name(&self) -> &str {
        "test"
    }
    fn send(&self, req: &Request) -> Result<Response, AiError> {
        SEEN.lock().unwrap().push(req.clone());
        let mut s = SCRIPT.lock().unwrap();
        if s.is_empty() {
            return Err(AiError::Overloaded("script ran out".into()));
        }
        let v = s.remove(0);
        Ok(Response {
            content: v["content"].as_array().unwrap().clone(),
            stop_reason: v["stop"].as_str().unwrap().into(),
            refusal_category: None,
            model: "test".into(),
            usage: Usage {
                input: 100,
                output: 20,
                ..Default::default()
            },
        })
    }
}

fn scripted(_: ApiKey) -> Arc<dyn Provider> {
    Arc::new(Scripted)
}

fn scene() -> Scene {
    let mut b = BoardBuilder::new();
    let u = b.add_part(PartSpec::new("U7100", Side::Top));
    b.add_pin(
        u,
        PinSpec {
            net: Some("PP3V3_S5".into()),
            ..Default::default()
        },
    );
    Scene::new(b.finish(), "logic.brd".into(), "Testlink BRD")
}

/// Draws frames until the panel is idle.
fn settle(p: &mut AiHelp, scene: &Scene, acts: &mut Vec<Action>) {
    let ctx = egui::Context::default();
    let sel = SelectionInfo::default();
    for _ in 0..500 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut cx = PanelCtx {
                scene: Some(scene),
                selection: &sel,
                actions: acts,
            };
            p.ui(ui, &mut cx);
        });
        out.textures_delta.clear();
        if !p.busy() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("AI help never finished");
}

#[test]
fn off_by_default_and_asks_with_tools() {
    let store = MemoryStore::default();
    store.set("sk-test-not-real").unwrap();
    let mut p = AiHelp::new(None, Box::new(store)).with_provider(scripted);
    assert!(!p.config.enabled);
    let s = scene();
    let mut acts = Vec::new();
    let _guard = script(Vec::new());
    // Off: drawing sends nothing.
    settle(&mut p, &s, &mut acts);
    assert!(SEEN.lock().unwrap().is_empty());

    *SCRIPT.lock().unwrap() = vec![
        json!({"stop": "tool_use", "content": [
            {"type": "text", "text": "Let me look."},
            {"type": "tool_use", "id": "a", "name": "get_part", "input": {"name": "U7100"}},
            {"type": "tool_use", "id": "b", "name": "show_net", "input": {"name": "PP3V3_S5"}}
        ]}),
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "U7100 is on PP3V3_S5."}]}),
    ];
    p.config.enabled = true;
    p.input = "What powers U7100?".into();
    let ctx = egui::Context::default();
    p.ask(&ctx);
    settle(&mut p, &s, &mut acts);

    let seen = SEEN.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].system, SYSTEM);
    // Sonnet unless the user picks another.
    assert_eq!(seen[0].model.id, "claude-sonnet-5-5");
    // Both tool results go back in one user turn.
    let last = seen[1].messages.last().unwrap();
    assert_eq!(last["content"].as_array().unwrap().len(), 2);
    assert!(last["content"][0]["content"]
        .as_str()
        .unwrap()
        .contains("PP3V3_S5"));
    assert!(matches!(
        acts.as_slice(),
        [Action::SelectNet(_), Action::ZoomNet(_)]
    ));
    assert_eq!(
        p.transcript,
        vec![
            Entry::User("What powers U7100?".into()),
            Entry::Assistant("Let me look.".into()),
            Entry::Tool("Looked at part U7100".into()),
            Entry::Tool("Showed net PP3V3_S5".into()),
            Entry::Assistant("U7100 is on PP3V3_S5.".into()),
        ]
    );
    assert_eq!(p.conv.usage.input, 200);
    drop(seen);

    // A new board is mentioned with the next question.
    p.on_event(&AppEvent::BoardOpened {
        path: "/x/other.brd".into(),
        format: "BRD".into(),
    });
    p.input = "And now?".into();
    p.ask(&ctx);
    settle(&mut p, &s, &mut acts);
    let seen = SEEN.lock().unwrap();
    let q = &seen[2].messages[4]["content"][0]["text"];
    assert!(q.as_str().unwrap().contains("other.brd"), "{q}");
    // The script ran out: the error is shown, and the chat can go on.
    assert!(matches!(p.transcript.last(), Some(Entry::Error(_))));
}

#[test]
fn no_key_means_no_request() {
    let mut p = AiHelp::new(None, Box::new(MemoryStore::default())).with_provider(scripted);
    p.config.enabled = true;
    if std::env::var_os("ANTHROPIC_API_KEY").is_some() {
        return;
    }
    p.input = "hi".into();
    p.ask(&egui::Context::default());
    assert!(!p.busy());
    assert!(matches!(p.transcript.last(), Some(Entry::Error(_))));
}

#[test]
fn closing_the_board_resets_board_state() {
    let mut p = AiHelp::new(None, Box::new(MemoryStore::default()));
    // Nothing said yet: nothing to note, nothing to show.
    p.on_event(&AppEvent::BoardClosed {
        path: "/x/a.brd".into(),
    });
    assert_eq!(p.board_note, None);
    assert!(p.transcript.is_empty());
    // Mid-conversation: the next question says no board is open, and the
    // transcript says the board went away.
    p.conv.ask("What powers U7?");
    p.transcript.push(Entry::User("What powers U7?".into()));
    p.on_event(&AppEvent::BoardOpened {
        path: "/x/a.brd".into(),
        format: "BRD".into(),
    });
    p.on_event(&AppEvent::BoardClosed {
        path: "/x/a.brd".into(),
    });
    let note = p.board_note.clone().unwrap();
    assert!(note.contains("closed") && note.contains("a.brd"), "{note}");
    assert!(matches!(p.transcript.last(), Some(Entry::Notice(n)) if n.contains("a.brd")));
    // Opening another replaces the note.
    p.on_event(&AppEvent::BoardOpened {
        path: "/x/b.brd".into(),
        format: "BRD".into(),
    });
    assert!(p.board_note.unwrap().contains("b.brd"));
}

/// Claude marks the board and starts a walkthrough; the user goes through
/// it and sends the results back; another board clears it all.
#[test]
fn marks_and_walkthroughs() {
    let store = MemoryStore::default();
    store.set("sk-test-not-real").unwrap();
    let mut p = AiHelp::new(None, Box::new(store)).with_provider(scripted);
    p.config.enabled = true;
    let mut overlay = p.overlay();
    let s = scene();
    let mut acts = Vec::new();
    let _guard = script(vec![
        json!({"stop": "tool_use", "content": [
            {"type": "tool_use", "id": "a", "name": "mark", "input": {"items": [
                {"part": "U7100", "label": "suspect", "tone": "bad"}
            ]}},
            {"type": "tool_use", "id": "b", "name": "start_walkthrough", "input": {
                "title": "No 3.3 V",
                "steps": [
                    {"text": "Measure PP3V3_S5 in DC volts.", "net": "PP3V3_S5", "expect": "3.3 V"},
                    {"text": "Feel U7100 for heat.", "part": "U7100"}
                ]
            }}
        ]}),
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Start with PP3V3_S5 at U7100."}]}),
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Replace U7100."}]}),
    ]);
    p.input = "No 3.3 V".into();
    p.ask(&egui::Context::default());
    settle(&mut p, &s, &mut acts);

    // Drawn on the board: the bad part with its label, and step 1's net.
    assert_eq!(p.marks.borrow().list.len(), 1);
    let pal = crate::render::Palette::dark();
    let mut drawn = crate::ext::overlay::DrawList::default();
    overlay.draw(&s, &pal, &mut drawn);
    let badge = |t: &str| {
        (drawn.shapes.iter()).any(
            |(_, sh)| matches!(sh, crate::ext::overlay::Shape::Badge { text, .. } if text == t),
        )
    };
    assert!(badge("suspect") && badge("Step 1"));
    assert!(matches!(
        acts.as_slice(),
        [Action::SelectNet(_), Action::ZoomNet(_)]
    ));

    // The names in the answer are links to the board.
    let mut names = links::Names::default();
    names.sync(Some(&s));
    let segs = links::segments("Start with PP3V3_S5 at U7100.", &names);
    assert_eq!(
        segs.iter()
            .filter(|x| matches!(x, links::Seg::Link { .. }))
            .count(),
        2
    );

    // Step through and send the results.
    let w = p.walk.as_mut().unwrap();
    w.notes[0] = "0 V".into();
    w.record(walk::Outcome::NotAsExpected);
    w.record(walk::Outcome::AsExpected);
    assert!(w.finished());
    p.input = w.report(Some(&s));
    p.walk = None;
    p.ask(&egui::Context::default());
    settle(&mut p, &s, &mut acts);
    let seen = SEEN.lock().unwrap();
    let q = seen[2].messages.last().unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    drop(seen);
    assert!(
        q.contains("1. Measure PP3V3_S5 in DC volts. [PP3V3_S5]: NOT as expected (I noted: 0 V)"),
        "{q}"
    );
    assert!(
        q.contains("2. Feel U7100 for heat. [U7100]: as expected"),
        "{q}"
    );

    // Another board: marks and any walkthrough go.
    p.walk = Some(walk::Walkthrough::new("x".into(), Vec::new()));
    let ev = AppEvent::BoardOpened {
        path: "/x/other.brd".into(),
        format: "BRD".into(),
    };
    overlay.on_event(&ev);
    p.on_event(&ev);
    assert!(p.walk.is_none());
    assert!(p.marks.borrow().list.is_empty());
}
