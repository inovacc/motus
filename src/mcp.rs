//! The MCP tools. Each tool states intent (where to click, what to type); how it is carried
//! out — the path, the timing, stopping for the person — belongs to [`Desktop`].
//!
//! Tool names use underscores (`mouse_click`) rather than the dotted `motus.mouse.click` of the
//! design: Claude's tool-name grammar is `[a-zA-Z0-9_-]{1,64}`, and Claude Code exposes them
//! as `mcp__motus__mouse_click`.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData as McpError, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};
use win32::input::Button;

use crate::around::{self, CaptureMode};
use crate::desktop::{Action, Desktop, describe, new_id};
use crate::image;

const INSTRUCTIONS: &str = "Motus controls this Windows desktop for you. Work in a loop: \
screen_capture (or windows_list) to see the desktop, pick a target in SCREEN coordinates \
(convert from an image with the capture's `to_screen` rule), act with mouse_click / \
keyboard_type_text, then screen_capture again to confirm the effect: a 'completed' status \
means the input was delivered, not that the UI did what you meant. When the person touches \
the keyboard or mouse Motus stops the current action and refuses new ones until they have \
been idle for the configured period (60 s by default); do not retry in a tight loop — check \
status, wait, re-observe, and never repeat a partial or interrupted action without looking \
at the screen first. When Motus is configured to capture around actions (status shows \
`capture`), or a call passes `capture`, the result carries a labelled screenshot of the \
monitor acted on after each completed action (and before it with before_after); a stopped \
or refused action returns no after image.";

/// Claude's recommended longest image side; larger images are scaled down by the client.
const DEFAULT_MAX_SIDE: u32 = 1568;

