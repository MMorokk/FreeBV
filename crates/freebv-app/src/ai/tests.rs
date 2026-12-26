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

/// Writes an answer in three pieces, waiting for [`STREAM_GO`] after the
/// first, and reports whether the reader was still there at the end.
struct Streaming;

static STREAM_GO: Mutex<Option<std::sync::mpsc::Receiver<()>>> = Mutex::new(None);
static STREAM_END: Mutex<Option<bool>> = Mutex::new(None);
static STREAM_LOCK: Mutex<()> = Mutex::new(());

impl Provider for Streaming {
    fn name(&self) -> &str {
        "streaming"
    }
    fn send(&self, _: &Request) -> Result<Response, AiError> {
        unreachable!("the panel streams")
    }
    fn stream(&self, _: &Request, on_text: freebv_ai::OnText<'_>) -> Result<Response, AiError> {
        let go = STREAM_GO.lock().unwrap().take().unwrap();
        on_text("U7100 is ");
        let _ = go.recv();
        let heard = on_text("on ") && on_text("PP3V3_S5.");
        *STREAM_END.lock().unwrap() = Some(heard);
        if !heard {
            return Err(AiError::Stopped);
        }
        Ok(Response {
            content: vec![json!({"type": "text", "text": "U7100 is on PP3V3_S5."})],
            stop_reason: "end_turn".into(),
            refusal_category: None,
            model: "test".into(),
            usage: Usage::default(),
        })
    }
}

/// Draws one frame.
fn frame(
    p: &mut AiHelp,
    scene: &Scene,
    raw: egui::RawInput,
    ctx: &egui::Context,
) -> egui::FullOutput {
    let sel = SelectionInfo::default();
    let mut acts = Vec::new();
    let mut out = ctx.run_ui(raw, |ui| {
        let mut cx = PanelCtx {
            scene: Some(scene),
            selection: &sel,
            actions: &mut acts,
        };
        p.ui(ui, &mut cx);
    });
    out.textures_delta.clear();
    out
}

