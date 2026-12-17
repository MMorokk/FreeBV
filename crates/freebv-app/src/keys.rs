//! Remappable keyboard shortcuts.
//!
//! Each [`Command`] has one or more [`Binding`]s. The defaults live here;
//! the settings file keeps only the commands the user changed, as text such
//! as `"Ctrl+Shift+F"`, so new defaults reach users who never touched them.
//! `Ctrl` means the platform command key (Cmd on macOS).

use std::collections::BTreeMap;
use std::fmt;

use egui::{Event, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Something a key can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Open,
    Search,
    Multisearch,
    Library,
    Jobs,
    Guides,
    Settings,
    Screenshot,
    Help,
    Fit,
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    Flip,
    FlipVertical,
    Mirror,
    Butterfly,
    Hidden,
    TraceDepth,
    Constellation,
    DiodeValues,
    RecordMeter,
    WalkNext,
    WalkPrevious,
    GuidePrevious,
    GuideNext,
    ClearSelection,
    CloseBoard,
    FindNext,
    FindPrevious,
    FullScreen,
    Back,
    Forward,
    Inspector,
    AiHelp,
}

impl Command {
    pub const ALL: [Command; 36] = [
        Command::Open,
        Command::Search,
        Command::Multisearch,
        Command::Library,
        Command::Jobs,
        Command::Guides,
        Command::Settings,
        Command::Screenshot,
        Command::Help,
        Command::Fit,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::RotateLeft,
        Command::RotateRight,
        Command::Flip,
        Command::FlipVertical,
        Command::Mirror,
        Command::Butterfly,
        Command::Hidden,
        Command::TraceDepth,
        Command::Constellation,
        Command::DiodeValues,
        Command::RecordMeter,
        Command::WalkNext,
        Command::WalkPrevious,
        Command::GuidePrevious,
        Command::GuideNext,
        Command::ClearSelection,
        Command::CloseBoard,
        Command::FindNext,
        Command::FindPrevious,
        Command::FullScreen,
        Command::Back,
        Command::Forward,
        Command::Inspector,
        Command::AiHelp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Command::Open => "Open a board",
            Command::Search => "Find part, net or pin",
            Command::Multisearch => "Multisearch: nets shared by parts",
            Command::Library => "Library: find boards and schematics",
            Command::Jobs => "Repair jobs",
            Command::Guides => "Diagnostic guides",
            Command::Settings => "Settings",
            Command::Screenshot => "Screenshot",
            Command::Help => "Keyboard shortcuts",
            Command::Fit => "Fit the board",
            Command::ZoomIn => "Zoom in (Shift: bigger steps)",
            Command::ZoomOut => "Zoom out (Shift: bigger steps)",
            Command::RotateLeft => "Rotate left",
            Command::RotateRight => "Rotate right",
            Command::Flip => "Flip to the other side",
            Command::FlipVertical => "Flip vertically",
            Command::Mirror => "Mirror",
            Command::Butterfly => "Butterfly: both sides at once",
            Command::Hidden => "Hidden parts: hide / dim / show",
            Command::TraceDepth => "Net tracing: 0 to 3 links deep",
            Command::Constellation => "Net lines: spider web / constellation / star",
            Command::DiodeValues => "Diode values from the board file: show / hide",
            Command::RecordMeter => "Record the meter reading on the net",
            Command::WalkNext => "Walk: next net",
            Command::WalkPrevious => "Walk: previous net",
            Command::GuidePrevious => "Guide: previous step",
            Command::GuideNext => "Guide: next step",
            Command::ClearSelection => "Clear the selection",
            Command::CloseBoard => "Close the board",
            Command::FindNext => "Find next (schematic, else board search)",
            Command::FindPrevious => "Find previous (schematic, else board search)",
            Command::FullScreen => "Enter or exit full screen",
            Command::Back => "Back to the previous place",
            Command::Forward => "Forward again",
            Command::Inspector => "Show or hide the Inspector",
            Command::AiHelp => "Show or hide AI help",
        }
    }

    /// Shift changes the step size instead of picking another command.
    fn shift_free(self) -> bool {
        matches!(self, Command::ZoomIn | Command::ZoomOut)
    }

    /// Moves or changes the board view. These keys are left alone while
    /// the pointer is over the schematic pane, which has its own.
    pub fn board_view(self) -> bool {
        matches!(
            self,
            Command::Fit
                | Command::ZoomIn
                | Command::ZoomOut
                | Command::RotateLeft
                | Command::RotateRight
                | Command::Flip
                | Command::FlipVertical
                | Command::Mirror
                | Command::Butterfly
                | Command::Hidden
        )
    }

    /// Works without a board open.
    pub fn without_board(self) -> bool {
        matches!(
            self,
            Command::Open
                | Command::Search
                | Command::Multisearch
                | Command::Library
                | Command::Jobs
                | Command::Guides
                | Command::Settings
                | Command::Screenshot
                | Command::Help
                | Command::CloseBoard
                | Command::FindNext
                | Command::FindPrevious
                | Command::FullScreen
                | Command::Inspector
                | Command::AiHelp
        )
    }

    pub fn defaults(self) -> Vec<Binding> {
        let cmd = |k| Binding::new(Modifiers::COMMAND, k);
        let plain = |k| Binding::new(Modifiers::NONE, k);
        match self {
            Command::Open => vec![cmd(Key::O)],
            Command::Search => vec![cmd(Key::F), plain(Key::Slash)],
            Command::Multisearch => vec![cmd(Key::M)],
            Command::Library => vec![cmd(Key::L)],
            Command::Jobs => vec![cmd(Key::J)],
            // Cmd+G is Find Next in every Mac app, so guides take Alt.
            Command::Guides => vec![Binding::new(Modifiers::COMMAND | Modifiers::ALT, Key::G)],
            Command::Settings => vec![cmd(Key::Comma)],
            // Cmd+Shift+S everywhere (Print Screen is missing on Mac
            // keyboards); F12 too where the system does not take it.
            Command::Screenshot => {
                let shot = Binding::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
                if cfg!(target_os = "macos") {
                    vec![shot]
                } else {
                    vec![shot, plain(Key::F12)]
                }
            }
            Command::Help => vec![plain(Key::F1)],
            Command::Fit => vec![plain(Key::F), plain(Key::Home)],
            Command::ZoomIn => vec![plain(Key::Plus), plain(Key::Equals)],
            Command::ZoomOut => vec![plain(Key::Minus)],
            Command::RotateLeft => vec![plain(Key::Comma)],
            Command::RotateRight => vec![plain(Key::Period)],
            Command::Flip => vec![plain(Key::Space)],
            Command::FlipVertical => vec![plain(Key::V)],
            Command::Mirror => vec![plain(Key::M)],
            Command::Butterfly => vec![plain(Key::B)],
            Command::Hidden => vec![plain(Key::H)],
            Command::TraceDepth => vec![plain(Key::T)],
            Command::Constellation => vec![plain(Key::C)],
            Command::DiodeValues => vec![plain(Key::D)],
            Command::RecordMeter => vec![plain(Key::R)],
            Command::WalkNext => vec![plain(Key::N)],
            Command::WalkPrevious => vec![Binding::new(Modifiers::SHIFT, Key::N)],
            Command::GuidePrevious => vec![plain(Key::OpenBracket)],
            Command::GuideNext => vec![plain(Key::CloseBracket)],
            Command::ClearSelection => vec![plain(Key::Escape)],
            Command::CloseBoard => vec![cmd(Key::W)],
            Command::FindNext => vec![cmd(Key::G)],
            Command::FindPrevious => {
                vec![Binding::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)]
            }
            // Control+Cmd+F on a Mac, F11 elsewhere.
            Command::FullScreen => {
                if MAC {
                    vec![Binding::new(Modifiers::COMMAND | Modifiers::CTRL, Key::F)]
                } else {
                    vec![plain(Key::F11)]
                }
            }
            Command::Back => vec![cmd(Key::OpenBracket)],
            Command::Forward => vec![cmd(Key::CloseBracket)],
            Command::Inspector => vec![Binding::new(Modifiers::COMMAND | Modifiers::ALT, Key::I)],
            // K for "ask", as in many apps' command or chat boxes.
            Command::AiHelp => vec![cmd(Key::K)],
        }
    }
}

