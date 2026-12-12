# Vision routes: which model read the screen best
<!-- rev:001 (RFC 3339) 2026-12-12T03:32:06Z -->

Operator, 2026-12-12: sessions may change the route Motus reads pictures with and keep which one was most accurate.
One row per reading a session judged. The route is `[ai] model` of config.toml at the time of the run (BACKLOG M-55
makes it an argument and moves this table into the application).

| Date | Session | Route | Motus | Operation | What was read | Right or wrong | Note |
|---|---|---|---|---|---|---|---|
| 2026-12-12 | planchet | anthropic/fast | 0.3.6-rc.1 | 2418b14b3078962b8939b4ccb77a946b | one line typed in Notepad (OCR, not the model) | wrong | "motus-check-1" read as "knotus-check-l": this is Windows OCR, BUG-093, listed so OCR and model readings are told apart |
| 2026-12-12 | casement | anthropic/fast | 0.3.4 | 46e99b5a458f444f19648e64e357ff9c | Casement window, calibration lab index | right: title, tab, address, Lumi panel; incomplete: link count | read "at least 8" where the page has 17; said the capture was cut (BUG-096) |
| 2026-12-12 | marina | anthropic/fast | 0.3.5 | 188f954893e3c7228941d2deb4d74ca1, f536028d7532900564cf79e753dceb7d, 239a4c6db2557ff815aa374015d2a275 | whether the ADP sign-in page shows a password box, and where | wrong, three times | answered no; the kept picture shows the label "Senha", an empty box at about (570,600) and "Entrar" (BUG-090 a) |
