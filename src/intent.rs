//! M-82: before an act, one line on the keys band says what Motus is about to do, in Spanish,
//! for the person in front of the screen ("Motus va a abrir PowerShell").
//!
//! The line follows the band's own rule: no typed text, no window title, no screen content.
//! It holds a tool's kind, a count, or the name of a program Motus opens, cleaned and short.
//! A reading (a capture, a list, an inspection) changes nothing and gives no line. The keys
//! a tool presses are already shown by the band, so a key press gives no line either.

use serde_json::Value;

/// The longest program name the band shows; a longer one is cut.
const NAME_MAX: usize = 32;

/// The line for `tool` called with `arguments`, or `None` when the tool only reads, or when
/// the band already shows what it does.
pub(crate) fn line(tool: &str, arguments: &Value) -> Option<String> {
    let act = match tool {
        "program_start" => format!("abrir {}", program(arguments["name"].as_str())),
        "command_run" => format!("ejecutar {}", program(arguments["program"].as_str())),
        "keyboard_type_text" => {
            let count = arguments["text"]
                .as_str()
                .map_or(0, |text| text.chars().count());
            if count == 1 {
                "escribir 1 carácter".to_owned()
            } else {
                format!("escribir {count} caracteres")
            }
        }
        "keyboard_type_file" => "escribir el contenido de un archivo".to_owned(),
        "mouse_click" => "hacer clic".to_owned(),
        "mouse_double_click" => "hacer doble clic".to_owned(),
        "mouse_drag" => "arrastrar con el ratón".to_owned(),
        "mouse_move" => "mover el puntero".to_owned(),
        "mouse_scroll" => "desplazar la vista".to_owned(),
        "windows_activate" => "traer una ventana al frente".to_owned(),
        "windows_close" => "cerrar una ventana".to_owned(),
        "windows_move" => "mover una ventana".to_owned(),
        "windows_set_state" => "cambiar el tamaño de una ventana".to_owned(),
        "windows_minimize" => "minimizar una ventana".to_owned(),
        "windows_set_topmost" => "dejar una ventana encima de las demás".to_owned(),
        "windows_control_act" => "usar un control de una ventana".to_owned(),
        "clipboard_copy" => "copiar al portapapeles".to_owned(),
        "clipboard_paste" => "pegar".to_owned(),
        "files_apply" => "cambiar archivos".to_owned(),
        "files_rollback" => "deshacer cambios en archivos".to_owned(),
        _ => return None,
    };
    Some(format!("Motus va a {act}"))
}

/// Whether the act opens a window that may cover the band: the line is given a moment on
/// screen before it runs.
pub(crate) fn opens_a_window(tool: &str) -> bool {
    matches!(tool, "program_start" | "command_run")
}

