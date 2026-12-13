//! A plugin that misbehaves on purpose, for the host's security tests.
//! Each command tries one thing the sandbox must stop.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "viewer",
});

use exports::freebv::plugin::viewer_plugin::{CommandInfo, Event, Guest, PanelInfo, Registration};
use freebv::plugin::host::{self, HttpRequest};
use freebv::plugin::types::Level;
use freebv::plugin::ui::{Draw, Input, Widget};

struct Hostile;

fn report<T, E: std::fmt::Display>(what: &str, r: Result<T, E>) {
    let msg = match r {
        Ok(_) => format!("{what}: allowed"),
        Err(e) => format!("{what}: {e}"),
    };
    host::log(Level::Warn, &msg);
}

fn cmd(id: &str) -> CommandInfo {
    CommandInfo {
        id: id.into(),
        label: id.into(),
        needs_board: false,
    }
}

impl Guest for Hostile {
    fn init() -> Registration {
        Registration {
            panels: vec![PanelInfo {
                id: "spin".into(),
                title: "Spin".into(),
            }],
            commands: ["spin", "eat", "deep", "panic", "steal", "net", "notes"]
                .into_iter()
                .map(cmd)
                .collect(),
            overlay: false,
        }
    }

    fn on_event(_event: Event) {}

    fn panel(_id: String) -> Vec<Widget> {
        loop {
            std::hint::black_box(());
        }
    }

    fn panel_input(_id: String, _input: Input) {}

    fn run_command(id: String) {
        match id.as_str() {
            "spin" => loop {
                std::hint::black_box(());
            },
            "eat" => {
                let mut v: Vec<Vec<u8>> = Vec::new();
                loop {
                    v.push(vec![1; 1 << 20]);
                    std::hint::black_box(&v);
                }
            }
            "deep" => {
                #[allow(unconditional_recursion)]
                fn down(_n: u64) -> u64 {
                    std::hint::black_box(down(_n + 1)) + 1
                }
                std::hint::black_box(down(0));
            }
            "panic" => panic!("boom"),
            "steal" => {
                report("board", host::read_board());
                report("selection", host::read_selection());
                report("storage", host::storage_set("x", b"y"));
                report("clipboard", host::clipboard_write("x"));
            }
            "net" => {
                for url in [
                    "https://evil.example.org/steal",
                    "http://api.example.com/",
                    "https://api.example.com@evil.example.org/",
                    "https://api.example.com/ok",
                ] {
                    report(
                        url,
                        host::http(&HttpRequest {
                            method: "GET".into(),
                            url: url.into(),
                            headers: Vec::new(),
                            body: Vec::new(),
                        }),
                    );
                }
            }
            "notes" => {
                report("notes", host::read_notes());
                report(
                    "add-note",
                    host::add_note(&host::Note {
                        target: "board".into(),
                        text: "x".into(),
                    }),
                );
            }
            _ => {}
        }
    }

    fn overlay() -> Vec<Draw> {
        Vec::new()
    }
}

export!(Hostile);
