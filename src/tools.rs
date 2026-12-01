//! The one place every tool call goes through, whoever makes it: an MCP session over HTTP or
//! stdio (a `Local` caller), or, through `EngineHandle::call`, the node acting for a peer.
//!
//! [`Tools::dispatch`] enforces, in this order: the tool exists; the caller's kind may call it;
//! the caller's rate limit; the arguments (a peer's with an unknown name are refused, never
//! silently dropped); then the tool body, in which the engine checks its own state and scopes
//! keys and results to the caller. An MCP `#[tool]` method runs the same gate
//! ([`Tools::gated`]) and the same body, so the two paths cannot drift.

use std::future::Future;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Caller;
use crate::code;
use crate::coordination;
use crate::desktop::{Action, CaptureOutcome, CaptureRequest, Desktop, describe};
use crate::extension::BoxFuture;
use crate::limit::{self, PerCaller};
use crate::mcp::{
    AcquireArgs, ActivateArgs, CaptureArgs, ClickArgs, ClipboardCopyArgs, ClipboardHistoryArgs,
    ClipboardPasteArgs, CloseWindowArgs, DragArgs, HoldKeysArgs, KeysArgs, MinimizeArgs,
    MotusMcp, MoveWindowArgs, OperationArgs, SetStateArgs, TopmostArgs,
    PointArgs, ReleaseArgs, ScrollArgs, TypeArgs, TypeFileArgs, WaitArgs, WaitChangeArgs,
    WindowsListArgs, button,
};
use crate::presence::Presence;
use crate::window_act;

/// What a tool call returned.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutcome {
    /// The report, as JSON. For a taken capture, its metadata.
    pub report: Value,
    /// The encoded image of a taken capture.
    pub png: Option<Vec<u8>>,
    /// Whether the call was refused or failed (`status` is `refused` or `failed`).
    pub is_error: bool,
}

impl ToolOutcome {
    /// The report as pretty JSON: what the MCP text block carries.
    pub fn text(&self) -> String {
        serde_json::to_string_pretty(&self.report)
            .unwrap_or_else(|e| json!({ "error": e.to_string() }).to_string())
    }

    /// The report's `code`; `ok` when it has none.
    pub fn code(&self) -> &str {
        self.report
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or(code::OK)
    }

    /// A report from the engine or a tool body: an error when it was refused or failed.
    fn of(report: Value) -> Self {
        let is_error = matches!(
            report.get("status").and_then(Value::as_str),
            Some("refused" | "failed")
        );
        Self {
            report,
            png: None,
            is_error,
        }
    }

    fn refused(action: &str, code: &'static str, detail: String) -> Self {
        Self::of(code::refusal(action, code, detail))
    }
}

/// A tool as a client sees it, from the router the MCP server publishes.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// The JSON schema of its arguments.
    pub schema: Value,
    /// Whether a peer may call it (the list in the design, "Trust").
    pub peer: bool,
}

type Body = fn(Arc<Desktop>, Caller, Value) -> BoxFuture<'static, ToolOutcome>;

struct Entry {
    name: &'static str,
    /// On the list of tools a `Peer` or `Task` caller may call. Whether that peer holds the
    /// grant is the node's check, not this one.
    peer: bool,
    body: Body,
}

/// A table row: the name, whether a peer may call it, and how its arguments become a call.
macro_rules! tool {
    ($name:literal, $peer:literal, |$d:ident, $c:ident, $a:ident: $args:ty| $call:expr) => {
        Entry {
            name: $name,
            peer: $peer,
            body: |$d, $c, arguments| {
                Box::pin(async move {
                    match parse::<$args>($name, arguments) {
                        Ok($a) => $call.await,
                        Err(refused) => refused,
                    }
                })
            },
        }
    };
}

/// The tools, in the order the router lists them is not required; the names must be the
/// router's exactly (a test holds that).
static TABLE: [Entry; 29] = [
    tool!("status", true, |d, c, _a: NoArgs| status(&d, &c)),
    tool!("windows_list", true, |_d, _c, a: WindowsListArgs| {
        windows_list(a)
    }),
    tool!("screen_capture", true, |d, c, a: CaptureArgs| {
        screen_capture(&d, &c, a)
    }),
    tool!("mouse_move", true, |d, c, a: PointArgs| mouse_move(
        &d, &c, a
    )),
    tool!("mouse_click", true, |d, c, a: ClickArgs| mouse_click(
        &d, &c, a, 1
    )),
    tool!(
        "mouse_double_click",
        true,
        |d, c, a: ClickArgs| mouse_click(&d, &c, a, 2)
    ),
    tool!("keyboard_type_text", true, |d, c, a: TypeArgs| {
        keyboard_type_text(&d, &c, a)
    }),
    tool!("keyboard_type_file", false, |d, c, a: TypeFileArgs| {
        keyboard_type_file(&d, &c, a)
    }),
    tool!("mouse_scroll", true, |d, c, a: ScrollArgs| mouse_scroll(
        &d, &c, a
    )),
    tool!("mouse_drag", true, |d, c, a: DragArgs| mouse_drag(
        &d, &c, a
    )),
    tool!("keyboard_press_keys", true, |d, c, a: KeysArgs| {
        keyboard_press_keys(&d, &c, a)
    }),
    tool!("wait", true, |d, _c, a: WaitArgs| wait(&d, a)),
    // Reads the screen and is for local callers only: a peer's screen reads are budgeted
    // captures, and this one would be a live stream.
    tool!("wait_change", false, |d, c, a: WaitChangeArgs| {
        wait_change(&d, &c, a)
    }),
    tool!("actions_status", false, |d, c, a: OperationArgs| {
        actions_status(&d, &c, a)
    }),
    tool!(
        "actions_history",
        false,
        |d, c, _a: NoArgs| actions_history(&d, &c)
    ),
    // Window acts, held keys and the turn of the desktop: local callers only for now.
    tool!("windows_activate", false, |d, c, a: ActivateArgs| {
        windows_activate(&d, &c, a)
    }),
    tool!("windows_minimize", false, |d, c, a: MinimizeArgs| {
        windows_minimize(&d, &c, a)
    }),
    tool!("windows_set_state", false, |d, c, a: SetStateArgs| {
        windows_set_state(&d, &c, a)
    }),
    tool!("windows_move", false, |d, c, a: MoveWindowArgs| {
        windows_move(&d, &c, a)
    }),
    tool!("windows_close", false, |d, c, a: CloseWindowArgs| {
        windows_close(&d, &c, a)
    }),
    tool!("windows_set_topmost", false, |d, c, a: TopmostArgs| {
        windows_set_topmost(&d, &c, a)
    }),
    tool!("keyboard_hold_keys", false, |d, c, a: HoldKeysArgs| {
        keyboard_hold_keys(&d, &c, a)
    }),
    tool!("desktop_acquire", false, |d, c, a: AcquireArgs| {
        desktop_acquire(&d, &c, a)
    }),
    tool!("desktop_release", false, |d, c, a: ReleaseArgs| {
        desktop_release(&d, &c, a)
    }),
    tool!("desktop_queue", false, |d, c, _a: NoArgs| desktop_queue(
        &d, &c
    )),
    // The clipboard is the person's too: local callers only, never a peer's.
    tool!("clipboard_read", false, |d, c, _a: NoArgs| clipboard_read(
        &d, &c
    )),
    tool!("clipboard_copy", false, |d, c, a: ClipboardCopyArgs| {
        clipboard_copy(&d, &c, a)
    }),
    tool!(
        "clipboard_history",
        false,
        |d, c, a: ClipboardHistoryArgs| { clipboard_history(&d, &c, a) }
    ),
    tool!("clipboard_paste", false, |d, c, a: ClipboardPasteArgs| {
        clipboard_paste(&d, &c, a)
    }),
];