/// One key with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Binding {
    pub key: Key,
    /// Ctrl, or Cmd on macOS.
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Control key on a Mac, where it is not the command key
    /// (Control+Cmd+F). Always false elsewhere.
    pub ctrl: bool,
}

/// Cmd and Control are different keys on a Mac only.
const MAC: bool = cfg!(target_os = "macos");

/// Whether the command key (Ctrl, or Cmd on a Mac) is held.
fn command_held(m: Modifiers) -> bool {
    m.command || m.mac_cmd || (!MAC && m.ctrl)
}

impl Binding {
    pub fn new(m: Modifiers, key: Key) -> Binding {
        Binding {
            key,
            command: command_held(m),
            shift: m.shift,
            alt: m.alt,
            ctrl: MAC && m.ctrl,
        }
    }

    pub fn modifiers(self) -> Modifiers {
        let mut m = Modifiers::NONE;
        if self.command {
            m |= Modifiers::COMMAND;
        }
        if self.shift {
            m |= Modifiers::SHIFT;
        }
        if self.alt {
            m |= Modifiers::ALT;
        }
        if self.ctrl {
            m |= Modifiers::CTRL;
        }
        m
    }

    /// Handled even while a text box has the keyboard: it has a modifier
    /// or is a function key, so it cannot be typing.
    pub fn is_global(self) -> bool {
        self.command || self.alt || self.ctrl || is_function_key(self.key)
    }

