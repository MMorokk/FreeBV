//! Hello board: a small example viewer plugin for FreeBV.
//!
//! It adds a panel that lists the board's parts (filterable, click to show
//! one), a command that counts parts, and an overlay that marks the pins of
//! the selected net. It remembers how many times you ran the command in its
//! own storage.

use std::cell::RefCell;

wit_bindgen::generate!({
    path: "../../../wit",
    world: "viewer",
});

use exports::freebv::plugin::viewer_plugin::{CommandInfo, Event, Guest, PanelInfo, Registration};
use freebv::plugin::host::{self, NavigateTo};
use freebv::plugin::types::{Board, Level, Side};
use freebv::plugin::ui::{Button, Draw, Input, KeyValue, Shape, Table, TextInput, Tone, Widget};

#[derive(Default)]
struct State {
    board: Option<Board>,
    format: String,
    filter: String,
    net: Option<String>,
    message: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn runs() -> u32 {
    match host::storage_get("runs") {
        Ok(Some(b)) if b.len() == 4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        _ => 0,
    }
}

struct Hello;

impl Guest for Hello {
    fn init() -> Registration {
        host::log(Level::Info, "hello plugin started");
        Registration {
            panels: vec![PanelInfo {
                id: "parts".into(),
                title: "Hello board".into(),
            }],
            commands: vec![CommandInfo {
                id: "count".into(),
                label: "Count parts".into(),
                needs_board: true,
            }],
            overlay: true,
        }
    }

    fn on_event(event: Event) {
        STATE.with_borrow_mut(|s| match event {
            Event::BoardOpened(format) => {
                s.format = format;
                s.board = host::read_board().ok();
            }
            Event::BoardClosed => {
                s.board = None;
                s.net = None;
            }
            Event::SelectionChanged(sel) => s.net = sel.net,
        })
    }

    fn panel(_id: String) -> Vec<Widget> {
        STATE.with_borrow(|s| {
            let mut w = vec![Widget::Heading("Hello board".into())];
            let Some(b) = &s.board else {
                w.push(Widget::Hint("Open a board to see its parts.".into()));
                return w;
            };
            w.push(Widget::Value(KeyValue {
                key: "Format".into(),
                value: s.format.clone(),
            }));
            w.push(Widget::Value(KeyValue {
                key: "Parts / pins".into(),
                value: format!("{} / {}", b.parts.len(), b.pins.len()),
            }));
            w.push(Widget::Value(KeyValue {
                key: "Counted".into(),
                value: format!("{} times", runs()),
            }));
            w.push(Widget::BeginRow);
            w.push(Widget::Button(Button {
                id: "count".into(),
                label: "Count parts".into(),
            }));
            if s.net.is_some() {
                w.push(Widget::Button(Button {
                    id: "copy-net".into(),
                    label: "Copy net name".into(),
                }));
            }
            w.push(Widget::EndRow);
            if !s.message.is_empty() {
                w.push(Widget::Hint(s.message.clone()));
            }
            w.push(Widget::Separator);
            w.push(Widget::TextInput(TextInput {
                id: "filter".into(),
                value: s.filter.clone(),
                hint: "Filter parts".into(),
            }));
            let f = s.filter.to_lowercase();
            let rows = (b.parts.iter())
                .filter(|p| p.name.to_lowercase().contains(&f))
                .take(200)
                .map(|p| {
                    vec![
                        p.name.clone(),
                        p.value.clone().unwrap_or_default(),
                        match p.side {
                            Side::Top => "top",
                            Side::Bottom => "bottom",
                            Side::Both => "both",
                        }
                        .into(),
                    ]
                })
                .collect();
            w.push(Widget::Table(Table {
                id: "parts".into(),
                columns: vec!["Part".into(), "Value".into(), "Side".into()],
                rows,
                clickable: true,
            }));
            w
        })
    }

    fn panel_input(_id: String, input: Input) {
        match input {
            Input::Clicked(b) if b == "count" => Self::run_command("count".into()),
            Input::Clicked(b) if b == "copy-net" => {
                let net = STATE.with_borrow(|s| s.net.clone());
                if let Some(net) = net {
                    let r = host::clipboard_write(&net);
                    STATE.with_borrow_mut(|s| {
                        s.message = match r {
                            Ok(()) => format!("Copied {net}"),
                            Err(e) => e,
                        }
                    });
                }
            }
            Input::Text((id, text)) if id == "filter" => {
                STATE.with_borrow_mut(|s| s.filter = text);
            }
            Input::Row((_, row)) => {
                let name = STATE.with_borrow(|s| {
                    let f = s.filter.to_lowercase();
                    let b = s.board.as_ref()?;
                    let mut it = b
                        .parts
                        .iter()
                        .filter(|p| p.name.to_lowercase().contains(&f));
                    it.nth(row as usize).map(|p| p.name.clone())
                });
                if let Some(name) = name {
                    let _ = host::navigate(&NavigateTo::Part(name));
                }
            }
            _ => {}
        }
    }

    fn run_command(id: String) {
        if id != "count" {
            return;
        }
        let n = runs() + 1;
        let _ = host::storage_set("runs", &n.to_le_bytes());
        let parts = STATE.with_borrow(|s| s.board.as_ref().map_or(0, |b| b.parts.len()));
        host::log(Level::Info, &format!("{parts} parts (counted {n} times)"));
        STATE.with_borrow_mut(|s| s.message = format!("{parts} parts"));
    }

    fn overlay() -> Vec<Draw> {
        STATE.with_borrow(|s| {
            let (Some(b), Some(net)) = (&s.board, &s.net) else {
                return Vec::new();
            };
            (b.pins.iter())
                .filter(|p| p.net.as_ref() == Some(net))
                .map(|p| Draw {
                    side: Some(p.side),
                    tone: Tone::Accent,
                    shape: Shape::Circle((p.position, p.radius.unwrap_or(10.0) * 2.0, false)),
                })
                .collect()
        })
    }
}

export!(Hello);
