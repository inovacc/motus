//! The MCP tools. Each tool states intent (where to click, what to type); how it is carried
//! out — the path, the timing, stopping for the person — belongs to [`Desktop`], and what the
//! tool does belongs to `crate::tools`: a `#[tool]` method here only names the tool, publishes
//! its schema and hands over to the same gate and the same body that
//! `EngineHandle::call` runs.
//!
//! Tool names use underscores (`mouse_click`) rather than the dotted `motus.mouse.click` of the
//! design: Claude's tool-name grammar is `[a-zA-Z0-9_-]{1,64}`, and Claude Code exposes them
//! as `mcp__motus__mouse_click`.

use std::sync::Arc;

use base64::Engine;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData as McpError, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use win32::input::Button;

use crate::Caller;
use crate::tools::{self, ToolOutcome, Tools};

const INSTRUCTIONS: &str = "Motus controls this Windows desktop for you. Work in a loop: \
screen_capture (or windows_list) to see the desktop, pick a target in SCREEN coordinates \
(convert from an image with the capture's `to_screen` rule), act with mouse_click / \
keyboard_type_text, then screen_capture again to confirm the effect: a 'completed' status \
means the input was delivered, not that the UI did what you meant. When the person touches \
the keyboard or mouse Motus stops the current action and refuses new ones until they have \
been idle for the configured period (60 s by default); do not retry in a tight loop — check \
status, call wait, re-observe, and never repeat a partial or interrupted action without looking \
at the screen first.";

