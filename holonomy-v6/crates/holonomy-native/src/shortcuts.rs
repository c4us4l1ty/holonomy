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

/// Platform-correct label for a chord, e.g. `Ctrl+Shift+Z` or `⌘+Shift+Z`.
///
/// Every surface that advertises a shortcut goes through this, so a rebinding
/// changes the menu row, the search trigger and the Settings list together.
pub fn hint(chord: &str) -> String {
    let command = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let (shift, key) = match chord.strip_prefix("shift+") {
        Some(key) => ("Shift+", key),
        None => ("", chord),
    };
    let key = match key {
        "escape" => "Esc".to_string(),
        "enter" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        other => other.to_uppercase(),
    };
    format!("{command}+{shift}{key}")
}

#[derive(Clone, Default)]
pub struct Shortcuts(pub Vec<(String, String)>);

impl Shortcuts {
    /// `hint` for the chord currently bound to `id`.
    pub fn hint(&self, id: &str) -> String {
        hint(self.binding(id))
    }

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
            return Err("That shortcut is already assigned. Move that action to a free key first, then reassign this one.");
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
        // Anything the dispatcher could otherwise interpret — a catalog default *or* a binding the
        // user moved — is reported as unassigned when only the shift state differs. Both halves
        // matter: dropping the catalog defaults would let a rebound action keep working on its old
        // chord (`translate("z")` after moving undo), and dropping the current bindings would let the
        // vacated key fall through to the document.
        let unshifted = chord.strip_prefix("shift+").unwrap_or(chord);
        if ACTIONS.iter().any(|(id, _, canonical)| {
            let bound = self.binding(id);
            canonical.strip_prefix("shift+").unwrap_or(canonical) == unshifted
                || bound.strip_prefix("shift+").unwrap_or(bound) == unshifted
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

    #[test]
    fn moving_an_action_also_retires_its_old_chord() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.assign("undo", "r").unwrap();
        // The new chord dispatches, the vacated one is swallowed instead of still undoing.
        assert_eq!(shortcuts.translate("r"), "z");
        assert_eq!(shortcuts.translate("z"), "unassigned");
        // Releasing the key must not disturb actions that never moved. Redo's canonical chord keeps
        // its shift, so the dispatcher reads it as "z" with shift held and runs Redo.
        assert_eq!(shortcuts.translate("shift+z"), "shift+z");
        assert_eq!(shortcuts.translate("s"), "s");
        assert_eq!(shortcuts.translate("shift+s"), "unassigned");
    }

    #[test]
    fn a_moved_binding_decides_the_shift_state_not_the_keyboard() {
        let mut shortcuts = Shortcuts::default();
        // Undo moved onto a shifted chord: canonical undo carries no Shift, so a dispatcher
        // that read the physical Shift key would run Redo for it.
        shortcuts.assign("undo", "shift+r").unwrap();
        // Redo moved onto an unshifted chord: canonical redo keeps its Shift.
        shortcuts.assign("redo", "r").unwrap();
        assert_eq!(shortcuts.translate("shift+r"), "z");
        assert_eq!(shortcuts.translate("r"), "shift+z");
    }

    #[test]
    fn hints_follow_the_current_binding_and_the_platform() {
        let mut shortcuts = Shortcuts::default();
        assert!(hint("j").ends_with("+J"));
        assert!(hint("shift+z").ends_with("Shift+Z"));
        assert_eq!(shortcuts.hint("search"), hint("j"));
        shortcuts.assign("search", "k").unwrap();
        assert_eq!(shortcuts.hint("search"), hint("k"));
        assert!(shortcuts.hint("search").ends_with("+K"));
    }
}