/// A tool with no parameters.
#[derive(Debug, serde::Deserialize)]
struct NoArgs {}

/// Parses a tool's arguments. The error says which argument is missing, never what a wrong
/// value was: an argument may be typed text.
fn parse<A: DeserializeOwned>(name: &str, arguments: Value) -> Result<A, ToolOutcome> {
    serde_json::from_value(arguments).map_err(|e| {
        let said = e.to_string();
        let detail = if said.starts_with("missing field") {
            format!("the arguments of {name} are wrong: {said}")
        } else {
            format!("the arguments of {name} do not match its schema")
        };
        ToolOutcome::refused(name, code::INVALID, detail)
    })
}

/// The tools of one engine, and the rate limits of the callers that use them. One `Tools` is
/// shared by the HTTP server, the stdio server and the engine handle, so a caller's budget is
/// the same whichever way it comes in.
pub(crate) struct Tools {
    desktop: Arc<Desktop>,
    limits: Mutex<PerCaller>,
    /// Which callers were told to be using Motus, and when each last used it.
    presence: Mutex<Presence>,
    /// Tells the person who is using Motus (the sentence naming the caller); none when nothing
    /// shows it.
    announcer: Option<Announcer>,
    /// Name, description and schema, from the router: one text per tool.
    infos: Vec<ToolInfo>,
}

/// What tells the person who is using Motus: called with the sentence that names the caller
/// ([`Caller::announcement`]), from the gate, so
/// it must return at once (the tray's posts a message to the icon's thread) and keep nothing the
/// call waits on. A panic in it is caught and does not fail the call.
pub(crate) type Announcer = Arc<dyn Fn(&str) + Send + Sync>;

impl Tools {
    pub(crate) fn new(desktop: Arc<Desktop>) -> Self {
        Self::with_announcer(desktop, None)
    }

    pub(crate) fn with_announcer(desktop: Arc<Desktop>, announcer: Option<Announcer>) -> Self {
        let infos = MotusMcp::tool_router()
            .list_all()
            .into_iter()
            .map(|tool| ToolInfo {
                peer: TABLE
                    .iter()
                    .any(|entry| entry.name == tool.name.as_ref() && entry.peer),
                name: tool.name.into_owned(),
                description: tool
                    .description
                    .map(std::borrow::Cow::into_owned)
                    .unwrap_or_default(),
                schema: Value::Object((*tool.input_schema).clone()),
            })
            .collect();
        Self {
            desktop,
            limits: Mutex::new(PerCaller::default()),
            presence: Mutex::new(Presence::default()),
            announcer,
            infos,
        }
    }

    /// Tells the person who is using Motus when the rule says so. Runs only for a call the gate
    /// lets through. Nothing here can fail or hold up the call: a poisoned lock is no notice,
    /// and a panic in the announcer is caught.
    fn announce(&self, caller: &Caller, now_ms: u64) {
        let Some(announcer) = &self.announcer else {
            return;
        };
        let told = self
            .presence
            .lock()
            .is_ok_and(|mut presence| presence.note(&caller.presence_key(), now_ms));
        if told {
            let sentence = caller.announcement();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| announcer(&sentence)));
        }
    }

    pub(crate) fn desktop(&self) -> &Arc<Desktop> {
        &self.desktop
    }

    pub(crate) fn list(&self) -> Vec<ToolInfo> {
        self.infos.clone()
    }

    /// Steps 1 to 3 of the gate: the tool exists, this kind of caller may call it, and the
    /// caller is inside its rate limit; a call that passes all three is announced (see
    /// [`Presence`]). `now_ms` is the clock, passed in so the rule is tested without waiting.
    /// Whether the gate lets `caller` call `name` at `now_ms`; for tests of what the gate shows.
    #[cfg(test)]
    pub(crate) fn lets_through_at(&self, name: &str, caller: &Caller, now_ms: u64) -> bool {
        self.admit_at(name, caller, now_ms).is_ok()
    }

    fn admit_at(
        &self,
        name: &str,
        caller: &Caller,
        now_ms: u64,
    ) -> Result<&'static Entry, ToolOutcome> {
        let Some(entry) = TABLE.iter().find(|entry| entry.name == name) else {
            return Err(ToolOutcome::refused(
                name,
                code::INVALID,
                format!("there is no tool named {name}"),
            ));
        };
        if !caller.is_local() && !entry.peer {
            return Err(ToolOutcome::refused(
                name,
                code::TOOL_NOT_ALLOWED,
                format!("{name} is not a tool a peer may call"),
            ));
        }
        let allowed = self
            .limits
            .lock()
            .is_ok_and(|mut limits| limits.allow(&caller.rate_key(), limit::AUTHED, now_ms));
        if !allowed {
            return Err(ToolOutcome::refused(
                name,
                code::BUSY,
                "too many calls from this caller; slow down".into(),
            ));
        }
        // The turn of the desktop: while another caller holds it, a tool that touches the desktop
        // is refused; the holder's own calls renew it.
        let now = crate::coordination::Now {
            tick_ms: now_ms,
            unix_ms: crate::coordination::Now::real().unix_ms,
        };
        if let crate::coordination::Verdict::Busy { label } =
            self.desktop.turns().check(name, &caller.rate_key(), now)
        {
            return Err(ToolOutcome::refused(
                name,
                code::DESKTOP_BUSY,
                crate::coordination::busy_detail(&label),
            ));
        }
        // The call is let through (tool, kind of caller, rate limit and turn): this is the
        // moment the person is told who is using Motus.
        self.announce(caller, now_ms);
        Ok(entry)
    }

    /// Runs `body` only when the gate lets `caller` call `name`. The MCP `#[tool]` methods use
    /// this: their arguments are already parsed by rmcp, and a `Local` caller's unknown
    /// arguments are not refused, so nothing is lost by not going through `dispatch`.
    pub(crate) async fn gated<F, Fut>(&self, name: &str, caller: &Caller, body: F) -> ToolOutcome
    where
        F: FnOnce(Arc<Desktop>, Caller) -> Fut,
        Fut: Future<Output = ToolOutcome>,
    {
        match self.admit_at(name, caller, win32::tick_ms()) {
            Ok(_) => body(Arc::clone(&self.desktop), caller.clone()).await,
            Err(refused) => refused,
        }
    }

    /// Runs tool `name` with `arguments` for `caller`: the gate, then the arguments, then the
    /// body.
    pub(crate) async fn dispatch(
        &self,
        name: &str,
        arguments: Value,
        caller: Caller,
    ) -> ToolOutcome {
        let entry = match self.admit_at(name, &caller, win32::tick_ms()) {
            Ok(entry) => entry,
            Err(refused) => return refused,
        };
        let arguments = if arguments.is_null() {
            json!({})
        } else {
            arguments
        };
        if !caller.is_local() {
            let unknown = self
                .infos
                .iter()
                .find(|info| info.name == name)
                .map(|info| unknown_keys(&info.schema, &arguments))
                .unwrap_or_default();
            if !unknown.is_empty() {
                return ToolOutcome::refused(
                    name,
                    code::INVALID,
                    format!("unknown argument: {}", unknown.join(", ")),
                );
            }
        }
        (entry.body)(Arc::clone(&self.desktop), caller, arguments).await
    }
}