/// Asks a question and waits until the first piece of the answer shows.
fn first_words(p: &mut AiHelp, s: &Scene, ctx: &egui::Context) -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    *STREAM_GO.lock().unwrap() = Some(rx);
    *STREAM_END.lock().unwrap() = None;
    p.input = "What powers U7100?".into();
    p.ask(ctx);
    for _ in 0..500 {
        frame(p, s, Default::default(), ctx);
        if !p.live.is_empty() {
            return tx;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("no text came");
}

fn on(make: MakeProvider) -> AiHelp {
    let store = MemoryStore::default();
    store.set("sk-test-not-real").unwrap();
    let mut p = AiHelp::new(None, Box::new(store)).with_provider(make);
    p.config.enabled = true;
    p
}

#[test]
fn answers_show_while_they_are_written() {
    let _guard = STREAM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = on(|_| Arc::new(Streaming));
    let s = scene();
    let ctx = egui::Context::default();
    let go = first_words(&mut p, &s, &ctx);
    assert_eq!(p.live, "U7100 is ");
    assert!(p.busy());
    go.send(()).unwrap();
    settle(&mut p, &s, &mut Vec::new());
    // The whole answer is there once, not twice.
    assert!(p.live.is_empty());
    assert_eq!(p.transcript.len(), 2);
    assert_eq!(
        p.transcript[1],
        Entry::Assistant("U7100 is on PP3V3_S5.".into())
    );

    // Stop: what was shown stays, Claude is told about it next time, and
    // the worker hangs up instead of paying for the rest.
    let go = first_words(&mut p, &s, &ctx);
    p.stop();
    go.send(()).unwrap();
    for _ in 0..500 {
        if STREAM_END.lock().unwrap().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(*STREAM_END.lock().unwrap(), Some(false));
    assert_eq!(
        p.transcript[3..],
        [
            Entry::Assistant("U7100 is".into()),
            Entry::Notice("Stopped.".into())
        ]
    );
    let last = p.conv.messages().last().unwrap();
    assert_eq!(last["role"], "assistant");
    assert_eq!(last["content"][0]["text"], "U7100 is");
}

#[test]
fn photos_go_with_one_question() {
    let mut p = on(scripted);
    let s = scene();
    let _guard = script(vec![
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Burnt."}]}),
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Yes."}]}),
    ]);
    let ctx = egui::Context::default();
    let img = || image::DynamicImage::from(image::RgbImage::new(40, 30));
    p.photos.put("a.jpg", img());
    p.photos.put("b.jpg", img());
    assert_eq!(p.photo_room().0, 2);
    p.input = "What is this?".into();
    p.ask(&ctx);
    settle(&mut p, &s, &mut Vec::new());
    p.input = "Sure?".into();
    p.ask(&ctx);
    settle(&mut p, &s, &mut Vec::new());
    let seen = SEEN.lock().unwrap();
    let c = &seen[1].messages;
    assert_eq!(c[0]["content"][0]["type"], "image");
    assert_eq!(c[0]["content"][2]["text"], "What is this?");
    // The second question adds none of its own.
    assert_eq!(c[2]["content"].as_array().unwrap().len(), 1);
    assert!(matches!(
        p.transcript[..3],
        [Entry::Photo(_), Entry::Photo(_), Entry::User(_)]
    ));
    assert_eq!(p.photo_room().0, photos::MAX_PER_QUESTION);
    p.new_chat();
    assert_eq!(p.conv.photos(), 0);

    // Dropped files are only taken while AI help is on, and a server that
    // can't take photos is never sent one.
    let f = [PathBuf::from("/nope/x.jpg")];
    assert!(p.take_files(&ctx, &f));
    p.new_chat();
    p.config.server = "https://example.org:8443".into();
    assert!(p.take_files(&ctx, &f));
    assert_eq!(p.photos.len(), 0);
    p.config.enabled = false;
    assert!(!p.take_files(&ctx, &f));
}

#[test]
fn a_pasted_picture_is_attached() {
    let mut p = on(scripted);
    let s = scene();
    let ctx = egui::Context::default();
    // The box takes focus when the panel opens in a running app.
    for _ in 0..3 {
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
    }
    frame(&mut p, &s, Default::default(), &ctx);
    frame(&mut p, &s, Default::default(), &ctx);
    let img = Arc::new(egui::ColorImage::filled([8, 8], egui::Color32::WHITE));
    let raw = egui::RawInput {
        events: vec![egui::Event::PasteImage(img)],
        ..Default::default()
    };
    frame(&mut p, &s, raw, &ctx);
    assert_eq!(p.photos.len(), 1);
}

/// A drawn panel of a fixed size with a running clock, to scroll and click.
struct Screen {
    ctx: egui::Context,
    time: f64,
    shapes: Vec<egui::epaint::ClippedShape>,
}

impl Screen {
    const SIZE: egui::Vec2 = egui::vec2(420.0, 700.0);

    fn draw(&mut self, p: &mut AiHelp, s: &Scene, events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Self::SIZE)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.shapes = frame(p, s, raw, &self.ctx).shapes;
    }

    /// Where `text` can be seen, if it can.
    fn find(&self, text: &str) -> Option<egui::Pos2> {
        self.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                let at = t.visual_bounding_rect().center();
                c.clip_rect.contains(at).then_some(at)
            }
            _ => None,
        })
    }

    fn click(&mut self, p: &mut AiHelp, s: &Scene, at: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.draw(p, s, vec![egui::Event::PointerMoved(at)]);
        self.draw(p, s, vec![press(true)]);
        self.draw(p, s, vec![press(false)]);
    }
}

