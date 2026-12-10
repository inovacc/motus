#!/usr/bin/env python3
"""Exercise Motus mission preflight refusals through the real CLI/MCP runtime.

This script does not build Motus, invoke Platform AI, or send desktop input. Each
scenario uses a fresh temporary MOTUS_HOME and submits a mission that must be
refused before an operation starts. Pass the already-built Windows CLI binary:

    python scripts/verify_autonomy_preflights.py C:\\cargo-target\\motus-autonomy-missions\\debug\\motus.exe
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from typing import Any


def mcp_mission(binary: Path, home: Path, arguments: dict[str, Any]) -> dict[str, Any]:
    request = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "autonomy-preflight-check", "version": "1"},
            },
        },
        {"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}},
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "motus_mission_submit", "arguments": arguments},
        },
    ]
    env = os.environ.copy()
    env["MOTUS_HOME"] = str(home)
    process = subprocess.run(
        [str(binary), "mcp", "stdio", "--own-engine"],
        input="\n".join(json.dumps(item) for item in request) + "\n",
        capture_output=True,
        text=True,
        env=env,
        timeout=30,
        check=False,
    )
    if process.returncode != 0:
        raise RuntimeError(
            f"MCP process exited {process.returncode}; stderr={process.stderr.strip()}"
        )
    for line in process.stdout.splitlines():
        try:
            reply = json.loads(line)
        except json.JSONDecodeError:
            continue
        if reply.get("id") == 2:
            content = reply.get("result", {}).get("content", [])
            if not content or not isinstance(content[0].get("text"), str):
                raise RuntimeError(f"MCP tool reply has no text payload: {reply}")
            return json.loads(content[0]["text"])
    raise RuntimeError(
        f"MCP returned no mission response; stdout={process.stdout!r}; "
        f"stderr={process.stderr.strip()!r}"
    )


def matching_operations(home: Path, objective: str) -> int:
    database = sqlite3.connect(home / "operations.sqlite")
    try:
        row = database.execute(
            "SELECT count(*) FROM operations WHERE objective = ?", (objective,)
        ).fetchone()
    finally:
        database.close()
    return int(row[0])


def run_case(
    binary: Path,
    root: Path,
    name: str,
    *,
    expected_code: str,
    privacy_policy: str = "authorized_platform_ai",
    base_url: str | None = None,
    key_bytes: bytes | None = None,
) -> dict[str, Any]:
    home = root / name
    home.mkdir()
    config = "[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n"
    if base_url is not None:
        config = f'[ai]\nbase_url = "{base_url}"\n' + config
    (home / "config.toml").write_text(config, encoding="utf-8")
    if key_bytes is not None:
        (home / "ai_key.dpapi").write_bytes(key_bytes)

    objective = f"Isolated preflight case {name}; do not use the desktop."
    report = mcp_mission(
        binary,
        home,
        {
            "contract_version": "mission/1",
            "objective": objective,
            "allow_mutations": False,
            "privacy_policy": privacy_policy,
        },
    )
    count = matching_operations(home, objective)
    observed = {
        "case": name,
        "status": report.get("status"),
        "code": report.get("code"),
        "operation_rows": count,
    }
    if report.get("status") != "refused" or report.get("code") != expected_code:
        raise AssertionError(f"unexpected runtime result: {observed}; report={report}")
    if count != 0:
        raise AssertionError(f"refused preflight created an operation: {observed}")
    return observed


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__ or "Pass the built motus.exe path.", file=sys.stderr)
        return 2
    binary = Path(sys.argv[1]).resolve()
    if not binary.is_file():
        print(f"Motus binary not found: {binary}", file=sys.stderr)
        return 2

    results = []
    with tempfile.TemporaryDirectory(prefix="motus-autonomy-preflights-") as temp:
        root = Path(temp)
        results.append(
            run_case(
                binary,
                root,
                "wrong-host",
                expected_code="model_not_platform",
                base_url="https://example.invalid",
            )
        )
        results.append(
            run_case(binary, root, "missing-key", expected_code="ai_key_missing")
        )
        results.append(
            run_case(
                binary,
                root,
                "unreadable-key",
                expected_code="ai_key_unreadable",
                key_bytes=b"synthetic-invalid-dpapi-fixture",
            )
        )
        results.append(
            run_case(
                binary,
                root,
                "privacy-not-authorized",
                expected_code="invalid",
                privacy_policy="local_only",
            )
        )
    print(json.dumps({"runtime_scenarios": results}, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