/// The names in `value` that `schema` does not name, as paths (`region.zz`). Walks `properties`,
/// `$ref` into `$defs`, `anyOf`/`oneOf`/`allOf` and `items`. A schema that says nothing about
/// a value (not an object schema for an object value) names nothing as unknown.
pub(crate) fn unknown_keys(schema: &Value, value: &Value) -> Vec<String> {
    check(schema, schema, value, "").unwrap_or_default()
}

/// Follows `$ref` (`#/$defs/Name`) a few hops.
fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let mut node = schema;
    for _ in 0..8 {
        let Some(path) = node
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|r| r.strip_prefix("#/"))
        else {
            break;
        };
        node = path.split('/').fold(root, |at, part| &at[part]);
    }
    node
}

/// Whether `schema` describes an object: it has `properties`, or its `type` is or lists `object`.
fn describes_object(schema: &Value) -> bool {
    schema.get("properties").is_some()
        || match schema.get("type") {
            Some(Value::String(t)) => t == "object",
            Some(Value::Array(types)) => types.iter().any(|t| t == "object"),
            _ => false,
        }
}

/// `None` when `schema` has nothing to say about `value`; else the unknown paths.
fn check(root: &Value, schema: &Value, value: &Value, path: &str) -> Option<Vec<String>> {
    let schema = resolve(root, schema);
    let mut unknown = Vec::new();
    let mut applied = false;
    for key in ["anyOf", "oneOf"] {
        let Some(alternatives) = schema.get(key).and_then(Value::as_array) else {
            continue;
        };
        let results: Vec<Vec<String>> = alternatives
            .iter()
            .filter_map(|alternative| check(root, alternative, value, path))
            .collect();
        if results.is_empty() {
            continue;
        }
        applied = true;
        // The value is fine when one alternative accepts it; else the closest one speaks.
        if !results.iter().any(Vec::is_empty) {
            unknown.extend(results.into_iter().min_by_key(Vec::len).unwrap_or_default());
        }
    }
    if let Some(parts) = schema.get("allOf").and_then(Value::as_array) {
        for part in parts {
            if let Some(found) = check(root, part, value, path) {
                applied = true;
                unknown.extend(found);
            }
        }
    }
    if let Value::Object(map) = value
        && describes_object(schema)
    {
        applied = true;
        let properties = schema.get("properties").and_then(Value::as_object);
        for (name, inner) in map {
            let at = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            };
            match properties.and_then(|p| p.get(name)) {
                None => unknown.push(at),
                Some(property) => {
                    if let Some(found) = check(root, property, inner, &at) {
                        unknown.extend(found);
                    }
                }
            }
        }
    }
    if let Value::Array(items) = value
        && let Some(item_schema) = schema.get("items")
    {
        applied = true;
        for (i, item) in items.iter().enumerate() {
            if let Some(found) = check(root, item_schema, item, &format!("{path}[{i}]")) {
                unknown.extend(found);
            }
        }
    }
    applied.then_some(unknown)
}

// The tool bodies. Each takes what the tool was asked, the engine and the caller; the engine
// checks its own state and scopes keys and results to `caller.scope()`.

pub(crate) async fn status(d: &Arc<Desktop>, caller: &Caller) -> ToolOutcome {
    let state = d.state();
    let screen = win32::virtual_screen();
    ToolOutcome::of(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "automation": state,
        "summary": describe(&state),
        "last_physical_event": d.last_physical_event(),
        "virtual_screen": { "x": screen.x, "y": screen.y, "width": screen.width, "height": screen.height },
        "pointer": win32::input::cursor_pos().ok().map(|p| [p.0, p.1]),
        "foreground_elevated": crate::window_act::foreground_elevated_now(),
        "desktop_turn": d.turns().summary(crate::coordination::Now::real()),
        "action_border": d.border_status().map(|excluded| json!({
            "shown": "around the monitor being acted on, while an action runs",
            "excluded_from_capture": excluded,
        })),
        "coordinate_space": "physical pixels of the virtual desktop",
        "recent_operations": d.recent_reports(&caller.scope(), 5),
    }))
}

pub(crate) async fn windows_list(args: WindowsListArgs) -> ToolOutcome {
    let listed = tokio::task::spawn_blocking(|| {
        win32::window::list_windows().map(|w| (w, win32::window::foreground()))
    })
    .await;
    let (windows, front) = match listed {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => return ToolOutcome::of(code::failure("windows_list", e.to_string())),
        Err(e) => return ToolOutcome::of(code::failure("windows_list", e.to_string())),
    };
    ToolOutcome::of(window_act::list_report(
        &windows,
        args.title_contains.as_deref(),
        front.as_ref(),
    ))
}

/// Puts a window in front: by `window_id`, or by `name` (the process first, then the title; more
/// than one match or none is refused and nothing is activated). An action: it goes through
/// `Desktop::run`.
pub(crate) async fn windows_activate(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: ActivateArgs,
) -> ToolOutcome {
    let (window, by_name) = match (a.window_id, a.name) {
        (Some(_), Some(_)) | (None, None) => {
            return ToolOutcome::refused(
                "windows_activate",
                code::INVALID,
                "give exactly one of window_id (an id from windows_list) or name (an application \
                 or window title)"
                    .into(),
            );
        }
        (Some(id), None) => (id, false),
        (None, Some(name)) => {
            let listed = tokio::task::spawn_blocking(win32::window::list_windows).await;
            let windows = match listed {
                Ok(Ok(w)) => w,
                Ok(Err(e)) => {
                    return ToolOutcome::of(code::failure("windows_activate", e.to_string()));
                }
                Err(e) => {
                    return ToolOutcome::of(code::failure("windows_activate", e.to_string()));
                }
            };
            let named: Vec<window_act::Named<'_>> = windows
                .iter()
                .map(|w| window_act::Named {
                    title: &w.title,
                    process: w.process.as_deref(),
                })
                .collect();
            match window_act::resolve(&name, &named) {
                window_act::Found::One(i) => (windows[i].id.0, true),
                other => {
                    return ToolOutcome::of(
                        window_act::name_refusal(&other, &windows).unwrap_or_else(|| {
                            code::refused("windows_activate", "the name did not resolve".into())
                        }),
                    );
                }
            }
        }
    };
    let action = Action::Activate { window, by_name };
    ToolOutcome::of(d.run(action, a.idempotency_key, caller.clone()).await)
}

/// Minimizes a window by id and reads back that it is minimized.
pub(crate) async fn windows_minimize(
    d: &Arc<Desktop>,
    caller: &Caller,
    m: MinimizeArgs,
) -> ToolOutcome {
    let action = Action::Minimize {
        window: m.window_id,
    };
    ToolOutcome::of(d.run(action, m.idempotency_key, caller.clone()).await)
}