#[test]
fn jump_to_latest_goes_to_the_newest_message_and_follows_it() {
    let mut p = on(scripted);
    let s = scene();
    p.transcript.push(Entry::User("The oldest".into()));
    for i in 0..60 {
        p.transcript.push(Entry::User(format!("Question {i}")));
    }
    p.transcript.push(Entry::User("The newest".into()));
    let mut scr = Screen {
        ctx: egui::Context::default(),
        time: 0.0,
        shapes: Vec::new(),
    };
    for _ in 0..5 {
        scr.draw(&mut p, &s, Vec::new());
    }
    assert!(scr.find("The newest").is_some(), "opens at the end");
    assert!(scr.find("Jump to latest").is_none());

    // Scroll up to the first message.
    let middle = (Screen::SIZE / 2.0).to_pos2();
    for _ in 0..60 {
        let wheel = egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 200.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        scr.draw(&mut p, &s, vec![egui::Event::PointerMoved(middle), wheel]);
    }
    for _ in 0..60 {
        scr.draw(&mut p, &s, Vec::new());
    }
    assert!(scr.find("The oldest").is_some());
    assert!(scr.find("The newest").is_none());

    let button = scr.find("Jump to latest").expect("a way back");
    scr.click(&mut p, &s, button);
    // An answer that grows while it jumps doesn't leave it short of the end.
    p.transcript.push(Entry::User("Newer still".into()));
    for _ in 0..5 {
        scr.draw(&mut p, &s, Vec::new());
    }
    assert!(scr.find("The oldest").is_none(), "went to the top");
    assert!(scr.find("Newer still").is_some());
    assert!(scr.find("Jump to latest").is_none());

    // And it keeps up with what comes after.
    p.transcript.push(Entry::User("The very last".into()));
    for _ in 0..5 {
        scr.draw(&mut p, &s, Vec::new());
    }
    assert!(scr.find("The very last").is_some());
}

