//! Who decided the act about to run, for the colour of the glow (BACKLOG M-43): the caller itself
//! through a tool (tools), Motus's agent working alone on an objective (agent), or Motus's agent in
//! an operation its caller is talking with (hybrid). An objective runs its loop inside
//! [`run_as_agent`]; every act it awaits runs in the same task and reads the mark from there.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The mode of one act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tools,
    Hybrid,
    Agent,
}

/// The mark of one run of Motus's agent.
#[derive(Debug, Clone, Default)]
pub struct AgentRun {
    /// Set once the caller's first message reached the agent: from then on its acts are hybrid.
    heard: Arc<AtomicBool>,
}

tokio::task_local! {
    static AGENT: AgentRun;
}

/// Runs `work` as Motus's agent: the acts it awaits are agent acts, hybrid once [`heard`] is
/// called inside it.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "only the MCP server runs objectives")
)]
pub async fn run_as_agent<F: Future>(work: F) -> F::Output {
    AGENT.scope(AgentRun::default(), work).await
}

/// Runs `work` on a task of its own, as [`crate::code::to_end`] does, carrying this task's mark: an
/// act the agent awaits stays the agent's on the task that carries it out.
pub async fn to_end<F>(work: F) -> Option<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    match AGENT.try_with(Clone::clone) {
        Ok(run) => crate::code::to_end(AGENT.scope(run, work)).await,
        Err(_) => crate::code::to_end(work).await,
    }
}

/// Inside a run of the agent, notes that the caller's message reached it.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "only the MCP server takes a caller's messages")
)]
pub fn heard() {
    let _ = AGENT.try_with(|run| run.heard.store(true, Ordering::Release));
}

/// The mode of an act that starts now, in this task.
pub fn now() -> Mode {
    AGENT
        .try_with(|run| {
            if run.heard.load(Ordering::Acquire) {
                Mode::Hybrid
            } else {
                Mode::Agent
            }
        })
        .unwrap_or(Mode::Tools)
}

/// What the person reads when an act starts with the glow down (BACKLOG M-44): the act and its
/// mode, in the language of the tray. Never typed text, a window title or screen content.
pub fn act_sentence(kind: &str, mode: Mode) -> String {
    let act = match kind {
        "mouse_move" => "Mover el puntero",
        "mouse_click" => "Clic",
        "mouse_double_click" => "Doble clic",
        "mouse_scroll" => "Desplazar",
        "mouse_drag" => "Arrastrar",
        "keyboard_type_text" => "Escribir texto",
        "keyboard_press_keys" => "Pulsar teclas",
        "keyboard_hold_keys" => "Mantener teclas pulsadas",
        "windows_activate" => "Traer una ventana al frente",
        "windows_minimize" => "Minimizar una ventana",
        "windows_set_state" => "Cambiar el tamaño de una ventana",
        "windows_move" => "Mover una ventana",
        "windows_close" => "Cerrar una ventana",
        "windows_control_act" => "Actuar sobre un control",
        "windows_set_topmost" => "Fijar una ventana encima",
        "clipboard_paste" => "Pegar",
        _ => "Actuar en el escritorio",
    };
    let mode = match mode {
        Mode::Tools => "modo herramientas",
        Mode::Hybrid => "modo híbrido",
        Mode::Agent => "modo agente",
    };
    format!("{act} · {mode}")
}

/// The glow's colour for each mode, as `config.toml` gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glow {
    pub tools: win32::border::Rgb,
    pub hybrid: win32::border::Rgb,
    pub agent: win32::border::Rgb,
}

impl Default for Glow {
    fn default() -> Self {
        Self::of(&crate::config::Indicator::default())
    }
}

impl Glow {
    /// The colours of the indicator settings; one that is not a colour has already been replaced
    /// by its default when the configuration was read, and falls back to blue here only if not.
    pub fn of(indicator: &crate::config::Indicator) -> Self {
        let read = |text: &str| crate::config::rgb(text).unwrap_or(win32::border::TOOLS_GLOW);
        Self {
            tools: read(&indicator.colour_tools),
            hybrid: read(&indicator.colour_hybrid),
            agent: read(&indicator.colour_agent),
        }
    }

    /// The colour of an act in `mode`.
    pub fn of_mode(&self, mode: Mode) -> win32::border::Rgb {
        match mode {
            Mode::Tools => self.tools,
            Mode::Hybrid => self.hybrid,
            Mode::Agent => self.agent,
        }
    }
}