/// Maximizes, restores or minimizes a window by id and reads the state back.
pub(crate) async fn windows_set_state(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: SetStateArgs,
) -> ToolOutcome {
    let Some(state) = window_act::parse_state(&a.state) else {
        return ToolOutcome::of(code::refused(
            "windows_set_state",
            "state must be maximized, restored or minimized".into(),
        ));
    };
    let action = Action::SetState {
        window: a.window_id,
        state,
    };
    ToolOutcome::of(d.run(action, a.idempotency_key, caller.clone()).await)
}

/// Moves and resizes a window by id; a missing value keeps the current one.
pub(crate) async fn windows_move(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: MoveWindowArgs,
) -> ToolOutcome {
    let action = Action::MoveWindow {
        window: a.window_id,
        request: window_act::MoveRequest {
            x: a.x,
            y: a.y,
            width: a.width,
            height: a.height,
        },
    };
    ToolOutcome::of(d.run(action, a.idempotency_key, caller.clone()).await)
}

/// Asks a window to close, as its close button does, and waits up to 2 s for it to go.
pub(crate) async fn windows_close(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: CloseWindowArgs,
) -> ToolOutcome {
    let action = Action::Close {
        window: a.window_id,
    };
    ToolOutcome::of(d.run(action, a.idempotency_key, caller.clone()).await)
}

/// Puts a window in or out of the always-on-top group and reads the flag back.
pub(crate) async fn windows_set_topmost(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: TopmostArgs,
) -> ToolOutcome {
    let action = Action::SetTopmost {
        window: a.window_id,
        topmost: a.topmost,
    };
    ToolOutcome::of(d.run(action, a.idempotency_key, caller.clone()).await)
}

/// Holds modifiers while tapping several keys, then releases them.
pub(crate) async fn keyboard_hold_keys(
    d: &Arc<Desktop>,
    caller: &Caller,
    k: HoldKeysArgs,
) -> ToolOutcome {
    match crate::keys::parse_sequence(&k.hold, &k.keys) {
        Ok(sequence) => ToolOutcome::of(
            d.run(
                Action::HoldKeys { sequence },
                k.idempotency_key,
                caller.clone(),
            )
            .await,
        ),
        Err(e) => ToolOutcome::of(code::refused("keyboard_hold_keys", e)),
    }
}

/// Joins the queue and answers when the caller holds the turn, or after the wait limit.
pub(crate) async fn desktop_acquire(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: AcquireArgs,
) -> ToolOutcome {
    if !coordination::can_hold(caller) {
        return ToolOutcome::refused(
            "desktop_acquire",
            code::INVALID,
            "a turn of the desktop needs a stdio session (`motus mcp stdio`): over HTTP every \
             request is a new caller, so it cannot hold one"
                .into(),
        );
    }
    let Some(label) = a.label.or(a.repository) else {
        return ToolOutcome::refused(
            "desktop_acquire",
            code::INVALID,
            "label is required: a short name for who is using the desktop".into(),
        );
    };
    let me = caller.rate_key();
    match coordination::acquire(
        d.turns(),
        &me,
        &label,
        coordination::WAIT_LIMIT_MS,
        coordination::Now::real,
    )
    .await
    {
        coordination::Acquired::Granted(grant) => ToolOutcome::of(json!({
            "action": "desktop_acquire",
            "status": "acquired",
            "code": code::OK,
            "lease_id": grant.lease_id,
            "repository": grant.label,
            "label": grant.label,
            "ticket": grant.ticket,
            "operator_comments": [],
            "instructions": "call desktop_release when this task is complete",
        })),
        coordination::Acquired::TimedOut => {
            let mut report = d.turns().view(&me, coordination::Now::real());
            report["action"] = json!("desktop_acquire");
            report["status"] = json!("waiting");
            report["code"] = json!(code::BUSY);
            report["detail"] = json!(
                "the turn is still held by someone else after the wait limit; this call left the \
                 queue. Call desktop_acquire again to join it"
            );
            ToolOutcome::of(report)
        }
    }
}

/// Ends the caller's turn.
pub(crate) async fn desktop_release(
    d: &Arc<Desktop>,
    caller: &Caller,
    r: ReleaseArgs,
) -> ToolOutcome {
    if d.turns()
        .release(&caller.rate_key(), &r.lease_id, coordination::Now::real())
    {
        ToolOutcome::of(json!({
            "action": "desktop_release",
            "status": "released",
            "code": code::OK,
        }))
    } else {
        let mut report = code::refused(
            "desktop_release",
            "lease_id does not belong to this session or has expired".into(),
        );
        report["error"] = report["detail"].clone();
        ToolOutcome::of(report)
    }
}

/// Who holds the turn and who waits, in order.
pub(crate) async fn desktop_queue(d: &Arc<Desktop>, caller: &Caller) -> ToolOutcome {
    let mut report = d
        .turns()
        .view(&caller.rate_key(), coordination::Now::real());
    report["action"] = json!("desktop_queue");
    report["code"] = json!(code::OK);
    ToolOutcome::of(report)
}

/// The clipboard's text, recorded in the history. See `Desktop::clipboard_read`.
pub(crate) async fn clipboard_read(d: &Arc<Desktop>, caller: &Caller) -> ToolOutcome {
    ToolOutcome::of(d.clipboard_read(caller).await)
}

/// Text put on the clipboard and recorded in the history.
pub(crate) async fn clipboard_copy(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: ClipboardCopyArgs,
) -> ToolOutcome {
    ToolOutcome::of(d.clipboard_copy(a.text, caller).await)
}

/// The newest history entries, newest first.
pub(crate) async fn clipboard_history(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: ClipboardHistoryArgs,
) -> ToolOutcome {
    ToolOutcome::of(d.clipboard_history(a.limit, caller))
}

/// A history entry restored to the clipboard and pasted with Ctrl+V: an action.
pub(crate) async fn clipboard_paste(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: ClipboardPasteArgs,
) -> ToolOutcome {
    ToolOutcome::of(d.clipboard_paste(&a.entry_id, caller.clone()).await)
}

pub(crate) async fn screen_capture(
    d: &Arc<Desktop>,
    caller: &Caller,
    args: CaptureArgs,
) -> ToolOutcome {
    let request = CaptureRequest {
        window: args.window,
        region: args.region.map(|r| (r.x, r.y, r.width, r.height)),
        max_side: args.max_side,
    };
    match d.capture(request, caller.clone()).await {
        CaptureOutcome::Taken { png, meta } => ToolOutcome {
            report: meta,
            png: Some(png),
            is_error: false,
        },
        CaptureOutcome::Refused(report) | CaptureOutcome::Failed(report) => ToolOutcome {
            report,
            png: None,
            is_error: true,
        },
    }
}

pub(crate) async fn mouse_move(d: &Arc<Desktop>, caller: &Caller, p: PointArgs) -> ToolOutcome {
    let report = d
        .run(
            Action::Move { x: p.x, y: p.y },
            p.idempotency_key,
            caller.clone(),
        )
        .await;
    ToolOutcome::of(report)
}

/// A click with `clicks` presses: 1 is `mouse_click`, 2 is `mouse_double_click`.
pub(crate) async fn mouse_click(
    d: &Arc<Desktop>,
    caller: &Caller,
    p: ClickArgs,
    clicks: u8,
) -> ToolOutcome {
    let action = Action::Click {
        x: p.x,
        y: p.y,
        button: button(p.button),
        clicks,
    };
    ToolOutcome::of(d.run(action, p.idempotency_key, caller.clone()).await)
}