/// `servers.json` with one signed-in server that hangs up on every
/// connection. A closed port would do on Linux, but Windows retries one for
/// about two seconds.
fn unreachable_server(name: &str) -> PathBuf {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("https://{}", l.local_addr().unwrap());
    std::thread::spawn(move || l.incoming().for_each(drop));
    let dir = std::env::temp_dir().join(format!("freebv-ai-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("servers.json");
    let list = json!({"servers": [
        {"address": address, "name": "Shop", "token": "made-up"},
        {"address": "https://127.0.0.1:2", "name": "Signed out"}
    ]});
    std::fs::write(&path, list.to_string()).unwrap();
    path
}

fn searching_answer() -> Value {
    json!({"stop": "tool_use", "content": [
        {"type": "tool_use", "id": "a", "name": "search_community_notes",
         "input": {"text": "U7100 short"}},
        {"type": "tool_use", "id": "b", "name": "get_part", "input": {"name": "U7100"}}
    ]})
}

#[test]
fn community_notes_are_searched_off_the_ui_thread() {
    let mut p = on(scripted).with_servers(Some(unreachable_server("search")));
    let s = scene();
    let ctx = egui::Context::default();
    let _guard = script(vec![
        searching_answer(),
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Nothing found."}]}),
    ]);
    p.input = "Is this a known fault?".into();
    p.ask(&ctx);
    assert_eq!(p.sources.len(), 1, "only servers the user is signed in to");
    settle(&mut p, &s, &mut Vec::new());
    let seen = SEEN.lock().unwrap();
    assert!(seen[0].tools.iter().any(|t| t.name == COMMUNITY_NOTES));
    let r = &seen[1].messages.last().unwrap()["content"];
    // In the order Claude asked, though the search ends last.
    assert_eq!(
        (&r[0]["tool_use_id"], &r[1]["tool_use_id"]),
        (&json!("a"), &json!("b"))
    );
    let found: Value = serde_json::from_str(r[0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(found["servers_not_searched"][0]["server"], "Shop");
    assert!(p.transcript.contains(&Entry::Tool(
        "Searched community notes for \u{201c}U7100 short\u{201d}".into()
    )));
    drop(seen);

    // Turned off: the next chat doesn't have the tool.
    p.new_chat();
    p.config.community_notes = false;
    p.input = "Again?".into();
    p.ask(&ctx);
    settle(&mut p, &s, &mut Vec::new());
    let seen = SEEN.lock().unwrap();
    assert!(!seen[2].tools.iter().any(|t| t.name == COMMUNITY_NOTES));
}

#[test]
fn stopping_a_notes_search_leaves_a_chat_that_can_go_on() {
    let mut p = on(scripted).with_servers(Some(unreachable_server("stop")));
    p.pick_sources();
    p.conv.ask("Known fault?");
    let Step::Tools { calls, .. } = p.conv.apply(Response {
        content: searching_answer()["content"].as_array().unwrap().clone(),
        stop_reason: "tool_use".into(),
        refusal_category: None,
        model: "test".into(),
        usage: Default::default(),
    }) else {
        panic!("no tools");
    };
    let (_tx, rx) = std::sync::mpsc::channel();
    p.pending = Some(rx);
    p.waiting = Some(community::Waiting {
        outs: vec![
            None,
            Some(ToolOutput {
                id: calls[1].id.clone(),
                content: "{}".into(),
                is_error: false,
            }),
        ],
        ids: vec![calls[0].id.clone()],
    });
    p.stop();
    assert!(p.waiting.is_none() && !p.busy());
    let c = &p.conv.messages().last().unwrap()["content"];
    assert_eq!(c[0]["tool_use_id"], "a");
    assert_eq!(c[0]["is_error"], true);
    assert_eq!(c[1]["tool_use_id"], "b");
}

#[test]
fn photos_follow_the_servers_limit() {
    let mut p = on(scripted);
    p.config.server = "https://example.org:8443".into();
    let st = |n| freebv_client::api::ai::AiStatus {
        max_photos: n,
        ..Default::default()
    };
    p.remote.status = Some((p.config.server.clone(), st(0)));
    assert!(p.photo_room().1.contains("doesn't take photos"));
    p.remote.status = Some((p.config.server.clone(), st(2)));
    assert_eq!(p.photo_room().0, 2);
    p.remote.status = Some((p.config.server.clone(), st(20)));
    assert_eq!(p.photo_room().0, photos::MAX_PER_QUESTION);
}

/// A panel with scripted answers, turned on.
fn asking(input: &str) -> AiHelp {
    let mut p = on(scripted);
    p.input = input.into();
    p
}

#[test]
fn the_board_change_is_told_again_after_a_refusal() {
    let answer =
        |stop: &str, text: &str| json!({"stop": stop, "content": [{"type": "text", "text": text}]});
    let _guard = script(vec![
        answer("end_turn", "Hello."),
        json!({"stop": "refusal", "content": []}),
        answer("end_turn", "Yes."),
        json!({"stop": "end_turn", "content": []}),
    ]);
    let (s, mut acts) = (scene(), Vec::new());
    let ctx = egui::Context::default();
    let mut p = asking("hi");
    p.ask(&ctx);
    settle(&mut p, &s, &mut acts);
    p.on_event(&AppEvent::BoardOpened {
        path: "/x/b.brd".into(),
        format: "BRD".into(),
    });
    for q in ["declined", "again"] {
        p.input = q.into();
        p.ask(&ctx);
        settle(&mut p, &s, &mut acts);
    }
    let seen = SEEN.lock().unwrap();
    let last = seen[2].messages.last().unwrap()["content"].to_string();
    assert!(
        last.contains("b.brd") && !last.contains("declined"),
        "{last}"
    );
    drop(seen);
    // An answer with nothing in it is not silence.
    p.input = "more".into();
    p.ask(&ctx);
    settle(&mut p, &s, &mut acts);
    assert!(matches!(p.transcript.last(), Some(Entry::Notice(_))));
}

#[test]
fn sending_results_keeps_a_question_being_typed() {
    let _guard = script(vec![
        json!({"stop": "end_turn", "content": [{"type": "text", "text": "Good."}]}),
    ]);
    let s = scene();
    let mut p = asking("half a quest");
    let step = walk::WalkStep {
        text: "Look".into(),
        expect: None,
        target: None,
    };
    let mut w = Walkthrough::new("T".into(), vec![step]);
    w.record(walk::Outcome::AsExpected);
    p.walk = Some(w);
    let mut screen = Screen {
        ctx: egui::Context::default(),
        time: 0.0,
        shapes: Vec::new(),
    };
    for _ in 0..3 {
        screen.draw(&mut p, &s, vec![]);
    }
    let at = screen.find("Send results to Claude").expect("the button");
    screen.click(&mut p, &s, at);
    assert!(p.walk.is_none());
    assert_eq!(p.input, "half a quest");
    assert!(matches!(&p.transcript[0], Entry::User(q) if q.contains("walkthrough")));
    // Let the answer arrive before the next test takes the script.
    settle(&mut p, &s, &mut Vec::new());
}

#[test]
fn members_are_told_which_plugins_read_along() {
    let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(server::readers_notice(&[]), None);
    assert_eq!(
        server::readers_notice(&names(&["AI rules"])).unwrap(),
        "This server's AI rules plugin reads your questions and can refuse them."
    );
    assert_eq!(
        server::readers_notice(&names(&["AI rules", "Word filter"])).unwrap(),
        "This server's AI rules, Word filter plugins read your questions and can refuse them."
    );
}
