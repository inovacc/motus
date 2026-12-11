# Third-party notices
<!-- rev:001 (RFC 3339) 2026-12-03T20:47:00Z -->

Motus's own code is under the BSD 3-Clause licence ([LICENSE](LICENSE)). That licence does **not** cover the
software below, which Motus carries and which stays under its own terms.

## AutoItX 3.3.18.0

- **What:** `AutoItX3_x64.dll`, the AutoItX library, unchanged (SHA-256
  `5330debd46771f496f32d951dc933edda75498d7a929d3ca57494d8646e8db8e`).
- **Whose:** Jonathan Bennett and the AutoIt Team, <https://www.autoitscript.com/site/autoit/>. AutoIt and AutoItX
  are their work and their names.
- **Where it is in Motus:** the file `vendor/autoitx/AutoItX3_x64.dll` of this repository, and inside every
  64-bit `motus.exe`, which unpacks it under `%LOCALAPPDATA%\Motus\autoitx` when it runs alone.
- **Licence:** the AutoIt end-user licence agreement, a proprietary licence, not an open-source one. Its full text
  is [vendor/autoitx/LICENSE-AutoIt.txt](vendor/autoitx/LICENSE-AutoIt.txt) and is attached to every release of
  Motus beside the program. It allows copies to be "included with your own product" when each copy carries the
  notices and that text, and it forbids reverse engineering or disassembling the library.
- **Where it came from:** `third_party/autoitx/PROVENANCE.toml` names the archive of the AutoIt site and its hash.

If you redistribute Motus, or `motus.exe`, hand on this file and `LICENSE-AutoIt.txt` with it.

## Rust crates

The Rust libraries Motus is built from are listed with their versions in `Cargo.lock`; each is under the licence
its own package declares.