#[derive(Clone)]
pub struct MotusMcp {
    desktop: Arc<Desktop>,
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
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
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
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TypeArgs {
    /// The exact text to type into the focused control. `\n` presses Enter.
    pub text: String,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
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
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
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
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct KeysArgs {
    /// A key or combination joined by '+': "enter", "ctrl+s", "shift+tab", "alt+f4",
    /// "ctrl+shift+t". The Windows key is not available.
    pub keys: String,
    /// Optional idempotency key (1-128 visible ASCII). Sending the same key again returns the
    /// earlier report marked `replayed` instead of acting twice; keys survive a restart.
    pub idempotency_key: Option<String>,
    /// Screenshots for this call: `none`, `after` or `before_after`. Omit to follow Motus's
    /// `[capture]` configuration.
    pub capture: Option<CaptureMode>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OperationArgs {
    /// An operation_id from an earlier action; omit for the 10 most recent.
    pub operation_id: Option<String>,
}

fn button(b: Option<ButtonArg>) -> Button {
    match b {
        Some(ButtonArg::Right) => Button::Right,
        Some(ButtonArg::Middle) => Button::Middle,
        _ => Button::Left,
    }
}

fn to_text(v: &impl serde::Serialize) -> String {
    serde_json::to_string_pretty(v)
        .unwrap_or_else(|e| json!({ "error": e.to_string() }).to_string())
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

#[tool_router]
impl MotusMcp {
    pub fn new(desktop: Arc<Desktop>) -> Self {
        Self {
            desktop,
            tool_router: Self::tool_router(),
        }
    }

    /// Runs one action with the screenshots the configuration and the call's `capture` ask for.
    /// The report comes first, then each capture as a label (text) and its image, in order
    /// before, after. A capture that fails is reported in its label; it never fails the action.
    async fn act(
        &self,
        action: Action,
        key: Option<String>,
        mode: Option<CaptureMode>,
    ) -> CallToolResult {
        let config = self.desktop.capture_config();
        let plan = around::plan(config, mode);
        let max_side = config.max_side;
        let area = action.monitor();
        let before = if plan.before {
            Some(snap(area, max_side).await)
        } else {
            None
        };
        let report = self.desktop.run(action, key).await;
        // A replayed report did nothing this time, so it has no new "after" to show.
        let completed = report.get("status").and_then(Value::as_str) == Some("completed")
            && report.get("replayed").is_none();
        let after = if around::take_after(plan, completed) {
            Some(snap(area, max_side).await)
        } else {
            None
        };
        let operation_id = report
            .get("operation_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mut blocks = vec![ContentBlock::text(to_text(&report))];
        let mut attached = Vec::new();
        for (name, shot) in [("before", before), ("after", after)] {
            let Some(shot) = shot else { continue };
            match shot {
                Ok((png, meta)) => {
                    blocks.push(ContentBlock::text(to_text(&json!({
                        "capture": name,
                        "of_operation": operation_id,
                        "meta": meta,
                    }))));
                    blocks.push(ContentBlock::image(
                        base64::engine::general_purpose::STANDARD.encode(png),
                        "image/png",
                    ));
                    attached.push(name);
                }
                Err(why) => blocks.push(ContentBlock::text(to_text(&json!({
                    "capture": name,
                    "of_operation": operation_id,
                    "error": why,
                })))),
            }
        }
        if !attached.is_empty() {
            self.desktop.note_capture(&operation_id, &attached);
        }
        CallToolResult::success(blocks)
    }

    #[tool(
        description = "Motus's state: whether agent actions are accepted now (available, \
        paused_by_human with the seconds left, session_locked, emergency_stop), the virtual \
        desktop's bounds, the pointer position and the latest operations."
    )]
    async fn status(&self) -> String {
        let state = self.desktop.state();
        let screen = win32::virtual_screen();
        to_text(&json!({
            "version": env!("CARGO_PKG_VERSION"),
            "automation": state,
            "summary": describe(&state),
            "virtual_screen": { "x": screen.x, "y": screen.y, "width": screen.width, "height": screen.height },
            "pointer": win32::input::cursor_pos().ok().map(|p| [p.0, p.1]),
            "idle_jiggle": self.desktop.jiggle_config().map(|j| json!({
                "after_seconds": j.after_ms / 1000,
                "pixels": j.pixels,
                "count": self.desktop.jiggles(),
            })),
            "action_border": self.desktop.border_status().map(|excluded| json!({
                "shown": "around the monitor being acted on, while an action runs",
                "excluded_from_capture": excluded,
            })),
            "capture": {
                "after_success": self.desktop.capture_config().after_success,
                "before_after": self.desktop.capture_config().before_after,
                "max_side": self.desktop.capture_config().max_side,
            },
            "coordinate_space": "physical pixels of the virtual desktop",
            "recent_operations": self.desktop.recent_reports(5),
        }))
    }

    #[tool(
        description = "Visible top-level windows, topmost first: id, title, class, process, \
        bounds in screen coordinates, minimized, foreground."
    )]
    async fn windows_list(&self, Parameters(args): Parameters<WindowsListArgs>) -> String {
        let listed = tokio::task::spawn_blocking(win32::window::list_windows).await;
        let windows = match listed {
            Ok(Ok(w)) => w,
            Ok(Err(e)) => return to_text(&json!({ "error": e.to_string() })),
            Err(e) => return to_text(&json!({ "error": e.to_string() })),
        };
        let needle = args.title_contains.map(|t| t.to_lowercase());
        let rows: Vec<Value> = windows
            .into_iter()
            .filter(|w| needle.as_ref().is_none_or(|n| w.title.to_lowercase().contains(n)))
            .map(|w| {
                json!({
                    "id": w.id.0,
                    "title": w.title,
                    "class": w.class,
                    "process": w.process,
                    "pid": w.pid,
                    "bounds": { "x": w.bounds.x, "y": w.bounds.y, "width": w.bounds.width, "height": w.bounds.height },
                    "minimized": w.minimized,
                    "foreground": w.foreground,
                })
            })
            .collect();
        to_text(&json!({ "windows": rows }))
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
        let max_side = args.max_side.unwrap_or(DEFAULT_MAX_SIDE).clamp(256, 4096);
        let done =
            tokio::task::spawn_blocking(move || capture(args.window, args.region, max_side)).await;
        match done {
            Ok(Ok((png, meta))) => Ok(CallToolResult::success(vec![
                ContentBlock::image(
                    base64::engine::general_purpose::STANDARD.encode(png),
                    "image/png",
                ),
                ContentBlock::text(to_text(&meta)),
            ])),
            Ok(Err(why)) => Ok(CallToolResult::error(vec![ContentBlock::text(why)])),
            Err(e) => Ok(CallToolResult::error(vec![ContentBlock::text(
                e.to_string(),
            )])),
        }
    }

    #[tool(
        description = "Move the pointer to screen (x, y) along a natural path. Refused while \
        the person is using the computer."
    )]
    async fn mouse_move(
        &self,
        Parameters(p): Parameters<PointArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Move { x: p.x, y: p.y };
        Ok(self.act(action, p.idempotency_key, p.capture).await)
    }

    #[tool(
        description = "Move to screen (x, y) and click. The click is not sent if the person \
        moves the mouse or types first; the result's status says what was delivered."
    )]
    async fn mouse_click(
        &self,
        Parameters(p): Parameters<ClickArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Click {
            x: p.x,
            y: p.y,
            button: button(p.button),
            clicks: 1,
        };
        Ok(self.act(action, p.idempotency_key, p.capture).await)
    }

    #[tool(description = "Move to screen (x, y) and double-click.")]
    async fn mouse_double_click(
        &self,
        Parameters(p): Parameters<ClickArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Click {
            x: p.x,
            y: p.y,
            button: button(p.button),
            clicks: 2,
        };
        Ok(self.act(action, p.idempotency_key, p.capture).await)
    }

    #[tool(
        description = "Type text into the focused control, exactly as given, at a human \
        rhythm. Stops at once if the person touches the keyboard or mouse; a partial result \
        reports how many characters were typed. When the focused control exposes its text, \
        verification says whether it now holds exactly what was typed."
    )]
    async fn keyboard_type_text(
        &self,
        Parameters(t): Parameters<TypeArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Type { text: t.text };
        Ok(self.act(action, t.idempotency_key, t.capture).await)
    }

    #[tool(
        description = "Move to screen (x, y) and turn the mouse wheel: dy notches vertically \
        (positive up), optional dx horizontally (positive right). Human pacing in bursts; \
        stops if the person touches the mouse or keyboard."
    )]
    async fn mouse_scroll(
        &self,
        Parameters(s): Parameters<ScrollArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Scroll {
            x: s.x,
            y: s.y,
            dx: s.dx.unwrap_or(0),
            dy: s.dy,
        };
        Ok(self.act(action, s.idempotency_key, s.capture).await)
    }

    #[tool(
        description = "Press a button at (from_x, from_y), move there to (to_x, to_y) with \
        human motion and release. The button is always released, even when interrupted."
    )]
    async fn mouse_drag(
        &self,
        Parameters(d): Parameters<DragArgs>,
    ) -> Result<CallToolResult, McpError> {
        let action = Action::Drag {
            from: (d.from_x, d.from_y),
            to: (d.to_x, d.to_y),
            button: button(d.button),
        };
        Ok(self.act(action, d.idempotency_key, d.capture).await)
    }

    #[tool(
        description = "Press a key or a combination in the focused window, e.g. \"enter\", \
        \"ctrl+s\", \"shift+tab\". Modifiers go down in order and come up in reverse. The \
        Windows key, Ctrl+Shift+Esc and Ctrl+Alt+Delete are refused."
    )]
    async fn keyboard_press_keys(
        &self,
        Parameters(k): Parameters<KeysArgs>,
    ) -> Result<CallToolResult, McpError> {
        Ok(match crate::keys::parse(&k.keys) {
            Ok(combo) => {
                self.act(Action::Keys { combo }, k.idempotency_key, k.capture)
                    .await
            }
            Err(e) => CallToolResult::success(vec![ContentBlock::text(to_text(&json!({
                "action": "keyboard_press_keys",
                "status": "refused",
                "detail": e,
            })))]),
        })
    }

    #[tool(
        description = "The report of an earlier operation by operation_id, or the 10 most \
        recent. Use it after a lost response instead of repeating the action."
    )]
    async fn actions_status(&self, Parameters(a): Parameters<OperationArgs>) -> String {
        match a.operation_id {
            Some(id) => match self.desktop.report(&id) {
                Some(r) => to_text(&r),
                None => to_text(
                    &json!({ "error": "no operation with that id (Motus keeps the latest 256)" }),
                ),
            },
            None => to_text(&json!({ "operations": self.desktop.recent_reports(10) })),
        }
    }
}