pub(crate) async fn keyboard_type_text(
    d: &Arc<Desktop>,
    caller: &Caller,
    t: TypeArgs,
) -> ToolOutcome {
    let report = d
        .run(
            Action::Type { text: t.text },
            t.idempotency_key,
            caller.clone(),
        )
        .await;
    ToolOutcome::of(report)
}

pub(crate) async fn keyboard_type_file(
    d: &Arc<Desktop>,
    caller: &Caller,
    f: TypeFileArgs,
) -> ToolOutcome {
    let path = std::path::PathBuf::from(&f.path);
    let report = match crate::text_file::read_async(path.clone()).await {
        Ok(file) => {
            let report = d
                .run(
                    Action::Type { text: file.text },
                    f.idempotency_key,
                    caller.clone(),
                )
                .await;
            crate::text_file::annotate(report, &path, file.bytes)
        }
        Err(why) => crate::text_file::refused(why),
    };
    ToolOutcome::of(report)
}

pub(crate) async fn mouse_scroll(d: &Arc<Desktop>, caller: &Caller, s: ScrollArgs) -> ToolOutcome {
    let action = Action::Scroll {
        x: s.x,
        y: s.y,
        dx: s.dx.unwrap_or(0),
        dy: s.dy,
    };
    ToolOutcome::of(d.run(action, s.idempotency_key, caller.clone()).await)
}

pub(crate) async fn mouse_drag(d: &Arc<Desktop>, caller: &Caller, drag: DragArgs) -> ToolOutcome {
    let action = Action::Drag {
        from: (drag.from_x, drag.from_y),
        to: (drag.to_x, drag.to_y),
        button: button(drag.button),
    };
    ToolOutcome::of(d.run(action, drag.idempotency_key, caller.clone()).await)
}

pub(crate) async fn keyboard_press_keys(
    d: &Arc<Desktop>,
    caller: &Caller,
    k: KeysArgs,
) -> ToolOutcome {
    match crate::keys::parse(&k.keys) {
        Ok(combo) => ToolOutcome::of(
            d.run(Action::Keys { combo }, k.idempotency_key, caller.clone())
                .await,
        ),
        Err(e) => ToolOutcome::of(code::refused("keyboard_press_keys", e)),
    }
}

pub(crate) async fn wait(d: &Arc<Desktop>, w: WaitArgs) -> ToolOutcome {
    ToolOutcome::of(d.wait(w.ms).await)
}

pub(crate) async fn wait_change(
    d: &Arc<Desktop>,
    caller: &Caller,
    w: WaitChangeArgs,
) -> ToolOutcome {
    let request = CaptureRequest {
        window: w.window,
        region: w.region.map(|r| (r.x, r.y, r.width, r.height)),
        max_side: None,
    };
    ToolOutcome::of(d.wait_change(request, w.timeout_ms, caller.clone()).await)
}

/// The report of one earlier operation of the caller's scope, or its 10 most recent.
pub(crate) async fn actions_status(
    d: &Arc<Desktop>,
    caller: &Caller,
    a: OperationArgs,
) -> ToolOutcome {
    let scope = caller.scope();
    match a.operation_id {
        Some(id) => match d.report(&scope, &id) {
            Some(report) => ToolOutcome::of(report),
            None => ToolOutcome::of(code::refused(
                "actions_status",
                "no operation with that id (Motus keeps the latest 256)".into(),
            )),
        },
        None => ToolOutcome::of(json!({ "operations": d.recent_reports(&scope, 10) })),
    }
}

