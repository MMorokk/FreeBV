//! A FreeBV viewer plugin: a panel that shows how many parts, pins and nets
//! the open board has. Start here and grow it; see FreeBV's docs/PLUGINS.md
//! for every host call, widget and permission.

use std::cell::RefCell;

wit_bindgen::generate!({
    path: "../../wit",
    world: "viewer",
});

use exports::freebv::plugin::viewer_plugin::{Event, Guest, PanelInfo, Registration};
use freebv::plugin::host;
use freebv::plugin::types::Board;
use freebv::plugin::ui::{Draw, Input, KeyValue, Widget};

thread_local! {
    /// The open board, read when it opens (needs `board.read`).
    static BOARD: RefCell<Option<Board>> = const { RefCell::new(None) };
}

/// Distinct net names on the board's pins.
fn nets(b: &Board) -> usize {
    let mut names: Vec<&str> = b.pins.iter().filter_map(|p| p.net.as_deref()).collect();
    names.sort_unstable();
    names.dedup();
    names.len()
}

struct Plugin;

impl Guest for Plugin {
    fn init() -> Registration {
        Registration {
            // Needs `ui.panel`. The panel shows in View, under its title.
            panels: vec![PanelInfo {
                id: "main".into(),
                title: "My plugin".into(),
            }],
            commands: Vec::new(),
            overlay: false,
        }
    }

    fn on_event(event: Event) {
        match event {
            Event::BoardOpened(_) => BOARD.set(host::read_board().ok()),
            Event::BoardClosed => BOARD.set(None),
            Event::SelectionChanged(_) => {}
        }
    }

    fn panel(_id: String) -> Vec<Widget> {
        BOARD.with_borrow(|b| match b {
            None => vec![Widget::Hint("Open a board.".into())],
            Some(b) => vec![
                Widget::Heading("This board".into()),
                Widget::Value(KeyValue {
                    key: "Parts".into(),
                    value: b.parts.len().to_string(),
                }),
                Widget::Value(KeyValue {
                    key: "Pins".into(),
                    value: b.pins.len().to_string(),
                }),
                Widget::Value(KeyValue {
                    key: "Nets".into(),
                    value: nets(b).to_string(),
                }),
            ],
        })
    }

    fn panel_input(_id: String, _input: Input) {}

    fn run_command(_id: String) {}

    fn overlay() -> Vec<Draw> {
        Vec::new()
    }
}

export!(Plugin);