/// Captures `area` (the monitor an action lands on), or the whole desktop when it is unknown.
async fn snap(area: Option<win32::Rect>, max_side: u32) -> Result<(Vec<u8>, Value), String> {
    let region = area.map(|r| Region {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    });
    tokio::task::spawn_blocking(move || capture(None, region, max_side))
        .await
        .map_err(|e| e.to_string())?
}

fn capture(
    window: Option<i64>,
    region: Option<Region>,
    max_side: u32,
) -> Result<(Vec<u8>, Value), String> {
    let screen = win32::virtual_screen();
    let (area, target) = match (window, region) {
        (Some(id), _) => {
            let info =
                win32::window::window_info(win32::window::WindowId(id)).ok_or_else(|| {
                    format!("window {id} does not exist or is not visible; call windows_list again")
                })?;
            if info.minimized {
                return Err(format!(
                    "window {id} ('{}') is minimized; it has nothing on screen",
                    info.title
                ));
            }
            (info.bounds, json!({ "window": id, "title": info.title }))
        }
        (None, Some(r)) => (
            win32::Rect {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
            },
            json!("region"),
        ),
        (None, None) => (screen, json!("desktop")),
    };
    let area = intersect(area, screen).ok_or("the area is outside the virtual desktop")?;
    let shot = win32::capture::capture(area).map_err(|e| e.to_string())?;
    let (img, scale) = image::fit(shot.width, shot.height, &shot.pixels, max_side);
    let png = image::png(&img).map_err(|e| e.to_string())?;
    let meta = json!({
        "snapshot_id": new_id(),
        "captured_at_unix_ms": unix_ms(),
        "target": target,
        "coordinate_space": "physical pixels of the virtual desktop",
        "area": { "x": area.x, "y": area.y, "width": area.width, "height": area.height },
        "image": { "width": img.width, "height": img.height },
        "scale": scale,
        "to_screen": "x = area.x + image_x * scale; y = area.y + image_y * scale",
        "virtual_screen": { "x": screen.x, "y": screen.y, "width": screen.width, "height": screen.height },
        "method": "gdi_bitblt",
    });
    Ok((png, meta))
}

fn intersect(a: win32::Rect, b: win32::Rect) -> Option<win32::Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    (x1 > x0 && y1 > y0).then(|| win32::Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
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
    fn intersect_clips_and_rejects_disjoint() {
        let screen = win32::Rect {
            x: -100,
            y: 0,
            width: 300,
            height: 100,
        };
        let r = intersect(
            win32::Rect {
                x: 150,
                y: 50,
                width: 100,
                height: 100,
            },
            screen,
        );
        assert_eq!(
            r,
            Some(win32::Rect {
                x: 150,
                y: 50,
                width: 50,
                height: 50
            })
        );
        assert_eq!(
            intersect(
                win32::Rect {
                    x: 500,
                    y: 0,
                    width: 10,
                    height: 10
                },
                screen
            ),
            None
        );
    }

    #[test]
    fn buttons_default_to_left() {
        assert_eq!(button(None), Button::Left);
        assert_eq!(button(Some(ButtonArg::Right)), Button::Right);
        assert_eq!(button(Some(ButtonArg::Middle)), Button::Middle);
    }
}