/// How the person knows the program: a known name in plain words, otherwise the file name
/// without its folder or extension, cleaned and short.
fn program(name: Option<&str>) -> String {
    let Some(name) = name else {
        return "un programa".to_owned();
    };
    let file = name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim();
    // The extension of a program, in any case, is not part of the name the person knows.
    let stem = match file.rsplit_once('.') {
        Some((stem, ext))
            if ["exe", "cmd", "bat", "com"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known)) =>
        {
            stem
        }
        _ => file,
    };
    match stem.to_ascii_lowercase().as_str() {
        "powershell" | "pwsh" => "PowerShell".to_owned(),
        "cmd" => "el símbolo del sistema".to_owned(),
        "terminal" | "wt" | "windowsterminal" => "la terminal".to_owned(),
        "notepad" => "el Bloc de notas".to_owned(),
        "explorer" => "el Explorador de archivos".to_owned(),
        "chrome" => "el navegador Chrome".to_owned(),
        "msedge" | "edge" => "el navegador Edge".to_owned(),
        "firefox" => "el navegador Firefox".to_owned(),
        "brave" => "el navegador Brave".to_owned(),
        _ => {
            let clean: String = stem
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
                .take(NAME_MAX)
                .collect();
            let clean = clean.trim();
            if clean.is_empty() {
                "un programa".to_owned()
            } else {
                clean.to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_program_or_a_terminal_is_announced_by_the_name_the_person_knows() {
        for (name, said) in [
            ("powershell", "Motus va a abrir PowerShell"),
            (
                r"C:\Program Files\PowerShell\7\pwsh.exe",
                "Motus va a abrir PowerShell",
            ),
            ("terminal", "Motus va a abrir la terminal"),
            ("cmd.exe", "Motus va a abrir el símbolo del sistema"),
            ("notepad", "Motus va a abrir el Bloc de notas"),
            ("myapp.exe", "Motus va a abrir myapp"),
            ("powershell.exe ", "Motus va a abrir PowerShell"),
            ("PowerShell.Exe", "Motus va a abrir PowerShell"),
            ("tool.bar.EXE", "Motus va a abrir tool.bar"),
            ("run.cmd", "Motus va a abrir run"),
            ("notes.txt", "Motus va a abrir notes.txt"),
        ] {
            assert_eq!(
                line("program_start", &json!({ "name": name })).as_deref(),
                Some(said),
                "{name}"
            );
        }
        assert_eq!(
            line(
                "command_run",
                &json!({ "program": "pwsh", "args": ["-c", "secret"] })
            )
            .as_deref(),
            Some("Motus va a ejecutar PowerShell")
        );
        assert_eq!(
            line("program_start", &json!({})).as_deref(),
            Some("Motus va a abrir un programa")
        );
    }

    #[test]
    fn typed_text_is_never_shown_only_counted() {
        let text = "mi contraseña es esta";
        let said = line("keyboard_type_text", &json!({ "text": text })).unwrap();
        assert_eq!(said, "Motus va a escribir 21 caracteres");
        assert!(!said.contains("contraseña"));
        assert_eq!(
            line("keyboard_type_text", &json!({ "text": "x" })).as_deref(),
            Some("Motus va a escribir 1 carácter")
        );
        assert_eq!(
            line("keyboard_type_text", &json!({ "text": "" })).as_deref(),
            Some("Motus va a escribir 0 caracteres")
        );
    }

    #[test]
    fn a_program_name_made_of_anything_is_cleaned_and_cut() {
        let said = line(
            "program_start",
            &json!({ "name": format!("a\nb\u{1b}[31m{}", "z".repeat(100)) }),
        )
        .unwrap();
        let name = said.strip_prefix("Motus va a abrir ").unwrap();
        assert_eq!(name.chars().count(), NAME_MAX);
        assert!(name.chars().all(|c| !c.is_control()), "{name:?}");
        assert_eq!(
            line("program_start", &json!({ "name": "\n\t" })).as_deref(),
            Some("Motus va a abrir un programa")
        );
    }

    #[test]
    fn readings_and_key_presses_give_no_line() {
        for tool in [
            "status",
            "screen_capture",
            "windows_list",
            "windows_inspect",
            "clipboard_read",
            "wait",
            "keyboard_press_keys",
            "keyboard_hold_keys",
            "motus_execute",
            "an_unknown_tool",
        ] {
            assert_eq!(line(tool, &json!({})), None, "{tool}");
        }
    }

    #[test]
    fn every_act_of_the_policy_has_a_line_or_is_shown_by_the_band() {
        // A tool that changes the desktop and is not in `line` would act unannounced.
        for tool in [
            "mouse_click",
            "mouse_double_click",
            "mouse_drag",
            "mouse_move",
            "mouse_scroll",
            "windows_activate",
            "windows_close",
            "windows_move",
            "windows_set_state",
            "windows_minimize",
            "windows_set_topmost",
            "windows_control_act",
            "clipboard_copy",
            "clipboard_paste",
            "files_apply",
            "files_rollback",
            "keyboard_type_file",
        ] {
            assert!(
                line(tool, &json!({})).is_some_and(|l| l.starts_with("Motus va a ")),
                "{tool}"
            );
        }
        assert!(opens_a_window("program_start") && opens_a_window("command_run"));
        assert!(!opens_a_window("mouse_click"));
    }
}
