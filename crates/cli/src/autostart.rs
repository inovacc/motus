//! `motus autostart`: whether Motus starts when the person signs in to Windows, as `<this program>
//! run`, through the user's `Run` key (no administrator rights). Without it, a restart of the
//! machine leaves MCP clients without the Motus they reach on 127.0.0.1.

use win32::autostart::{RUN_KEY, VALUE, command_for, get, remove, set};

use crate::commands::AutostartAction;

/// What the setting says, against the program that answers: on for this program, on for another
/// one, or off.
pub fn describe(stored: Option<&str>, mine: &str) -> String {
    match stored {
        None => "autostart  off: Motus does not start when you sign in (motus autostart on)".into(),
        Some(command) if command.eq_ignore_ascii_case(mine) => {
            format!("autostart  on: {command}")
        }
        Some(command) => format!(
            "autostart  on, for another program: {command} (motus autostart on makes it this one: {mine})"
        ),
    }
}

pub fn autostart(out: motus::Lines, action: Option<AutostartAction>) -> motus::Outcome {
    let exe = std::env::current_exe().map_err(|e| format!("this program's path: {e}"))?;
    let mine = command_for(&exe);
    match action.unwrap_or(AutostartAction::Status) {
        AutostartAction::On => {
            set(RUN_KEY, VALUE, &mine).map_err(|e| e.to_string())?;
            out(&describe(Some(&mine), &mine));
        }
        AutostartAction::Off => {
            let was = remove(RUN_KEY, VALUE).map_err(|e| e.to_string())?;
            out(if was {
                "autostart  off: removed"
            } else {
                "autostart  off: it was not on"
            });
        }
        AutostartAction::Status => {
            let stored = get(RUN_KEY, VALUE).map_err(|e| e.to_string())?;
            out(&describe(stored.as_deref(), &mine));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn the_status_says_off_on_for_this_program_or_on_for_another() {
        let mine = r#""C:\Motus\motus.exe" run"#;
        assert!(describe(None, mine).starts_with("autostart  off"));
        assert_eq!(describe(Some(mine), mine), format!("autostart  on: {mine}"));
        assert_eq!(
            describe(Some(&mine.to_uppercase()), mine),
            format!("autostart  on: {}", mine.to_uppercase()),
            "a path differs only in case on Windows"
        );
        let other = describe(Some(r#""D:\old\motus.exe" run"#), mine);
        assert!(
            other.starts_with("autostart  on, for another program"),
            "{other}"
        );
    }
}