/// The latest steps of the caller's scope.
pub(crate) async fn actions_history(d: &Arc<Desktop>, caller: &Caller) -> ToolOutcome {
    ToolOutcome::of(json!({ "steps": d.recent_steps(&caller.scope(), 25) }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::testing;

    fn local(session: &str) -> Caller {
        Caller::local(session, None)
    }

    fn peer(name: &str) -> Caller {
        Caller::Peer { name: name.into() }
    }

    /// An announcer that records the sentences it is given.
    fn recorder() -> (Announcer, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let announcer: Announcer = {
            let seen = Arc::clone(&seen);
            Arc::new(move |text: &str| seen.lock().expect("seen").push(text.to_owned()))
        };
        (announcer, seen)
    }

    /// The shared engine's desktop with its own gate, so the announcements are this test's.
    fn announcing() -> (Tools, Arc<Mutex<Vec<String>>>) {
        let (announcer, seen) = recorder();
        (
            Tools::with_announcer(testing::desktop(), Some(announcer)),
            seen,
        )
    }

    // --- the table and the router -------------------------------------------------------

    #[test]
    fn the_table_and_the_router_name_exactly_the_same_tools() {
        let router: BTreeSet<String> = MotusMcp::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect();
        let table: BTreeSet<String> = TABLE.iter().map(|e| e.name.to_owned()).collect();
        assert_eq!(router, table);
        assert_eq!(router.len(), TABLE.len(), "a name twice in the table");
    }

    #[test]
    fn a_peer_may_call_exactly_the_tools_of_the_design_and_every_one_exists() {
        const PEER: [&str; 11] = [
            "screen_capture",
            "windows_list",
            "status",
            "mouse_move",
            "mouse_click",
            "mouse_double_click",
            "mouse_scroll",
            "mouse_drag",
            "keyboard_type_text",
            "keyboard_press_keys",
            "wait",
        ];
        let info = testing::tools().list();
        for name in PEER {
            assert!(
                info.iter().any(|t| t.name == name && t.peer),
                "{name} is missing or not marked for peers"
            );
        }
        let marked: BTreeSet<&str> = info
            .iter()
            .filter(|t| t.peer)
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(marked, BTreeSet::from(PEER));
        for t in &info {
            assert!(!t.description.is_empty(), "{} has no description", t.name);
            assert!(t.schema.is_object(), "{} has no schema", t.name);
        }
    }

    // --- the arguments a peer may not send -----------------------------------------------

    #[test]
    fn the_published_schemas_name_the_arguments_and_nothing_else() {
        let info = testing::tools().list();
        let schema = |name: &str| {
            info.iter()
                .find(|t| t.name == name)
                .map(|t| t.schema.clone())
                .expect("tool")
        };
        let wait = schema("wait");
        assert!(unknown_keys(&wait, &json!({ "ms": 5 })).is_empty());
        assert_eq!(unknown_keys(&wait, &json!({ "ms": 5, "zz": 1 })), ["zz"]);
        let capture = schema("screen_capture");
        let region = json!({ "x": 0, "y": 0, "width": 1, "height": 1 });
        assert!(unknown_keys(&capture, &json!({ "region": region, "max_side": 300 })).is_empty());
        assert!(unknown_keys(&capture, &json!({ "region": null })).is_empty());
        let nested = json!({ "region": { "x": 0, "y": 0, "width": 1, "height": 1, "zz": 1 } });
        assert_eq!(unknown_keys(&capture, &nested), ["region.zz"]);
        assert_eq!(
            unknown_keys(
                &capture,
                &json!({ "window": 3, "aa": 1, "region": { "bb": 2 } })
            ),
            ["aa", "region.bb"]
        );
        // A tool with no parameters names none.
        assert_eq!(unknown_keys(&schema("status"), &json!({ "x": 1 })), ["x"]);
        assert!(unknown_keys(&schema("status"), &json!({})).is_empty());
    }

    #[test]
    fn a_hand_written_schema_is_read_through_refs_alternatives_and_items() {
        let schema = json!({
            "type": "object",
            "properties": {
                "one": { "$ref": "#/$defs/Point" },
                "either": { "anyOf": [{ "$ref": "#/$defs/Point" }, { "type": "null" }] },
                "many": { "type": "array", "items": { "$ref": "#/$defs/Point" } },
                "n": { "type": "integer" }
            },
            "$defs": { "Point": { "type": "object", "properties": { "x": { "type": "integer" } } } }
        });
        assert!(unknown_keys(&schema, &json!({ "one": { "x": 1 }, "n": 2 })).is_empty());
        assert_eq!(
            unknown_keys(&schema, &json!({ "one": { "y": 1 } })),
            ["one.y"]
        );
        assert_eq!(
            unknown_keys(&schema, &json!({ "either": { "y": 1 } })),
            ["either.y"]
        );
        assert!(unknown_keys(&schema, &json!({ "either": null })).is_empty());
        assert_eq!(
            unknown_keys(&schema, &json!({ "many": [{ "x": 1 }, { "q": 1 }] })),
            ["many[1].q"]
        );
        // A value the schema does not describe as an object is not read as one.
        assert!(unknown_keys(&schema, &json!({ "n": { "anything": 1 } })).is_empty());
    }

    // --- the gate ------------------------------------------------------------------------

    #[tokio::test]
    async fn a_peer_cannot_call_a_tool_that_is_not_on_its_list() {
        let tools = testing::tools();
        let who = [
            peer("gate-peer"),
            Caller::Task {
                peer: "gate-peer".into(),
                task_id: "gate-task".into(),
            },
        ];
        for caller in who {
            for name in [
                "keyboard_type_file",
                "actions_status",
                "actions_history",
                "windows_activate",
                "windows_minimize",
                "windows_set_state",
                "windows_move",
                "windows_close",
                "windows_set_topmost",
                "keyboard_hold_keys",
                "desktop_acquire",
                "desktop_release",
                "desktop_queue",
                "clipboard_read",
                "clipboard_copy",
                "clipboard_history",
                "clipboard_paste",
            ] {
                let out = tools.dispatch(name, json!({}), caller.clone()).await;
                assert!(out.is_error, "{name}");
                assert_eq!(out.code(), "tool_not_allowed", "{name} for {caller:?}");
                assert!(out.png.is_none());
            }
        }
    }

    #[tokio::test]
    async fn the_clipboard_tools_take_their_arguments_and_a_missing_one_is_named() {
        let _lock = testing::state_lock().await;
        let tools = testing::tools();
        let who = local("clip-args");
        // Reaches the body, which refuses an id nobody recorded; nothing touches the clipboard.
        let unknown = tools
            .dispatch(
                "clipboard_paste",
                json!({ "entry_id": "nope" }),
                who.clone(),
            )
            .await;
        assert!(unknown.is_error);
        assert_eq!(unknown.code(), "invalid");
        assert!(unknown.text().contains("history entry not found"));
        let missing = tools
            .dispatch("clipboard_paste", json!({}), who.clone())
            .await;
        assert_eq!(missing.code(), "invalid");
        assert!(missing.text().contains("entry_id"));
        let missing = tools.dispatch("clipboard_copy", json!({}), who).await;
        assert_eq!(missing.code(), "invalid");
        assert!(missing.text().contains("text"));
    }

    #[test]
    fn the_clipboard_schemas_name_the_published_arguments() {
        let info = testing::tools().list();
        let schema = |name: &str| {
            info.iter()
                .find(|t| t.name == name)
                .map(|t| t.schema.clone())
                .expect("tool")
        };
        assert!(unknown_keys(&schema("clipboard_copy"), &json!({ "text": "x" })).is_empty());
        assert!(unknown_keys(&schema("clipboard_history"), &json!({ "limit": 3 })).is_empty());
        assert!(unknown_keys(&schema("clipboard_history"), &json!({})).is_empty());
        assert!(unknown_keys(&schema("clipboard_paste"), &json!({ "entry_id": "a" })).is_empty());
        assert_eq!(
            unknown_keys(
                &schema("clipboard_paste"),
                &json!({ "entry_id": "a", "zz": 1 })
            ),
            ["zz"]
        );
        assert!(unknown_keys(&schema("clipboard_read"), &json!({})).is_empty());
        assert_eq!(
            unknown_keys(&schema("clipboard_read"), &json!({ "zz": 1 })),
            ["zz"]
        );
    }

    #[tokio::test]
    async fn an_unknown_tool_is_invalid_for_everyone() {
        let out = testing::tools()
            .dispatch("no_such_tool", json!({}), local("gate-unknown"))
            .await;
        assert!(out.is_error);
        assert_eq!(out.code(), "invalid");
    }

    #[tokio::test]
    async fn a_peers_unknown_argument_is_refused_at_the_top_and_inside_region() {
        let tools = testing::tools();
        let top = tools
            .dispatch("wait", json!({ "ms": 1, "zz": true }), peer("gate-args"))
            .await;
        assert_eq!(top.code(), "invalid");
        assert!(top.is_error);
        assert!(top.text().contains("zz"));
        let nested = tools
            .dispatch(
                "screen_capture",
                json!({ "region": { "x": 0, "y": 0, "width": 1, "height": 1, "zz": 1 } }),
                peer("gate-args"),
            )
            .await;
        assert_eq!(nested.code(), "invalid");
        assert!(nested.text().contains("region.zz"));
        assert!(nested.png.is_none());
    }

    #[tokio::test]
    async fn the_same_unknown_argument_from_a_local_caller_is_accepted() {
        let out = testing::tools()
            .dispatch("wait", json!({ "ms": 1, "zz": true }), local("gate-local"))
            .await;
        assert!(!out.is_error, "{}", out.text());
        assert_eq!(out.report["action"], "wait");
    }

    #[tokio::test]
    async fn arguments_that_do_not_parse_are_invalid_and_never_echo_the_value() {
        let out = testing::tools()
            .dispatch(
                "wait",
                json!({ "ms": "secret-looking-text" }),
                local("gate-parse"),
            )
            .await;
        assert_eq!(out.code(), "invalid");
        assert!(!out.text().contains("secret-looking-text"));
        let missing = testing::tools()
            .dispatch("wait", json!({}), local("gate-parse"))
            .await;
        assert_eq!(missing.code(), "invalid");
        assert!(missing.text().contains("ms"));
    }

    #[tokio::test]
    async fn a_wait_over_the_limit_is_refused_by_the_engine() {
        let out = testing::tools()
            .dispatch("wait", json!({ "ms": 200_000 }), local("gate-wait"))
            .await;
        assert!(out.is_error);
        assert_eq!(out.report["status"], "refused");
    }

    #[test]
    fn the_61st_call_of_one_caller_in_the_same_instant_is_busy_and_another_is_not() {
        let tools = testing::tools();
        let busy = peer("rate-one");
        for n in 0..60 {
            assert!(tools.admit_at("status", &busy, 0).is_ok(), "call {n}");
        }
        let refused = tools.admit_at("status", &busy, 0).err().expect("61st");
        assert_eq!(refused.code(), "busy");
        assert!(refused.is_error);
        assert!(tools.admit_at("status", &peer("rate-two"), 0).is_ok());
        assert!(tools.admit_at("status", &local("rate-one"), 0).is_ok());
    }

    #[test]
    fn a_refusal_by_the_allow_list_costs_no_rate_budget() {
        let tools = testing::tools();
        let who = peer("rate-allow-list");
        for _ in 0..100 {
            let refused = tools
                .admit_at("keyboard_type_file", &who, 0)
                .err()
                .expect("refused");
            assert_eq!(refused.code(), "tool_not_allowed");
        }
        assert!(tools.admit_at("status", &who, 0).is_ok());
    }

    // --- who is told ---------------------------------------------------------------------

    #[tokio::test]
    async fn two_calls_of_one_caller_announce_it_once() {
        let (tools, seen) = announcing();
        for _ in 0..2 {
            let out = tools
                .dispatch("wait", json!({ "ms": 1 }), local("announce-one"))
                .await;
            assert!(!out.is_error, "{}", out.text());
        }
        assert_eq!(*seen.lock().expect("seen"), [LOCAL_KIND]);
    }

    /// What an unnamed local caller whose session is not HTTP, stdio or in-process is told.
    const LOCAL_KIND: &str = "Una aplicación de este equipo (local) está usando Motus";

    #[test]
    fn a_second_caller_is_announced_by_its_own_sentence_after_the_floor() {
        let (tools, seen) = announcing();
        let first = Caller::local("http:ab12cd34", Some("first-client"));
        let second = peer("lab");
        for (caller, at) in [
            (&first, 0),
            (&first, 1_000),
            (&second, 2_000),
            (&second, 11_000),
            (&first, 12_000),
        ] {
            assert!(tools.admit_at("wait", caller, at).is_ok());
        }
        assert_eq!(
            *seen.lock().expect("seen"),
            [
                "first-client (en este equipo) está usando Motus",
                "El equipo lab está usando Motus",
            ],
            "the second caller, held back inside the floor, is announced at its next use"
        );
    }

    #[tokio::test]
    async fn a_refused_call_announces_nothing() {
        let (tools, seen) = announcing();
        // An unknown tool, a tool a peer may not call, and a caller over its rate limit.
        tools
            .dispatch("no_such_tool", json!({}), local("announce-refused"))
            .await;
        tools
            .dispatch("keyboard_type_file", json!({}), peer("announce-refused"))
            .await;
        let busy = local("announce-busy");
        for _ in 0..60 {
            assert!(tools.admit_at("status", &busy, 0).is_ok());
        }
        let seen_before = seen.lock().expect("seen").len();
        assert_eq!(seen_before, 1, "only the 60 allowed calls of {busy:?}");
        assert!(tools.admit_at("status", &busy, 0).is_err(), "the 61st");
        assert_eq!(seen.lock().expect("seen").len(), seen_before);
        assert_eq!(*seen.lock().expect("seen"), [LOCAL_KIND]);
    }

    #[tokio::test]
    async fn a_caller_refused_first_is_announced_when_it_is_let_through() {
        let (tools, seen) = announcing();
        let who = peer("announce-late");
        let refused = tools
            .dispatch("keyboard_type_file", json!({}), who.clone())
            .await;
        assert_eq!(refused.code(), "tool_not_allowed");
        assert!(seen.lock().expect("seen").is_empty());
        tools.dispatch("wait", json!({ "ms": 1 }), who).await;
        assert_eq!(
            *seen.lock().expect("seen"),
            ["El equipo announce-late está usando Motus"]
        );
    }

    #[test]
    fn the_same_caller_after_the_window_is_announced_again_through_the_gate() {
        let (tools, seen) = announcing();
        let who = local("announce-window");
        for at in [0, 60_000, 120_000] {
            assert!(tools.admit_at("status", &who, at).is_ok());
        }
        assert_eq!(seen.lock().expect("seen").len(), 1);
        assert!(tools.admit_at("status", &who, 120_000 + 300_001).is_ok());
        assert_eq!(seen.lock().expect("seen").len(), 2);
    }

    #[test]
    fn a_panic_in_the_announcer_does_not_fail_the_call_and_the_gate_still_works() {
        let announcer: Announcer = Arc::new(|_: &str| panic!("the announcer failed"));
        let tools = Tools::with_announcer(testing::desktop(), Some(announcer));
        let who = peer("announce-panic");
        assert!(tools.admit_at("status", &who, 0).is_ok());
        assert!(tools.admit_at("status", &who, 1).is_ok());
    }

    #[test]
    fn with_no_announcer_the_gate_is_as_it_was() {
        let tools = testing::tools();
        assert!(tools.admit_at("status", &local("announce-none"), 0).is_ok());
    }

    // --- the turn of the desktop -----------------------------------------------------------

    #[tokio::test]
    async fn while_a_turn_is_held_another_callers_desktop_tool_is_refused_and_a_reading_tool_is_not()
     {
        let _lock = testing::state_lock().await;
        let tools = testing::tools();
        let turns = tools.desktop().turns();
        let holder = local("stdio:turn-holder");
        let other = local("stdio:turn-other");
        let now = coordination::Now::real();
        let grant = match turns.try_take(&holder.rate_key(), "the holder", now) {
            coordination::Take::Granted(g) => g,
            other => panic!("the turn was not free: {other:?}"),
        };
        let refused = tools.admit_at("windows_activate", &other, 0).err();
        let reading = tools.admit_at("windows_list", &other, 0).is_ok();
        let holders_own = tools.admit_at("windows_activate", &holder, 0).is_ok();
        let capture = tools.admit_at("screen_capture", &other, 0).err();
        turns.release(
            &holder.rate_key(),
            &grant.lease_id,
            coordination::Now::real(),
        );
        let refused = refused.expect("refused while held");
        assert_eq!(refused.code(), "desktop_busy");
        assert!(refused.text().contains("the holder"));
        assert!(refused.text().contains("desktop_acquire"));
        assert_eq!(capture.expect("refused").code(), "desktop_busy");
        assert!(reading, "windows_list is a reading tool");
        assert!(holders_own, "the holder's own calls are never refused");
        // Released: everyone may act again.
        assert!(tools.admit_at("windows_activate", &other, 0).is_ok());
    }

    #[tokio::test]
    async fn an_http_caller_cannot_acquire_a_turn() {
        let out = testing::tools()
            .dispatch(
                "desktop_acquire",
                json!({ "label": "web" }),
                local("http:ab12cd34"),
            )
            .await;
        assert!(out.is_error);
        assert_eq!(out.code(), "invalid");
        assert!(out.text().contains("stdio"));
    }

    #[tokio::test]
    async fn acquire_queue_and_release_keep_the_answers_of_the_source() {
        let _lock = testing::state_lock().await;
        let tools = testing::tools();
        let me = local("stdio:answers");
        let got = tools
            .dispatch(
                "desktop_acquire",
                json!({ "repository": "a-repo" }),
                me.clone(),
            )
            .await;
        assert_eq!(got.report["status"], "acquired", "{}", got.text());
        assert_eq!(got.report["repository"], "a-repo");
        assert_eq!(got.report["operator_comments"], json!([]));
        let lease = got.report["lease_id"].as_str().expect("lease").to_owned();
        let queue = tools.dispatch("desktop_queue", json!({}), me.clone()).await;
        assert_eq!(queue.report["owns_desktop"], true);
        assert_eq!(queue.report["position"], 0);
        assert_eq!(queue.report["held_by"]["label"], "a-repo");
        let wrong = tools
            .dispatch("desktop_release", json!({ "lease_id": "nope" }), me.clone())
            .await;
        assert!(wrong.is_error);
        assert_eq!(wrong.code(), "invalid");
        let released = tools
            .dispatch("desktop_release", json!({ "lease_id": lease }), me)
            .await;
        assert_eq!(released.report["status"], "released");
    }

    // --- one dispatch, two ways in -------------------------------------------------------

    #[tokio::test]
    async fn a_capture_is_refused_under_the_emergency_stop_and_the_step_has_the_caller() {
        let _lock = testing::state_lock().await;
        let desktop = testing::desktop();
        desktop.set_emergency(true);
        let caller = local("capture-refused");
        let out = testing::handle()
            .call("screen_capture", json!({}), caller.clone())
            .await;
        desktop.set_emergency(false);
        assert!(out.is_error);
        assert_eq!(out.code(), "emergency_stop");
        assert!(out.png.is_none(), "no pixel was read");
        let last = desktop
            .recent_steps("local", 100)
            .into_iter()
            .rfind(|s| s["operation_id"] == out.report["operation_id"])
            .expect("the capture is in the step history");
        assert_eq!(last["action"], "screen_capture");
        assert_eq!(last["status"], "refused");
        assert_eq!(last["code"], "emergency_stop");
        assert_eq!(
            last["caller"],
            json!({ "kind": "local", "session": "capture-refused" })
        );
    }

    #[tokio::test]
    async fn a_peers_capture_refusal_is_in_its_own_history_and_not_in_the_local_one() {
        let _lock = testing::state_lock().await;
        let desktop = testing::desktop();
        desktop.set_emergency(true);
        let out = testing::handle()
            .call("screen_capture", json!({}), peer("capture-scope"))
            .await;
        desktop.set_emergency(false);
        assert_eq!(out.code(), "emergency_stop");
        let id = out.report["operation_id"].clone();
        assert!(
            desktop
                .recent_steps("peer:capture-scope", 100)
                .iter()
                .any(|s| s["operation_id"] == id)
        );
        assert!(
            !desktop
                .recent_steps("local", 100)
                .iter()
                .any(|s| s["operation_id"] == id)
        );
    }

    /// One request of the Streamable HTTP exchange, over a raw socket. Returns the head and the
    /// body (the chunks joined when the answer is chunked).
    async fn post(
        port: u16,
        token: &str,
        session: Option<&str>,
        user_agent: Option<&str>,
        body: &str,
    ) -> (String, String) {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let mut request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             Content-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(id) = session {
            request.push_str(&format!(
                "Mcp-Session-Id: {id}\r\nMCP-Protocol-Version: 2025-06-18\r\n"
            ));
        }
        if let Some(agent) = user_agent {
            request.push_str(&format!("User-Agent: {agent}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(body);
        stream.write_all(request.as_bytes()).await.expect("write");
        let mut raw = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            stream.read_to_end(&mut raw),
        )
        .await
        .expect("the server answered in time")
        .expect("read");
        let text = String::from_utf8_lossy(&raw).into_owned();
        let (head, rest) = text.split_once("\r\n\r\n").expect("a response head");
        let body = if head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            dechunk(rest)
        } else {
            rest.to_owned()
        };
        (head.to_owned(), body)
    }

    fn dechunk(mut rest: &str) -> String {
        let mut out = String::new();
        while let Some((size, after)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 || after.len() < n {
                break;
            }
            out.push_str(&after[..n]);
            rest = after[n..].trim_start_matches("\r\n");
        }
        out
    }

    /// The JSON-RPC answer in a body, plain or as one server-sent event.
    fn rpc(body: &str) -> Value {
        let line = body
            .lines()
            .map(|l| l.strip_prefix("data:").map_or(l, str::trim))
            .find(|l| l.starts_with('{'))
            .unwrap_or_else(|| panic!("no JSON in {body:?}"));
        serde_json::from_str(line).expect("json-rpc")
    }

    /// The MCP exchange over HTTP, against the fixture's tools, with a token made now.
    async fn over_http(name: &str, arguments: Value) -> String {
        over_http_as(testing::tools(), None, name, arguments).await
    }

    /// [`over_http`] against `tools`, with the `User-Agent` the client sends (none when `None`).
    async fn over_http_as(
        tools: Arc<Tools>,
        user_agent: Option<&str>,
        name: &str,
        arguments: Value,
    ) -> String {
        let token = crate::config::Token::random_for_tests();
        let listener = crate::server::bind(0).await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let server = tokio::spawn(crate::server::serve(
            listener,
            tools,
            token.clone(),
            stop_rx,
        ));
        let secret = token.expose().to_owned();
        let initialize = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "tools-test", "version": "0" }
            }
        });
        let (head, body) = post(port, &secret, None, user_agent, &initialize.to_string()).await;
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "initialize: {head}\n{body}"
        );
        let session = head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("mcp-session-id")
                .then(|| v.trim().to_owned())
        });
        // Stateless mode (no legacy sessions) hands out no session id; one is used when given.
        let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let (head, _) = post(
            port,
            &secret,
            session.as_deref(),
            user_agent,
            &initialized.to_string(),
        )
        .await;
        assert!(head.starts_with("HTTP/1.1 202"), "initialized: {head}");
        let call = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        });
        let (head, body) = post(
            port,
            &secret,
            session.as_deref(),
            user_agent,
            &call.to_string(),
        )
        .await;
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "tools/call: {head}\n{body}"
        );
        let answer = rpc(&body);
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no text in {answer}"))
            .to_owned();
        let _ = stop_tx.send(true);
        let _ = server.await;
        text
    }

    #[tokio::test]
    async fn an_http_caller_is_announced_by_its_user_agent_product_else_as_http() {
        let call = json!({ "ms": 1 });
        let unnamed = "Una aplicación de este equipo (HTTP) está usando Motus";
        for (user_agent, expected) in [
            (
                Some("probe-agent/9.1 (test)"),
                "probe-agent (en este equipo) está usando Motus",
            ),
            (Some("/9.1"), unnamed),
            (None, unnamed),
        ] {
            let (announcer, seen) = recorder();
            let tools = Arc::new(Tools::with_announcer(testing::desktop(), Some(announcer)));
            over_http_as(tools, user_agent, "wait", call.clone()).await;
            assert_eq!(*seen.lock().expect("seen"), [expected], "{user_agent:?}");
        }
    }

    #[tokio::test]
    async fn a_tool_called_over_http_returns_what_the_engine_handle_returns() {
        for (name, arguments) in [
            ("actions_status", json!({})),
            ("wait", json!({ "ms": 200_000 })),
        ] {
            let over = over_http(name, arguments.clone()).await;
            let direct = testing::handle()
                .call(name, arguments, local("http-equals-handle"))
                .await
                .text();
            assert_eq!(over, direct, "{name}");
        }
    }
}
