# Vision routes: which model read the screen best
<!-- rev:005 (RFC 3339) 2026-12-12T07:23:21Z -->

Operator, 2026-12-12: sessions may change the route Motus reads pictures with and keep which one was most accurate.
One row per reading a session judged. The route is `[ai] model` of config.toml at the time of the run (BACKLOG M-55
makes it an argument and moves this table into the application).

| Date | Session | Route | Motus | Operation | What was read | Right or wrong | Note |
|---|---|---|---|---|---|---|---|
| 2026-12-12 | planchet | anthropic/fast | 0.3.6-rc.1 | 2418b14b3078962b8939b4ccb77a946b | one line typed in Notepad (OCR, not the model) | wrong | "motus-check-1" read as "knotus-check-l": this is Windows OCR, BUG-093, listed so OCR and model readings are told apart |
| 2026-12-12 | casement | anthropic/fast | 0.3.4 | 46e99b5a458f444f19648e64e357ff9c | Casement window, calibration lab index | right: title, tab, address, Lumi panel; incomplete: link count | read "at least 8" where the page has 17; said the capture was cut (BUG-096) |
| 2026-12-12 | marina | anthropic/fast | 0.3.5 | 188f954893e3c7228941d2deb4d74ca1, f536028d7532900564cf79e753dceb7d, 239a4c6db2557ff815aa374015d2a275 | whether the ADP sign-in page shows a password box, and where | wrong, three times | answered no; the kept picture shows the label "Senha", an empty box at about (570,600) and "Entrar" (BUG-090 a) |
| 2026-12-12 | planchet | anthropic/fast | 0.3.6-rc.1 | 29b86246de101b02b9911b55f3d6073d | tray clock 00:51 and date 12/12/2026 | time wrong, date right | "0&51"; took PTB2 for an AM/PM marker; says it read by OCR; 3 calls, 11 412 input tokens |
| 2026-12-12 | planchet | anthropic/medium | 0.3.6-rc.1 | 4981773b38a26e9d69a9ceeefb32b9d8 | tray clock about 00:54 and date | time wrong, date right | "Off 54" (OCR); ended needs_operator after a repeated reading was refused; 7 calls, 31 822 input tokens |
| 2026-12-12 | planchet | anthropic/smart | 0.3.6-rc.1 | 5db8e75a365e8b559fcd4e191f51e96f | tray clock about 00:57 and date | time not read, date right | ended done with the time unread; 8 calls, 36 091 input tokens |
| 2026-12-12 | planchet | anthropic/max | 0.3.6-rc.1 | 779ea8f2c926a3d966c6d1b89e66a0f4 | tray clock 01:01 and date | right | named PTB2 as the input indicator; its summary says "via a screen capture" but its steps are windows_list, screen_text, screen_text, finish; 4 calls, 15 694 input tokens |

One run per route, same objective, same guest (Windows 10, 1615x920 frame). No run sent a picture to the model: the
step lists hold `screen_text` only, no `screen_ask` (planchet, from each report). The four routes were given OCR text
and differ in what they made of it; these rows compare reasoning over OCR, not vision. The summary of max names a
source it did not use (BUG-101).

From 0.3.6-rc.3 the built-in agent is offered `screen_ask` (BUG-101), so a reading can come from a picture.

| Date | Session | Route | Motus | Operation | What was read | Right or wrong | Note |
|---|---|---|---|---|---|---|---|
| 2026-12-12 | planchet | anthropic/fast | 0.3.6-rc.3 | bcf62dc2fce70bc48e2f046d9c04fa3f | tray clock 02:30 and date 12/12/2026 | right | objective as in the rc.1 runs; steps: windows_list, screen_text, screen_ask, finish; 4 calls, 18 252 input tokens |
| 2026-12-12 | planchet | anthropic/fast | 0.3.6-rc.3 | 8466c5786e1a0afa60637028f355252f | tray clock 02:33 and date | right | objective told to use screen_ask; steps: windows_list, screen_ask, finish; 3 calls, 13 778 input tokens |
| 2026-12-12 | planchet | anthropic/medium | 0.3.6-rc.3 | 60a1598419bf00feb764d2fb1c6b3a1f | tray clock 02:55 and date | right, not from a picture | screen_text and screen_ask were refused on the taskbar's id (BUG-105); the reading came from the control's text and OCR |
| 2026-12-12 | planchet | anthropic/medium | 0.3.6-rc.4 | 691d36d7071936e5db6e486bbc694695 | tray clock 03:59 and date 12/12/2026 | right, not from a picture | steps: windows_list, screen_text, windows_inspect, finish; screen_ask not called: two text sources agreed; 3 calls, 14 864 input tokens |
| 2026-12-12 | planchet | anthropic/medium | 0.3.6-rc.4 | 65e4894924237c2179b04133ed5532d5 | tray clock 04:02 and date 12/12/2026 | right, from a picture | objective told to ask screen_ask about the taskbar window; steps: windows_list, windows_inspect, screen_ask on the taskbar id, finish; 4 calls, 21 933 input tokens |

One run each. The tool order is from the `steps` table of operations.sqlite (planchet).