/// How long without an act before the next one is announced again.
pub const NOTICE_QUIET: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Which acts are announced: the first of a run of acts, and the first after the mode changes.
/// A run lasts while acts follow each other within [`NOTICE_QUIET`]. A notice per act covered
/// the screen in the captures taken right after each act (Planchet, 2026-12-11, 0.2.0).
#[derive(Debug, Default)]
pub struct NoticeGate {
    last: Option<(Mode, std::time::Instant)>,
}

impl NoticeGate {
    /// Records an act in `mode` at `at`; true when it is to be announced.
    pub fn act(&mut self, mode: Mode, at: std::time::Instant) -> bool {
        let due = match self.last {
            None => true,
            Some((before, then)) => {
                before != mode || at.saturating_duration_since(then) >= NOTICE_QUIET
            }
        };
        self.last = Some((mode, at));
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_of_acts_is_announced_once_and_again_on_a_new_mode_or_after_the_quiet() {
        let start = std::time::Instant::now();
        let second = std::time::Duration::from_secs(1);
        let mut gate = NoticeGate::default();
        assert!(gate.act(Mode::Tools, start), "the first act");
        assert!(!gate.act(Mode::Tools, start + second), "the same run");
        // Each act keeps the run going: one just under the quiet after the last act is still in it.
        let last = start + second;
        assert!(!gate.act(Mode::Tools, last + NOTICE_QUIET - second));
        let last = last + NOTICE_QUIET - second;
        assert!(gate.act(Mode::Agent, last + second), "the mode changed");
        assert!(gate.act(Mode::Tools, last + second * 2), "and back");
        let last = last + second * 2;
        assert!(
            gate.act(Mode::Tools, last + NOTICE_QUIET),
            "the quiet, exactly"
        );
        // A clock reading earlier than the last act is no quiet.
        assert!(!gate.act(Mode::Tools, start));
    }

    #[tokio::test]
    async fn an_act_is_tools_outside_a_run_agent_inside_and_hybrid_once_the_caller_spoke() {
        assert_eq!(now(), Mode::Tools);
        heard();
        assert_eq!(now(), Mode::Tools, "outside a run nothing is marked");
        let inside = run_as_agent(async {
            let before = now();
            // An act awaited deeper in the same task reads the same mark.
            let nested = async { now() }.await;
            heard();
            (before, nested, now())
        })
        .await;
        assert_eq!(inside, (Mode::Agent, Mode::Agent, Mode::Hybrid));
        assert_eq!(now(), Mode::Tools, "the mark ends with the run");
        // An act carried out on a task of its own keeps the mark, and the caller's message as well.
        let spawned = run_as_agent(async {
            let agent = to_end(async { now() }).await;
            heard();
            (agent, to_end(async { now() }).await)
        })
        .await;
        assert_eq!(spawned, (Some(Mode::Agent), Some(Mode::Hybrid)));
        assert_eq!(to_end(async { now() }).await, Some(Mode::Tools));
        // A second run starts alone again.
        assert_eq!(run_as_agent(async { now() }).await, Mode::Agent);
    }

    #[test]
    fn the_notice_names_the_act_and_its_mode_and_nothing_else() {
        assert_eq!(
            act_sentence("mouse_click", Mode::Tools),
            "Clic · modo herramientas"
        );
        assert_eq!(
            act_sentence("windows_set_state", Mode::Hybrid),
            "Cambiar el tamaño de una ventana · modo híbrido"
        );
        assert_eq!(
            act_sentence("keyboard_type_text", Mode::Agent),
            "Escribir texto · modo agente"
        );
        assert_eq!(
            act_sentence("", Mode::Agent),
            "Actuar en el escritorio · modo agente"
        );
    }

    #[test]
    fn each_mode_has_its_colour_from_the_settings() {
        let glow = Glow::default();
        assert_eq!(glow.of_mode(Mode::Tools), [0x00, 0x72, 0xB2]);
        assert_eq!(glow.of_mode(Mode::Hybrid), [0xE6, 0x9F, 0x00]);
        assert_eq!(glow.of_mode(Mode::Agent), [0xCC, 0x79, 0xA7]);
        let mine = crate::config::Indicator {
            colour_agent: "#010203".into(),
            ..crate::config::Indicator::default()
        };
        assert_eq!(Glow::of(&mine).of_mode(Mode::Agent), [1, 2, 3]);
    }
}
