# AutoItX, as it travels with Motus
<!-- rev:002 (RFC 3339) 2026-12-02T20:22:54Z -->

`AutoItX3_x64.dll` is the AutoItX 3.3.18.0 library, unchanged, SHA-256 `5330debd46771f496f32d951dc933edda75498d7a929d3ca57494d8646e8db8e`.
Motus reads and acts on native controls through it until that code is part of Motus itself.

- The build of the `cli` package copies it beside `motus.exe`; Motus loads it from there.
- `MOTUS_AUTOITX_DLL` names another copy; Motus loads only a file with the pinned SHA-256.
- The file is also inside every 64-bit Motus program. A `motus.exe` copied alone writes its copy under
  `%LOCALAPPDATA%\motus\autoitx\<first 16 of the SHA-256>\` and loads that one.
- AutoItX is the work of the AutoIt Team (https://www.autoitscript.com). Its licence is theirs; whether Motus
  may hand this file to others is the operator's decision and is not settled here.