/// One MCP session. `session` names it in the step history and in its rate-limit bucket:
/// `stdio`, or `http:` and 8 hex digits for each HTTP session.
#[derive(Clone)]
pub struct MotusMcp {
    tools: Arc<Tools>,
    session: String,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WindowsListArgs {
    /// Only windows whose title contains this text (case-insensitive).
    pub title_contains: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CaptureArgs {
    /// Capture this window (an `id` from windows_list). Pixels covering it are captured too.
    pub window: Option<i64>,
    /// Capture this rectangle, in screen coordinates. Ignored when `window` is given.
    pub region: Option<Region>,
    /// Longest side of the returned image in pixels (default 1568, 256..=4096).
    pub max_side: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PointArgs {
    /// Screen x: physical pixels of the virtual desktop.
    pub x: i32,
    /// Screen y: physical pixels of the virtual desktop.
    pub y: i32,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ButtonArg {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClickArgs {
    /// Screen x: physical pixels of the virtual desktop.
    pub x: i32,
    /// Screen y: physical pixels of the virtual desktop.
    pub y: i32,
    /// Which button (default left).
    pub button: Option<ButtonArg>,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TypeArgs {
    /// The exact text to type into the focused control. `\n` presses Enter.
    pub text: String,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TypeFileArgs {
    /// Absolute path of a UTF-8 text file of at most 64 KiB on this computer. Line breaks press
    /// Enter, tabs press Tab.
    pub path: String,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ScrollArgs {
    /// Screen x where the wheel turns (physical pixels of the virtual desktop).
    pub x: i32,
    /// Screen y where the wheel turns.
    pub y: i32,
    /// Vertical notches: positive scrolls up, negative down (at most 50 either way).
    pub dy: i32,
    /// Horizontal notches: positive scrolls right (default 0).
    pub dx: Option<i32>,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DragArgs {
    pub from_x: i32,
    pub from_y: i32,
    pub to_x: i32,
    pub to_y: i32,
    /// Which button is held (default left).
    pub button: Option<ButtonArg>,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct KeysArgs {
    /// A key or combination joined by '+': "enter", "ctrl+s", "shift+tab", "alt+f4",
    /// "ctrl+shift+t". The Windows key is not available.
    pub keys: String,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WaitArgs {
    /// Milliseconds to wait, at most 120000.
    pub ms: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OperationArgs {
    /// An operation_id from an earlier action; omit for the 10 most recent.
    pub operation_id: Option<String>,
}

pub(crate) fn button(b: Option<ButtonArg>) -> Button {
    match b {
        Some(ButtonArg::Right) => Button::Right,
        Some(ButtonArg::Middle) => Button::Middle,
        _ => Button::Left,
    }
}

/// An MCP result for a capture: the image block then the text block, or an error whose text
/// is the refusal or failure as JSON.
fn capture_result(outcome: &ToolOutcome) -> CallToolResult {
    if outcome.is_error {
        return CallToolResult::error(vec![ContentBlock::text(outcome.text())]);
    }
    let mut blocks = Vec::with_capacity(2);
    if let Some(png) = &outcome.png {
        blocks.push(ContentBlock::image(
            base64::engine::general_purpose::STANDARD.encode(png),
            "image/png",
        ));
    }
    blocks.push(ContentBlock::text(outcome.text()));
    CallToolResult::success(blocks)
}

#[tool_router(vis = "pub(crate)")]
impl MotusMcp {
    pub fn new(tools: Arc<Tools>, session: String) -> Self {
        Self {
            tools,
            session,
            tool_router: Self::tool_router(),
        }
    }

    fn caller(&self) -> Caller {
        Caller::Local {
            session: self.session.clone(),
        }
    }

    #[tool(
        description = "Motus's state: whether agent actions are accepted now (available, \
        paused_by_human with the seconds left, session_locked, emergency_stop), the virtual \
        desktop's bounds, the pointer position and the latest operations."
    )]
    async fn status(&self) -> String {
        self.tools
            .gated("status", &self.caller(), |d, c| async move {
                tools::status(&d, &c).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Visible top-level windows, topmost first: id, title, class, process, \
        bounds in screen coordinates, minimized, foreground."
    )]
    async fn windows_list(&self, Parameters(args): Parameters<WindowsListArgs>) -> String {
        self.tools
            .gated("windows_list", &self.caller(), |_, _| async move {
                tools::windows_list(args).await
            })
            .await
            .text()
    }

    #[tool(
        description = "A screenshot of the whole desktop, one window, or a region, as a PNG \
        image plus metadata. The image may be scaled down: convert an image pixel (ix, iy) to \
        screen coordinates with x = area.x + ix * scale, y = area.y + iy * scale."
    )]
    async fn screen_capture(
        &self,
        Parameters(args): Parameters<CaptureArgs>,
    ) -> Result<CallToolResult, McpError> {
        let outcome = self
            .tools
            .gated("screen_capture", &self.caller(), |d, c| async move {
                tools::screen_capture(&d, &c, args).await
            })
            .await;
        Ok(capture_result(&outcome))
    }

    #[tool(
        description = "Move the pointer to screen (x, y) along a natural path. Refused while \
        the person is using the computer."
    )]
    async fn mouse_move(&self, Parameters(p): Parameters<PointArgs>) -> String {
        self.tools
            .gated("mouse_move", &self.caller(), |d, c| async move {
                tools::mouse_move(&d, &c, p).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Move to screen (x, y) and click. The click is not sent if the person \
        moves the mouse or types first; the result's status says what was delivered."
    )]
    async fn mouse_click(&self, Parameters(p): Parameters<ClickArgs>) -> String {
        self.tools
            .gated("mouse_click", &self.caller(), |d, c| async move {
                tools::mouse_click(&d, &c, p, 1).await
            })
            .await
            .text()
    }

    #[tool(description = "Move to screen (x, y) and double-click.")]
    async fn mouse_double_click(&self, Parameters(p): Parameters<ClickArgs>) -> String {
        self.tools
            .gated("mouse_double_click", &self.caller(), |d, c| async move {
                tools::mouse_click(&d, &c, p, 2).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Type text into the focused control, exactly as given, at a human \
        rhythm. Stops at once if the person touches the keyboard or mouse; a partial result \
        reports how many characters were typed. When the focused control exposes its text, \
        verification says whether it now holds exactly what was typed."
    )]
    async fn keyboard_type_text(&self, Parameters(t): Parameters<TypeArgs>) -> String {
        self.tools
            .gated("keyboard_type_text", &self.caller(), |d, c| async move {
                tools::keyboard_type_text(&d, &c, t).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Read a text file on this computer and type its content into the \
        focused control, exactly as keyboard_type_text would (human rhythm, stops when the \
        person touches the keyboard or mouse, read back when the control exposes its text). \
        The path must be absolute; UTF-8 text up to 64 KiB. The file's content is never put \
        in the report: it carries the path, the size and the characters typed."
    )]
    async fn keyboard_type_file(&self, Parameters(f): Parameters<TypeFileArgs>) -> String {
        self.tools
            .gated("keyboard_type_file", &self.caller(), |d, c| async move {
                tools::keyboard_type_file(&d, &c, f).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Move to screen (x, y) and turn the mouse wheel: dy notches vertically \
        (positive up), optional dx horizontally (positive right). Human pacing in bursts; \
        stops if the person touches the mouse or keyboard."
    )]
    async fn mouse_scroll(&self, Parameters(s): Parameters<ScrollArgs>) -> String {
        self.tools
            .gated("mouse_scroll", &self.caller(), |d, c| async move {
                tools::mouse_scroll(&d, &c, s).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Press a button at (from_x, from_y), move there to (to_x, to_y) with \
        human motion and release. The button is always released, even when interrupted."
    )]
    async fn mouse_drag(&self, Parameters(d): Parameters<DragArgs>) -> String {
        self.tools
            .gated("mouse_drag", &self.caller(), |desktop, c| async move {
                tools::mouse_drag(&desktop, &c, d).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Press a key or a combination in the focused window, e.g. \"enter\", \
        \"ctrl+s\", \"shift+tab\". Modifiers go down in order and come up in reverse. The \
        Windows key, Ctrl+Shift+Esc and Ctrl+Alt+Delete are refused."
    )]
    async fn keyboard_press_keys(&self, Parameters(k): Parameters<KeysArgs>) -> String {
        self.tools
            .gated("keyboard_press_keys", &self.caller(), |d, c| async move {
                tools::keyboard_press_keys(&d, &c, k).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Let time pass without touching the desktop: no pointer motion, no \
        input, no recording. Use it while an application finishes something or while Motus \
        is paused_by_human, then capture again; never move the pointer or call the network \
        to pass time. At most 120000 ms per call. Ends early only on the emergency stop. \
        Returns elapsed_ms, ended_by (elapsed or emergency_stop) and the state at the end."
    )]
    async fn wait(&self, Parameters(w): Parameters<WaitArgs>) -> String {
        self.tools
            .gated("wait", &self.caller(), |d, _| async move {
                tools::wait(&d, w).await
            })
            .await
            .text()
    }

    #[tool(
        description = "The report of an earlier operation by operation_id, or the 10 most \
        recent. Use it after a lost response instead of repeating the action."
    )]
    async fn actions_status(&self, Parameters(a): Parameters<OperationArgs>) -> String {
        self.tools
            .gated("actions_status", &self.caller(), |d, c| async move {
                tools::actions_status(&d, &c, a).await
            })
            .await
            .text()
    }

    #[tool(
        description = "Read the latest sanitized desktop-action steps, with local screen-recording paths when available. Typed text contents are never included."
    )]
    async fn actions_history(&self) -> String {
        self.tools
            .gated("actions_history", &self.caller(), |d, c| async move {
                tools::actions_history(&d, &c).await
            })
            .await
            .text()
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for MotusMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("motus", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_default_to_left() {
        assert_eq!(button(None), Button::Left);
        assert_eq!(button(Some(ButtonArg::Right)), Button::Right);
        assert_eq!(button(Some(ButtonArg::Middle)), Button::Middle);
    }

    #[test]
    fn a_capture_that_was_refused_is_an_error_result_with_the_value_as_text() {
        let outcome = ToolOutcome {
            report: serde_json::json!({ "action": "screen_capture", "status": "refused", "code": "emergency_stop" }),
            png: None,
            is_error: true,
        };
        let result = capture_result(&outcome);
        assert_eq!(result.is_error, Some(true));
        assert_eq!(result.content.len(), 1);
    }

    #[test]
    fn a_taken_capture_is_the_image_block_then_the_text_block() {
        let outcome = ToolOutcome {
            report: serde_json::json!({ "snapshot_id": "x" }),
            png: Some(vec![1, 2, 3]),
            is_error: false,
        };
        let result = capture_result(&outcome);
        assert_ne!(result.is_error, Some(true));
        assert_eq!(result.content.len(), 2);
    }
}
