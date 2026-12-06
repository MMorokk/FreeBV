//! Every command the app knows, by string id.
//!
//! Built-in commands wrap [`Command`] (their keys stay remappable in
//! `keys.rs`); their ids are the names the settings file already uses
//! (`zoom_in`, `clear_selection`, ...). Added commands get ids like
//! `"<plugin>/<name>"`; running one emits
//! [`AppEvent::CommandInvoked`](super::AppEvent::CommandInvoked).

use std::borrow::Cow;

use crate::keys::Command;

/// One command.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandInfo {
    pub id: Cow<'static, str>,
    pub label: Cow<'static, str>,
    /// Can run with no board open.
    pub without_board: bool,
    /// The built-in command, if it is one.
    pub builtin: Option<Command>,
}

/// Registering a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// Built-in ids cannot be replaced.
    Builtin(String),
    /// Ids are non-empty, lower case ASCII letters, digits, `_`, `-`, `/`.
    BadId(String),
}

/// All commands, built-in first, in a stable order.
#[derive(Debug, Clone)]
pub struct CommandRegistry {
    list: Vec<CommandInfo>,
}

impl Default for CommandRegistry {
    fn default() -> Self {
        CommandRegistry::with_builtins()
    }
}

/// `ZoomIn` -> `zoom_in`, matching `#[serde(rename_all = "snake_case")]`.
fn snake(name: &str) -> String {
    let mut s = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                s.push('_');
            }
            s.push(c.to_ascii_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-/".contains(&b))
}

impl CommandRegistry {
    pub fn with_builtins() -> CommandRegistry {
        let list = Command::ALL
            .iter()
            .map(|&c| CommandInfo {
                id: Cow::Owned(snake(&format!("{c:?}"))),
                label: Cow::Borrowed(c.label()),
                without_board: c.without_board(),
                builtin: Some(c),
            })
            .collect();
        CommandRegistry { list }
    }

    /// Adds a command, or replaces an added one with the same id.
    pub fn register(&mut self, info: CommandInfo) -> Result<(), RegisterError> {
        if !valid_id(&info.id) {
            return Err(RegisterError::BadId(info.id.into_owned()));
        }
        match self.list.iter().position(|c| c.id == info.id) {
            Some(i) if self.list[i].builtin.is_some() => {
                Err(RegisterError::Builtin(info.id.into_owned()))
            }
            Some(i) => {
                self.list[i] = CommandInfo {
                    builtin: None,
                    ..info
                };
                Ok(())
            }
            None => {
                self.list.push(CommandInfo {
                    builtin: None,
                    ..info
                });
                Ok(())
            }
        }
    }

    /// Removes an added command. Built-ins stay.
    pub fn unregister(&mut self, id: &str) {
        self.list.retain(|c| c.builtin.is_some() || c.id != id);
    }

    pub fn get(&self, id: &str) -> Option<&CommandInfo> {
        self.list.iter().find(|c| c.id == id)
    }

    /// The id of a built-in command.
    pub fn id_of(&self, cmd: Command) -> &str {
        (self.list.iter())
            .find(|c| c.builtin == Some(cmd))
            .map(|c| c.id.as_ref())
            .unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = &CommandInfo> {
        self.list.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_ids_match_the_settings_names() {
        let r = CommandRegistry::with_builtins();
        for c in Command::ALL {
            let serde_name = serde_json::to_value(c).unwrap();
            assert_eq!(r.id_of(c), serde_name.as_str().unwrap());
            assert_eq!(r.get(r.id_of(c)).unwrap().builtin, Some(c));
        }
    }

    #[test]
    fn added_commands() {
        let mut r = CommandRegistry::with_builtins();
        let info = |id: &'static str| CommandInfo {
            id: id.into(),
            label: "Test".into(),
            without_board: true,
            builtin: None,
        };
        assert!(r.register(info("example/hello")).is_ok());
        assert!(r.get("example/hello").is_some());
        assert_eq!(
            r.register(info("zoom_in")),
            Err(RegisterError::Builtin("zoom_in".into()))
        );
        assert!(matches!(
            r.register(info("Bad Id")),
            Err(RegisterError::BadId(_))
        ));
        r.unregister("example/hello");
        r.unregister("zoom_in");
        assert!(r.get("example/hello").is_none());
        assert!(r.get("zoom_in").is_some());
    }
}
