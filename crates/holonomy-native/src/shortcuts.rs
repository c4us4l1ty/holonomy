//! One catalog for capture UI, collision checks, persistence and dispatch.
pub const ACTIONS: &[(&str, &str, &str)] = &[
    ("new", "New document", "n"),
    ("open", "Open document", "o"),
    ("settings", "Open / close Settings", ","),
    ("quit", "Close application (save guarded)", "q"),
    ("search", "Search documents", "j"),
    ("save", "Save document", "s"),
    ("undo", "Undo", "z"),
    ("redo", "Redo", "shift+z"),
    ("bold", "Bold", "b"),
    ("italic", "Italic", "i"),
    ("underline", "Underline", "u"),
    ("find", "Find in document", "f"),
    ("history", "Toggle history", "h"),
    ("theme", "Toggle dark mode", "shift+t"),
];

#[derive(Clone, Default)]
pub struct Shortcuts(pub Vec<(String, String)>);

impl Shortcuts {
    pub fn binding(&self, id: &str) -> &str {
        self.0
            .iter()
            .find(|(action, _)| action == id)
            .map(|(_, chord)| chord.as_str())
            .unwrap_or_else(|| {
                ACTIONS
                    .iter()
                    .find(|(action, _, _)| *action == id)
                    .map(|(_, _, chord)| *chord)
                    .unwrap_or("")
            })
    }

    pub fn assign(&mut self, id: &str, chord: &str) -> Result<(), &'static str> {
        let key = chord.strip_prefix("shift+").unwrap_or(chord);
        if !ACTIONS.iter().any(|(action, _, _)| *action == id) {
            return Err("Unknown action.");
        }
        if !(key.len() == 1 && (key.as_bytes()[0].is_ascii_lowercase() || key == ","))
            || ["a", "c", "x", "v", "w", "y"].contains(&key)
        {
            return Err("Use Ctrl/Cmd with a letter or comma. Clipboard, selection, close-window, redo alias and emergency wipe are reserved.");
        }
        if ACTIONS
            .iter()
            .any(|(action, _, _)| *action != id && self.binding(action) == chord)
        {
            return Err("That shortcut is already assigned. Change the other action first.");
        }
        self.0.retain(|(action, _)| action != id);
        self.0.push((id.into(), chord.into()));
        Ok(())
    }

    pub fn translate(&self, chord: &str) -> String {
        if let Some((_, _, canonical)) = ACTIONS.iter().find(|(id, _, _)| self.binding(id) == chord)
        {
            return (*canonical).into();
        }
        if ACTIONS.iter().any(|(_, _, canonical)| {
            canonical.strip_prefix("shift+").unwrap_or(canonical)
                == chord.strip_prefix("shift+").unwrap_or(chord)
        }) {
            return "unassigned".into();
        }
        chord.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remapping_disables_old_chord_and_preserves_defaults() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.assign("save", "shift+s").unwrap();
        assert_eq!(shortcuts.translate("shift+s"), "s");
        assert_eq!(shortcuts.translate("s"), "unassigned");
        assert_eq!(shortcuts.translate("v"), "v");
        assert_eq!(shortcuts.translate("shift+n"), "unassigned");
        assert!(shortcuts.assign("find", "shift+s").is_err());
        for chord in ["v", "shift+c", "escape", "shift+escape", "control+s", "NaN"] {
            assert!(shortcuts.assign("save", chord).is_err());
        }
    }
}