    /// As the platform writes it (`Ctrl+F`, `⌘F`).
    pub fn text(self, ctx: &egui::Context) -> String {
        let s = ctx.format_shortcut(&KeyboardShortcut::new(self.modifiers(), self.key));
        // egui spells some keys out off the Mac ("Slash"); show the symbol.
        match s.strip_suffix(self.key.name()) {
            Some(mods) => format!("{mods}{}", self.key.symbol_or_name()),
            None => s,
        }
    }

    /// Parses `Ctrl+Shift+F`. `Cmd` and `Command` mean the same as `Ctrl`.
    pub fn parse(s: &str) -> Option<Binding> {
        let mut b = Binding {
            key: Key::A,
            command: false,
            shift: false,
            alt: false,
            ctrl: false,
        };
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let (key, mods) = parts.split_last()?;
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "cmd" | "command" => b.command = true,
                "shift" => b.shift = true,
                "alt" | "option" => b.alt = true,
                // The Mac Control key; elsewhere Control is the command key.
                "control" if MAC => b.ctrl = true,
                "control" => b.command = true,
                _ => return None,
            }
        }
        b.key = Key::from_name(key)?;
        Some(b)
    }

    fn matches(self, cmd: Command, key: Key, m: Modifiers) -> bool {
        self.key == key
            && self.command == command_held(m)
            && self.ctrl == (MAC && m.ctrl)
            && self.alt == m.alt
            && (self.shift == m.shift || (!self.shift && cmd.shift_free()))
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Control+")?;
        }
        if self.command {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        f.write_str(self.key.name())
    }
}

impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Binding, D::Error> {
        let s = String::deserialize(d)?;
        Binding::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown key {s:?}")))
    }
}

/// "Option-click" on a Mac, "Alt+click" elsewhere.
pub fn alt_click() -> &'static str {
    if MAC {
        "Option-click"
    } else {
        "Alt+click"
    }
}

fn is_function_key(k: Key) -> bool {
    let n = k.name();
    n.len() >= 2 && n.starts_with('F') && n[1..].bytes().all(|c| c.is_ascii_digit())
}

/// The user's changes to the default bindings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct KeyMap {
    changed: BTreeMap<Command, Vec<Binding>>,
}

