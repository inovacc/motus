//! Which screenshots an action takes: the decision, kept pure so its rules are tested without a
//! screen. The capture itself is `mcp::capture`.

use rmcp::schemars;
use serde::Deserialize;

use crate::config::Capture;

/// The per-call `capture` argument of the action tools; overrides the configuration for one
/// call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// No screenshots for this call, whatever the configuration says.
    None,
    /// A screenshot after the action, when it completed.
    After,
    /// A screenshot before the action and, when it completed, one after.
    BeforeAfter,
}

/// What one call will capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Take a capture before the action runs.
    pub before: bool,
    /// Take a capture after the action, if it completed.
    pub after: bool,
}

/// The captures one call asks for: its own argument when given, else the configuration
/// (`before_after` over `after_success` over nothing).
pub fn plan(config: &Capture, call: Option<CaptureMode>) -> Plan {
    let mode = call.unwrap_or(if config.before_after {
        CaptureMode::BeforeAfter
    } else if config.after_success {
        CaptureMode::After
    } else {
        CaptureMode::None
    });
    match mode {
        CaptureMode::None => Plan {
            before: false,
            after: false,
        },
        CaptureMode::After => Plan {
            before: false,
            after: true,
        },
        CaptureMode::BeforeAfter => Plan {
            before: true,
            after: true,
        },
    }
}

/// Whether the after capture is taken: planned, and the action completed (a refused,
/// interrupted, partial or failed action returns no after image).
pub fn take_after(plan: Plan, completed: bool) -> bool {
    plan.after && completed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(after_success: bool, before_after: bool) -> Capture {
        Capture {
            after_success,
            before_after,
            ..Capture::default()
        }
    }

    const NONE: Plan = Plan {
        before: false,
        after: false,
    };
    const AFTER: Plan = Plan {
        before: false,
        after: true,
    };
    const BOTH: Plan = Plan {
        before: true,
        after: true,
    };

    #[test]
    fn the_configuration_alone_decides_when_the_call_says_nothing() {
        assert_eq!(plan(&cfg(false, false), None), NONE);
        assert_eq!(plan(&cfg(true, false), None), AFTER);
        assert_eq!(plan(&cfg(false, true), None), BOTH);
        assert_eq!(plan(&cfg(true, true), None), BOTH);
    }

    #[test]
    fn the_call_overrides_the_configuration_both_ways() {
        for c in [cfg(false, false), cfg(true, false), cfg(true, true)] {
            assert_eq!(plan(&c, Some(CaptureMode::None)), NONE);
            assert_eq!(plan(&c, Some(CaptureMode::After)), AFTER);
            assert_eq!(plan(&c, Some(CaptureMode::BeforeAfter)), BOTH);
        }
    }

    #[test]
    fn the_after_image_needs_a_completed_action_the_before_image_does_not() {
        assert!(take_after(BOTH, true));
        assert!(take_after(AFTER, true));
        assert!(
            !take_after(BOTH, false),
            "no after image for a stopped action"
        );
        assert!(!take_after(AFTER, false));
        assert!(!take_after(NONE, true));
    }

    #[test]
    fn the_argument_reads_from_json() {
        let m: CaptureMode = serde_json::from_str("\"before_after\"").expect("parses");
        assert_eq!(m, CaptureMode::BeforeAfter);
        assert!(serde_json::from_str::<CaptureMode>("\"sometimes\"").is_err());
    }
}
