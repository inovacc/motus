# Motus autonomy context-boundary benchmark

Date: 2026-12-06
Source revision: `9c94c28` plus the uncommitted `feat/autonomy-missions` changes

## Synthetic operation-summary scale

This measurement uses a synthetic stored operation and Motus's actual `at_level(..., "summary")`
serializer. Each successful step stands for one screen observation and carries fake before/after
evidence references. It measures pretty-printed JSON bytes, the representation used by
`ToolOutcome::text()`. It does not call Platform AI, drive the desktop, measure MCP framing, or
represent exact caller tokens.

Reproduce from the repository root after `almanac procs memory verdict --format json` returns
`build: go` (use the returned job count):

```powershell
$env:CARGO_TARGET_DIR = 'C:\cargo-target\motus-autonomy-missions'
cargo test -j1 -p motus compact_summary_does_not_grow_with_successful_observations -- --nocapture
```

Observed output from that test in this worktree:

| Synthetic observations | Summary JSON bytes |
|---:|---:|
| 1 | 313 |
| 10 | 314 |
| 100 | 315 |

The size difference is the decimal digit count in the `steps` field. The summary omits per-step
evidence references; callers can request `standard`, `detailed`, or `diagnostic` to retrieve
step-level information. Summary text is capped at 4,000 characters, and the serialized operation
response has a 65,536-byte cap.

The synchronous MCP result uses a separate compact projection of the same full report. Its
synthetic 1/10/100 observation sizes were `[391, 393, 395]` pretty-JSON bytes. The test assertion
allows the four-byte increase caused by the digit widths of `steps` and `numbers.tool_calls`.

A companion synthetic case supplies 100 failed observation steps. It asserts that the summary
reports `steps_not_ok: 100`, omits the per-step error list, and remains below 1,000 pretty-JSON
bytes. Its test command exited 0; the assertion establishes only that upper bound, and an exact
size for that case was not recorded.

## Live workload measurements

| Measurement | Result |
|---|---|
| Real 1/10/100 image observations through the remote-vision path | Not measured |
| Platform request IDs, model usage, credits or cost | Not measured |
| MCP transport framing and bytes on the wire | Not measured |
| Caller model tokens or session allowance | Not observable in the available run |
| Result completeness, OCR accuracy, latency and retries | Not measured |
| Host sampling/inference during a live mission | Not measured |

The real workload remains an acceptance item. It needs an authorized test application and Platform
AI credentials plus server-side accounting access. The CLI `status` invocation is only a process
startup check and is not part of these measurements.