impl<'de> Deserialize<'de> for KeyMap {
    /// Skips commands and keys this version does not know, so one bad
    /// entry does not throw away the rest of the settings.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<KeyMap, D::Error> {
        let raw = BTreeMap::<String, Vec<String>>::deserialize(d)?;
        let mut changed = BTreeMap::new();
        for (cmd, keys) in raw {
            use serde::de::IntoDeserializer;
            let de: serde::de::value::StrDeserializer<'_, serde::de::value::Error> =
                cmd.as_str().into_deserializer();
            let Ok(cmd) = Command::deserialize(de) else {
                continue;
            };
            changed.insert(cmd, keys.iter().filter_map(|k| Binding::parse(k)).collect());
        }
        Ok(KeyMap { changed })
    }
}

impl KeyMap {
    pub fn bindings(&self, cmd: Command) -> Vec<Binding> {
        self.changed
            .get(&cmd)
            .cloned()
            .unwrap_or_else(|| cmd.defaults())
    }

    pub fn is_default(&self, cmd: Command) -> bool {
        !self.changed.contains_key(&cmd)
    }

    pub fn reset(&mut self, cmd: Command) {
        self.changed.remove(&cmd);
    }

    pub fn reset_all(&mut self) {
        self.changed.clear();
    }

    fn set(&mut self, cmd: Command, list: Vec<Binding>) {
        if list == cmd.defaults() {
            self.changed.remove(&cmd);
        } else {
            self.changed.insert(cmd, list);
        }
    }

    pub fn remove(&mut self, cmd: Command, b: Binding) {
        let mut list = self.bindings(cmd);
        list.retain(|x| *x != b);
        self.set(cmd, list);
    }

    /// Adds `b` to `cmd`, taking it away from any command that had it.
    /// Returns those commands.
    pub fn add(&mut self, cmd: Command, b: Binding) -> Vec<Command> {
        let mut taken = Vec::new();
        for other in Command::ALL {
            if other != cmd && self.bindings(other).contains(&b) {
                self.remove(other, b);
                taken.push(other);
            }
        }
        let mut list = self.bindings(cmd);
        if !list.contains(&b) {
            list.push(b);
        }
        self.set(cmd, list);
        taken
    }

    /// The first binding of `cmd`, for menus; empty when it has none.
    pub fn first_text(&self, ctx: &egui::Context, cmd: Command) -> String {
        self.bindings(cmd)
            .first()
            .map(|b| b.text(ctx))
            .unwrap_or_default()
    }

    /// The bindings of `cmd` for running text, e.g. `Ctrl+F or /`; empty
    /// when it has none.
    pub fn hint(&self, ctx: &egui::Context, cmd: Command) -> String {
        self.bindings(cmd)
            .iter()
            .map(|b| b.text(ctx))
            .collect::<Vec<_>>()
            .join(" or ")
    }

    /// `label (keys)` for a tooltip, or just `label` when `cmd` has no key.
    pub fn tip(&self, ctx: &egui::Context, label: &str, cmd: Command) -> String {
        match self.hint(ctx, cmd) {
            k if k.is_empty() => label.to_string(),
            k => format!("{label} ({k})"),
        }
    }

    /// The first binding of `cmd` with Shift added (the large zoom step);
    /// empty when it has none.
    pub fn first_text_shifted(&self, ctx: &egui::Context, cmd: Command) -> String {
        self.bindings(cmd)
            .first()
            .map(|b| Binding { shift: true, ..*b }.text(ctx))
            .unwrap_or_default()
    }

    /// The bindings of `cmd` joined for display, e.g. `F  /  Home`.
    pub fn text(&self, ctx: &egui::Context, cmd: Command) -> String {
        let list = self.bindings(cmd);
        if list.is_empty() {
            return "(none)".into();
        }
        list.iter()
            .map(|b| b.text(ctx))
            .collect::<Vec<_>>()
            .join("  /  ")
    }

    /// Commands whose key was pressed this frame, with Shift's state.
    /// `global` picks the bindings that work while typing (see
    /// [`Binding::is_global`]); those key presses are consumed.
    pub fn pressed(&self, input: &mut egui::InputState, global: bool) -> Vec<(Command, bool)> {
        let table: Vec<(Command, Binding)> = Command::ALL
            .iter()
            .flat_map(|&c| self.bindings(c).into_iter().map(move |b| (c, b)))
            .filter(|(_, b)| b.is_global() == global)
            .collect();
        let mut out = Vec::new();
        input.events.retain(|e| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            else {
                return true;
            };
            let hit = table.iter().find(|(c, b)| b.matches(*c, *key, *modifiers));
            match hit {
                Some(&(c, _)) => {
                    out.push((c, modifiers.shift));
                    !global
                }
                None => true,
            }
        });
        out
    }
}

/// The next key press, for the settings window's "press a key" box.
/// Escape gives `Err(())` (cancel). The event is consumed.
pub fn capture(input: &mut egui::InputState) -> Option<Result<Binding, ()>> {
    let mut got = None;
    input.events.retain(|e| {
        if got.is_some() {
            return true;
        }
        if let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = e
        {
            got = Some(if *key == Key::Escape && modifiers.is_none() {
                Err(())
            } else {
                Ok(Binding::new(*modifiers, *key))
            });
            return false;
        }
        true
    });
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_print() {
        for s in ["Ctrl+O", "F12", "Ctrl+Shift+F", "Alt+Comma", "OpenBracket"] {
            assert_eq!(Binding::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(Binding::parse("cmd+o"), Binding::parse("Ctrl+O"));
        assert!(Binding::parse("Hyper+O").is_none());
        assert!(Binding::parse("Ctrl+").is_none());
        assert!(Binding::parse("F12").unwrap().is_global());
        assert!(!Binding::parse("F").unwrap().is_global());
    }

    #[test]
    fn every_default_is_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in Command::ALL {
            for b in c.defaults() {
                assert!(seen.insert(b), "{b} is used twice");
            }
        }
    }

    #[test]
    fn platform_menu_keys() {
        let k = KeyMap::default();
        let first = |c| k.bindings(c)[0];
        assert_eq!(first(Command::FindNext), Binding::parse("Ctrl+G").unwrap());
        assert_eq!(
            first(Command::FindPrevious),
            Binding::parse("Ctrl+Shift+G").unwrap()
        );
        assert_eq!(
            first(Command::CloseBoard),
            Binding::parse("Ctrl+W").unwrap()
        );
        assert_eq!(
            first(Command::Back),
            Binding::parse("Ctrl+OpenBracket").unwrap()
        );
        assert_eq!(
            first(Command::Forward),
            Binding::parse("Ctrl+CloseBracket").unwrap()
        );
        assert_eq!(
            first(Command::Guides),
            Binding::parse("Ctrl+Alt+G").unwrap()
        );
        let full = first(Command::FullScreen);
        if MAC {
            assert!(full.ctrl && full.command && full.key == Key::F);
            assert_eq!(Binding::parse(&full.to_string()), Some(full));
        } else {
            assert_eq!(full, Binding::parse("F11").unwrap());
        }
        // Cmd+[ is not the guide's plain [.
        let m = Modifiers::COMMAND;
        assert!(first(Command::Back).matches(Command::Back, Key::OpenBracket, m));
        assert!(!first(Command::GuidePrevious).matches(
            Command::GuidePrevious,
            Key::OpenBracket,
            m
        ));
    }

    #[test]
    fn rebinding_moves_a_key() {
        let mut k = KeyMap::default();
        let b = Binding::parse("B").unwrap();
        assert_eq!(k.add(Command::Mirror, b), [Command::Butterfly]);
        assert!(k.bindings(Command::Butterfly).is_empty());
        assert_eq!(k.bindings(Command::Mirror).len(), 2);
        let json = serde_json::to_string(&k).unwrap();
        assert_eq!(json, r#"{"mirror":["M","B"],"butterfly":[]}"#);
        let back: KeyMap = serde_json::from_str(&json).unwrap();
        assert_eq!(back, k);
        let odd: KeyMap =
            serde_json::from_str(r#"{"mirror":["Q","Nope+1"],"warp":["W"]}"#).unwrap();
        assert_eq!(
            odd.bindings(Command::Mirror),
            [Binding::parse("Q").unwrap()]
        );
        k.remove(Command::Mirror, b);
        assert!(k.is_default(Command::Mirror));
        k.reset_all();
        assert_eq!(k, KeyMap::default());
    }
}
