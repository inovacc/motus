# Changelog

Every released version of Motus is listed here, newest first.

**How versions are counted.** Motus follows [Semantic Versioning](https://semver.org). The five packages of this
repository carry one version, changed together in their `Cargo.toml` files. While the version is `0.y.z`:

- `z` goes up for fixes and for changes that break nothing;
- `y` goes up for a new capability, or for any change that breaks a tool, a command, a configuration key or the
  stored data.
- `x` goes up to 1 when the operator calls Motus finished, and from then on for any change that breaks something.

A version is these three numbers and nothing else: no `-rc` or other suffix, from 0.4.0 on. Every build that is installed
has its own number, raised by the rules above. A test fails on a version with a suffix.

A change that a user can notice goes under **Unreleased** in the pull request that makes it. A release moves
those lines under its number and date, sets the version in the `Cargo.toml` files, and is tagged `vX.Y.Z` (an annotated tag whose message is
the release notes). Pushing the tag runs `.github/workflows/release.yml`, which builds the program on GitHub's
Windows runner, runs `task check`, and publishes the release with it: a program built on someone's machine is never
uploaded. `motus --version` prints the number.

## Unreleased

## 0.4.23 - 2026-12-31

- The receipt of an objective says how many of the tokens its agent sent came from the provider's cache, when the provider tells it (`from the provider's cache 7500 of 17000 tokens in the agent's requests`). Nothing is said when it does not. Questions about a picture are not counted in it.

## 0.4.22 - 2026-12-31

- An objective's wait can name the window it waits for: it ends as soon as that window changed and stayed still for a second, and the seconds asked are only the most it may take. Before, every wait slept all its seconds, 4 on average. A wait without a window is a pause of the seconds asked, as before.

## 0.4.21 - 2026-12-31

- The first map of a window brings the window's text with it when the map shows nothing of the page, or when the objective only reads: the model asked for that text later in about two of three such cases, each time with a call of its own. The step says `before_the_model`.

## 0.4.20 - 2026-12-31

- An objective starts with the list of open windows already read: Motus reads it with the same tool, hides the same data and sends it with the objective, so the model does not spend its first call asking for it. The step says `before_the_model`. An acquisition starts as before.

## 0.4.19 - 2026-12-31

- Objectives are kept and can be read again (`motus operations list`, `show`) where a build that was never released had moved the operations store to a newer schema (16 to 19). The store is opened as it is and keeps its version (BUG-339).

## 0.4.18 - 2026-12-31

- Every picture is read for personal data at its two sizes at the same time, not one after the other. The same places are covered; a picture is ready sooner.

## 0.4.17 - 2026-12-31

- An objective no longer makes a full picture before and after each act only to learn whether the window changed. The pixels are compared in memory after the same safety checks, without the search for personal data and without the PNG, because no picture leaves that comparison. Every picture that is kept, answered or shown to a model is covered as before. A change inside a covered place now counts as a change.
- `motus measure` has two more cases, `look-window-text` and `look-monitor-text`: that comparison on a picture made in memory.

## 0.4.16 - 2026-12-31

- Fixed: `motus status` against a running Motus that did not answer in time (BUG-387). It printed that the running Motus "did not say its version" and advised `motus restart`, although it could be the same version in use by another program, and left out who has the desktop without saying so. It now prints a line `answer    none from the running Motus (no answer in 5 s): who has the desktop and whether the person is there are not known`, gives no advice to restart, and waits 5 s instead of 2 s.

## 0.4.15 - 2026-12-31

- The receipt printed after an objective has one more line that says where its time went: `time model … · acts … · pictures … · waits … · other …`. The five values add up to the time elapsed. They are sums of what Motus already times (the model requests, the acts, the pictures taken around them and by the picture tools, the waits the objective chose); `other` is what those do not name. An operation stored before this version prints as before.
- Fixed: `motus operations show` never showed the model's time under a step of a real objective (BUG-386). The lines of the model are written under the id of each request, which is made from the operation's id and is never equal to it; they are now placed by the operation the request was made for.

## 0.4.14 - 2026-12-31

- `motus status` has a new line, `input`, that says how long ago Windows last saw input in this session (`input     42 s ago`, with the minutes from one minute on). The command reads it itself, so the line is there with no Motus running too, and reading it starts none: a session can now know whether the person is at the machine before it asks Motus for anything. It is Windows' own count and includes input a program sent, Motus's too.

## 0.4.13 - 2026-12-31

- The cover is faster with the same result: the picture it enlarges for its second reading is now written row by row into memory taken once, and the first reading no longer rebuilds the picture it already has. The enlarged picture has the same bytes as before, which a test checks against the earlier way for many sizes. Every capture, picture of evidence and recorded frame goes through the cover.

## 0.4.12 - 2026-12-31

- `motus measure`: the cases of the cover show its parts under them (cutting the piece, enlarging, the reading at each size, finding the places, the lines nothing read, painting, and the wait for both readings); three new cases, `mask-window-text-both`, `mask-monitor-text-both` and `mask-window-plain-both`, time the same cover with its two readings done at the same time. The cover Motus uses is unchanged: these cases say what reading both at once would save on this machine.
- `motus operations show` prints, under each step, the times kept for it in `timings.jsonl`: the model request that chose it, its tool call, the captures it took, and for a step that acted, the act and its evidence. A step that acts now keeps the id of its act (`act`) so that they can be found; an operation older than this shows its steps as before.

## 0.4.11 - 2026-12-31

- `timings.jsonl` gains the line of an act (`kind` `act`): the wait for the desktop, the checks, the border, the marks, the start of the recorder, the picture before, the act itself, the picture after and the handing over of the evidence, each in whole milliseconds, with `other` and a `total` they add up to; the opening gesture's time and the evidence jobs ahead are given beside them. An act answered from the journal writes no line.
- `motus calls summary --phases` reads `timings.jsonl` and shows, per kind of event and tool, how many lines there are and each stage's 50th and 95th percentile and share of the whole. Counts (pixels, bytes, tokens) are shown as counts.
- `motus measure`: a failure is kept in `measure.jsonl` as one of seven fixed codes and no longer as a sentence (BUG-382); two new cases, `mask-window-plain` and `mask-monitor-plain`, run the cover on a page of ordinary text with nothing to cover; each case's row shows what the process itself cost: processor time, peak memory, bytes read and written.

## 0.4.10 - 2026-12-31

- A command that reaches Motus through its own pipe (`motus do`, `motus status` and the others) no longer passes its output on to the Motus it starts when none was running: a pipeline that reads that output to its end (`motus do … | Select-Object -Last 40`) used to wait for as long as that Motus lived, with nothing shown (BUG-383).
- `timings.jsonl`, beside the trail, holds one line per measured event: one line per measured event, numbers and fixed words only, never a text of the person or the screen. A tool call writes a `call` line (the gate, the intention band, the tool's body), a screen capture a `capture` line (the read, the cover, the pixels), an act's evidence an `evidence` line (the wait, the cover, the encoding, the write, the video's closing) and a request to the model a `model` line (time to the headers, the body, sizes, tokens, how it ended). One thread writes the file; a tool never waits for it. A direct tool call now has an operation id in `calls.jsonl`, as an objective's calls already had (performance mission, W0.3a and W0.3c to W0.3e).

## 0.4.9 - 2026-12-30

- `motus measure` times Motus's own stages on pictures made in memory, with no desktop and no running Motus (performance mission, W0.2): the cover on a monitor-sized and a window-sized picture with and without text, one text reading as it is and twice as large with its engine made each time or one kept, the PNG encoding of an act's picture, and the recorder's frame. `motus measure list` names the cases; `motus measure run <case|all> --times <n>` prints the first run apart and the 50th, 95th and 99th percentile of the rest and adds the result to `measure.jsonl` of the data folder; `motus measure report` shows the last result of each case. A cover case fails when a datum drawn on its page can still be read after the cover.

## 0.4.8 - 2026-12-30

- `motus calls summary` says what the logged calls cost: per tool, how many there were, the share that ended `ok`, and the 50th, 95th and 99th percentile of the time of those, read from `calls.jsonl` and its rolled-over file (performance mission, W0.1). `--caller` and `--hours` narrow it. Fewer than 20 successful calls give no percentile, and the 99th needs 100. It prints tool names and numbers only, asks the running Motus nothing and starts none.
- `motus operations summary` says what the objectives cost: how many there are, how they ended, and the 50th and 95th percentile of their time, of the model's share of it, of its calls and of its tokens, of every caller, read from the operation store. `--hours` narrows it.

## 0.4.7 - 2026-12-30

- Motus does nothing while the person uses the computer (BUG-369). `motus do`, `--read-only` included, and `motus queue join` are refused at once with `human_paused`; an objective in progress ends, and is not tried again, when the person comes back.
- The person counts as away after 30 seconds without keyboard or mouse input (the operator, 2026-12-26). It was 60 s, with any value from 5 accepted; a shorter `[activity] resume_after_seconds` is now raised to 30, and Motus says so in its log.
- A program that fills the screen (a game, a video, a presentation) or keeps the screen on, as a video that plays does, counts as the person being there, however long without input. `motus status` says which.
- `motus do --operator-asked "<their words>"` (`operator_words` in `motus_execute`) is for the objective the operator asks for while at the computer: it starts at once, each act waits only for their hands to be off for 3 s, and the words are kept in the operation as `asked_by_operator`. Motus cannot tell whose words they are; the record says which program gave them.

## 0.4.6 - 2026-12-25

- A request to the model carries short definitions of fourteen tools, and the whole one from the first use of each: the definitions were most of what a request carried (BUG-353).
- The agent is told that the text of `keyboard_type_text` is the text to type; its description was the one of a message for the caller (BUG-375).

## 0.4.5 - 2026-12-24

- When a text field does not hold what was typed, the answer and `motus operations show` say how it differs, by counts and never the text: more characters, fewer, as many with some different, or as it was before (BUG-013).

## 0.4.4 - 2026-12-24

- `motus queue join` and `motus queue leave` are answered by a Motus in agent mode: the turn of the desktop was offered only in the tools and hybrid modes, so the line of applications of 0.4.3 could not be joined on a machine in agent mode. In agent mode the turn is given only to a named application (BUG-358).

## 0.4.3 - 2026-12-24

- An objective whose text refuses a new window ("do not open a new window", "sin abrir una ventana nueva") is no longer held to one: its keys go to the window in front (BUG-338).
- A modifier pressed alone (`shift`, `ctrl`, `alt`) is a key (BUG-349).
- The receipt of a run gives its times in this machine's time, with the offset (`-03:00`) (BUG-334).
- `finish` takes `not_confirmed`: what was carried out and no reading confirmed is told, and is not a failure (BUG-330).
- The test of a program that does not end in time allows a loaded machine its seconds (BUG-337).
- A click on a place that is already covered is refused before the pointer travels there (BUG-350).
- The line of applications (M-80): `motus queue join --app <name>` waits for the desktop and prints a job; every `motus do --job <job>` runs inside it, one after another, and no other application gets the desktop in between; `motus queue leave <job>` ends it and the next in line starts; `motus queue list` shows who holds and who waits. Over MCP: `desktop_acquire` with `app`, `job` on `motus_execute`, `desktop_release` with `job`. A job ends by itself after five minutes with no objective.

## 0.4.2 - 2026-12-24

- The pictures of acts are kept again: a picture an objective saved in the evidence folder under its own name no longer counts among the last fifty, where it pushed every picture of an act out at once (BUG-346).

## 0.4.1 - 2026-12-23

- An act no longer waits while its pictures and its video are covered: it takes them and goes on, and they are covered and written after it, never uncovered (BUG-318). The same picture is covered once. The picture of an act just made answers `evidence_pending` for a few seconds.

## 0.4.0 - 2026-12-23

Built and installed on the operator's machines; not published on GitHub. It holds everything since 0.3.5.

- After a click that failed, an objective types nothing, as a text or key by key, until another click lands or a key moves the focus: letters meant for a password box had gone to the box that held the keyboard (BUG-328).
- A button found in a picture is clicked with a clock ticking beside it, when the window names that button at that point and has no other of its name (BUG-327).
- A text the field holds counts as a change, however few pixels it moved: an objective that typed one letter at a time in a tall page was ended as if nothing took its input (BUG-325).
- When a window holds controls of one kind and name, an objective is told where each one is, so it can take the one that was placed ("the right one"); before, they looked the same to it (BUG-321).
- An objective that gives up because its requests or tokens are nearly over ends as `step_limit` or `token_limit` and names the option that raises the limit; it said a person was needed (BUG-323).
- An objective's click on a control and its keys name the window they are for: with a window of another program over it or in front, nothing is clicked or pressed (BUG-324). Before, they went to whatever had just opened there.
- An objective opens a program that is not a terminal from Start with ctrl+esc, also when it was asked for a new window; it was told to press a key that is not available. The name and the Enter go to Start, and nothing is typed when another window it knows is in front instead (BUG-316).
- `windows_set_state` waits up to 2 s for the new state, and a minimised window that comes back maximised, as it was before, is told as restored (BUG-322).
- After an address or a line is pasted, an objective is told that no Enter was pressed, so it does not call a page opened that is still in the address bar (BUG-319).
- An objective may give the folder of its captures and their file names apart; and one whose named captures were not saved ends as `partly_done`, with their names, not as `done` (BUG-320).
- When an objective saves a picture that is the very same as one it saved before, it is told so, and its step names that file (BUG-315).
- Tab, or any key that puts the focus on another control, counts as an act that changed something: the focus outline is too small for the picture, and four of them ended the run (BUG-311).
- The report after each objective names every file a picture was saved to, whatever the summary says (BUG-312).
- An ordinary word after "token:" in an answer is kept; before, it came back as withheld. A password that is an ordinary word is withheld as before (BUG-310).
- `wait` and `wait_change` say that many clients end a call after about a minute, and to ask for 45 s at the most there (BUG-314).
- After a text typed into a terminal, Motus waits for as long as the terminal goes on drawing it (10 s at the most) before it says the text did not arrive: on a busy machine the Enter that followed was refused with `text_not_held` (BUG-192).
- An objective closes a browser or Windows Terminal window, or a browser tab, only in a window `program_start` of the same objective opened: `windows_close`, Alt+F4, Ctrl+W, Ctrl+F4, Ctrl+Shift+W and Ctrl+Shift+Q answer `not_own_window` for any other, and a tab the objective opened itself is left open and told (BUG-305).
- Every objective ends with a receipt: when it started and ended, the pictures taken and how many went to a model, the bytes and tokens out and in, the model calls and the tool calls. `motus do` prints it in four lines; the report of `motus_execute` carries it as `receipt`. Counts and sizes only (M-107).
- A password shown in clear is covered in a picture when its name stands alone above or beside it, however it is worded ("Contraseña actual", "Confirm your new password"), and a control with such a name gives a placeholder and not its value (BUG-313).
- `motus do` says the exit code and the place in the code when the engine ends before it answers, and that what was done before stays done; the words of the stop are not shown, they can repeat the screen (BUG-309).
- `page_down`, `page-up`, `Page Down` and `arrow_down` are read as the keys they name (BUG-308).
- A click sent to a control by messages never leaves a button-down without its button-up, and `motus doctor` says whether a window holds the mouse capture and of which program (BUG-302).
- A wheel turn, a drag and a pointer move go only to the window they are for: `mouse_scroll`, `mouse_drag` and `mouse_move` take `window`, as `mouse_click` does, and with another window under the point nothing is sent (`window_covered`); the wheel follows the person's Windows wheel routing, read at each call (under the pointer, or the window in front: `window_not_foreground`). An objective names its window on every wheel turn, drag and pointer move, and a read back stops at a refused turn with the views read so far (M-106, BUG-294).
- The text of `keyboard_type_text` says a line break presses Enter only with `type` and is pasted as it is with `paste`; the server instructions say a desktop turn needs a stdio session (BUG-286, BUG-288)
- An id the caller wrote in the objective is no longer replaced by `[withheld]` in the answer; a value with a key's prefix or after a credential's name still is (BUG-285).
- A text an objective types goes only to the window it is working in: `keyboard_type_text` takes `window`, as
  `keyboard_press_keys` does, and with a window of another program in front nothing is typed and the clipboard is
  not written (`window_not_foreground`, with both ids). An objective sends the window it put in front or last read
  (BUG-284).
- `motus do --read-only --navigate` (`navigate: true` in `motus_execute`) lets an objective that only reads open a link, a tab,
  a list item or a tree item to read what is behind it; buttons, fields and keys stay refused, each such click is marked
  in its step (`navigation`) and the report counts them (`navigations`) (BUG-272).
- A picture question asked again is answered from the one before only when the picture is the very same; a small mark that changed, like a status dot, is read anew (BUG-282).
- `motus do --help` says which file a picture may be saved to (BUG-276).
- An objective sends the model at most 8 pictures with a question; after that the window is read as text
  (`picture_limit`). Pictures with a grid, which a click by cell needs, have their own limit of 8.
- A finish is accepted on a reading of the window (`screen_text`) where the control that was changed has no
  text or check state left to compare: a field its own send emptied, a button that only opens a part.
- The agent is told to act only on what the objective names.
- `mouse_click` takes `hold_ms` (1 to 10000): the button stays down that long before it is released, for a
  control that answers a long press. A double click takes none (M-103).
- The band names keys in English whatever the keyboard: `Enter`, `Shift + Tab`, `Delete`, where a Spanish keyboard
  gave `Entrar`, `Mayús + Tab`, `Supr` (BUG-255).
- Personal data and secrets are covered in every picture Motus takes to read or to send, by fixed rules on this
  computer, with no model and no setting that turns it off: what follows the name of a field that holds one
  (passport, card, address and the like, in English, Spanish and Portuguese), and what has the shape of an e-mail
  address, card, CPF, CNPJ, telephone or key. The answer says how many places (`masked`); a picture whose text
  cannot be read is refused (`mask_failed`). Recordings and the pictures kept as evidence are covered by the same rules (M-96).
- The text Motus reads to its model (the controls of a window, the clipboard, a search) has names in place of personal data
  and secrets, as `[PASSWORD_1]`: by the same rules as the pictures, the same name for the same datum during an objective.
  Motus acts on the real control. The same for what the person writes in the objective: the model plans with
  `[CARD_1]` and Motus types the number.
- A word that says a value is covered ("[COVERED]", "oculto", "tapado") is not taken for the value (BUG-267).
- After a click on a window that was behind, the next keys go to it: they were aimed at the window that was in front
  before the click, and refused (BUG-266).
- A key that only moves the caret is not counted as an act that changed nothing (BUG-260), and one answer of the
  model may be twice as long, so a form with several fields is not cut (BUG-261). A text typed
  over the whole field is told as `replaced`, not as a mismatch (BUG-263). What an MCP client reads with the tools themselves is not changed yet (BUG-259).
- A picture question over the grid may answer four times longer: five things asked at once had no room left to answer (BUG-254).
- A window that closed is counted as done, not as "not ok"; a picture saved with the grid says its columns and rows; and
  `program_start` is told to the agent as for a terminal only (the Calculator had a terminal opened before it).
- The grid has twice the columns and twice the rows, so four cells where there was one, and the names of its cells are
  half as large.
- `screen_find`: an objective finds up to eight things of one window in one picture and clicks them one after another
  without another picture question. Before each click that place is compared on this machine with what was seen; one that
  changed is not clicked. With `motus targets show`, everything found is outlined on the screen with its name.
- Every picture question of an operation is sent with its own id. They shared one, so from the second on the platform gave
  back the answer to the first, whatever was asked and whatever the screen showed.
- Two pictures with the grid that name the same cell now tell the agent the place is confirmed; it took the second for a
  stored answer and gave up. A scroll says in words which way the wheel went.
- `motus grid show` draws the grid Motus names places by over the window in front, with the cell it acts in lit, and
  `motus targets show` outlines the component just before each act. Both are off by default, let clicks through, are in
  no capture, and are taken by the running Motus within a second (`indicator.grid`, `indicator.targets`). While either is on, an act waits up to
  0.75 s so that its mark is seen first. The agent can
  also save a picture of a window with the grid on it.
- `motus status` says who is using the desktop, for how long, and who waits for it, in order.
- The rectangle turns grey while the person touches the mouse or the keyboard, and takes its colour back when Motus
  acts again. Motus keeps when the person came and left since its last act, and with which device, never which keys
  or how many: `motus status` says it, and the next act's report carries it (`person_before`).
- A label is clicked also when the reading keeps a full stop or a comma on its word, and a question about a picture
  has room for its answer (2,000 tokens, before 700).
- The agent is told once when about two requests are left, so that it looks at what it did and says so instead of ending
  on its token or step limit in silence; and its conversation carries the newest three readings whole, before four.
- `motus do --urgent` (and `urgent` of `motus_execute`) goes ahead of the objectives waiting for the desktop; the one running is not cut.
- `motus operations show` names the opening gesture of the pointer on the act it ran before, and says why an act of the agent has no video.
- The test set for a virtual machine (`motus build vm-suite`) holds only the tests that need a desktop, each with its own data folder (`suite.json` version 2, `env_folders`).
- An objective's wait says how many seconds are left, and a wait that does not fit in them is refused while there is still time to say what was done.
- What a picture shows and no map of the window holds (a file card in a chat, an icon) can be clicked: `screen_capture` and the agent's `screen_ask` take `grid`, which draws a grid of named cells over the picture, never on the screen, and the agent clicks the cell (`F12.5`) with either button. How many cells there are depends on the size of the window or screen. The label click also takes a right button.
- The glow that says Motus is at work stays lit from an operation's first act or picture to its end and goes 5 seconds later; a picture taken in between no longer puts it out. `[indicator] border_linger_ms` takes 0 to 15000.
- Motus no longer carries, loads or needs the AutoItX library: it finds, reads and acts on native controls itself. A selector by NAME or REGEXPCLASS is answered `unsupported`; `MOTUS_AUTOITX_DLL` is not read. When it starts, it deletes the copies earlier versions left in `%LOCALAPPDATA%\motus\autoitx` (M-79).
- A screen_text of an objective that read no line says so and names screen_ask, instead of an empty list the model took for an answer (BUG-111).
- `motus debug --export` and `--sizes` say why records were left out, by cause; a record opens only under the Windows account that ran Motus when it was written (BUG-112).
- The person's key or move while the border shows before an act now stops that act, and a capture no longer flashes the border while the person is using the computer (BUG-109).
- A `windows_list` step of an objective really keeps `window_ids` now: 0.3.6-rc.5 never wrote them (BUG-108).
- No capture returns pixels while a Windows credential, consent or sign-in window is on its area: it is refused
  `protected_window`, for a window, a region and the whole desktop alike. The picture kept with an act is not taken,
  a recording's frames are black and a watch ends while one is there (BUG-106).
- A long `screen_text` reading of the agent says how many lines there are (`lines_total`) and where to read on
  (`next_from_line`); `from_line` gives the rest. The agent is told not to count from a cut reading (BUG-096).
- A `windows_list` step of an objective keeps the ids it gave (`window_ids`, numbers only), so a later step that names
  a window can be checked against the list (BUG-105).
- The answer of `motus_execute` names the tools that were not ok (`not_ok`: tool, code, times; at most five), whatever
  the summary says (BUG-105).
- A shown window with no title (the taskbar) can be captured and read, as it can be inspected: `screen_text`,
  `screen_ask` and `screen_capture` refused it as "does not exist" (BUG-105). `windows_list` still lists titled
  windows only.
- `motus status` prints the mode the running Motus loaded and names the configuration when it asks for another; the
  `status` tool answers `mode` (BUG-092).
- The agent's typing answer says in words (`went_to`) which kind of control the keys went to (a password field, a
  text field, a control that is no text field) and whether the field holds what was typed (BUG-090 c).
- Every tool that names a window takes it as `window` and as `window_id` (BUG-098).
- `motus tool --images`: a picture takes the next free number in the folder instead of overwriting the file an
  earlier call wrote there (BUG-103).
- The built-in agent `desktop` is offered `screen_ask`: it reads a picture of the window when the text read on this
  machine is doubtful, while `[ai] pictures_to_model` allows it. Before, it had no way to look at a picture and
  answered from misread OCR text (BUG-101).
- Policy: `screen_capture` with `ask` is an external call (it sends the picture to the model), so a caller held to
  reading may capture but may not have a picture read.
- `finish` with no answer text is refused (`summary_missing`): a read-only objective ended "completed (answered)" with
  an empty answer (BUG-095).
- `motus tool --batch`: a `desktop_release` line that names no lease takes the lease its own `desktop_acquire` was
  given; before, the release was refused and the turn stayed held until idle (BUG-097).
- `motus do --clipboard-secret` (`clipboard_secret` of `motus_execute`): the caller put a secret on the clipboard; a
  paste chord (ctrl+v, shift+insert) is then sent only while the keyboard focus is in a password field, and refused
  anywhere else with `not_a_password_field` (BUG-090: a pasted password landed in a visible field).
  `keyboard_press_keys` takes `only_into_password` for the same check.
- The map of a window the model is given no longer carries what only Motus uses (who read a row, its class, instance,
  id, depth and position) nor the fields at their usual value; Motus keeps the whole map to aim. Measured before: one
  map of a browser window was about 12 800 characters on every model call after it (BUG-077).
- A reading of a window (`windows_inspect`, `screen_text`) that answered the same thing three times in a row with no
  act between is not made a fourth time: the agent is told to finish or give up with what the window shows (BUG-087:
  five readings of an empty page until the token limit).
- `motus debug --sizes` names each call by its operation, not by the prefix every call shares.
## 0.3.5 (2026-12-12)

- `motus debug --sizes`: what each recorded model call sent, in characters by part (rules, tool definitions, the
  model's own words, the tools' answers by tool) and the tokens it cost, then the totals. Counts only (BUG-077).
- The agent's rules say to give up at once when the objective names something on the screen that the first reading
  does not show (BUG-081: 15 model calls looking for a page that was not open).
- The agent's `pointer_move` reaches the desktop: its world did not answer `mouse_move` ("not a tool an objective
  uses", marina's operation 5b933476… and planchet's c81dd6eb… on rc.3). A test now checks that every tool the agent
  asks of its world has an answer in the real one.
- `windows_list` says, in `foreground_note`, when the window in front is not one the list holds (the taskbar, the
  desktop, a window without a title), so its answer does not disagree with itself (BUG-080).
- A capture that was taken says `completed` and `ok` like every other report. The agent's tools took one without it
  for a failure: `screen_click_label` answered ok and clicked nothing, `screen_text` passed the whole capture report on
  (words and places, about 20 thousand tokens a call) and `screen_changed` never compared (BUG-078, marina's operation
  c5b968bb…).
- `pointer_move` to a place of the desktop reads the desktop's size: the agent's world answered no `status` (BUG-079).
- `motus operations show` says, under a step, when the window looked the same after the act and when the act kept
  evidence.
- Bringing a window to the front is asked up to four times over about two seconds before `foreground_refused`: a
  notification of Windows that holds the front for a moment no longer ends a run (BUG-076, marina's operation
  954f4083…).
- The agent has a `pointer_move` tool: the pointer goes to the middle of a control of the map (a menu or a tooltip
  that opens under it) or to a place of the desktop in thousandths, and nothing is pressed (BUG-073).
- A candidate version (`0.3.5-rc.1`) counts as the version it is a candidate of: the updater does not offer it an
  older release, and it is not called older than a running Motus of the same version.
- After an act that changed nothing, the agent is told the state it was for may already be on screen (a field
  already focused, a suggestion already open) and to read the window and go on, rather than repeat the act (BUG-070,
  marina's operation 04882af6…). The same line is in its rules.
- A tag with a suffix (`v0.3.5-rc.1`) is published as a prerelease, for a tester to try before the release; the
  updater never offers it.
- `motus do` and the other commands that call the running Motus say when it is older than the program and name
  `motus restart`, instead of passing on the old one's error (BUG-072).
  The control pipe answers a new `version` operation, and `motus mcp stdio` gives the client the running Motus's version
  as its own.
- The agent does not run again an act that changed nothing on the screen while the window has not changed: it is
  refused with `repeats_unchanged` and told to reach the element another way (screen_click_label, another control).
  Refused twice for the same request, the run ends `needs_operator` (BUG-070).
## 0.3.4 (2026-12-11)

- `motus mcp stdio --relay COMn`: Motus's model calls go over a serial port to a relay on the host, which adds the key
  and makes the HTTPS call (contract version 1: one JSON line per request and per reply, matched by id). No key is
  stored in the machine; the mode defaults to `agent`, and the process serves with its own engine.
- On a serial port, the line `{"jsonrpc":"2.0","method":"notifications/motus/exit"}` ends the session, since a serial
  line has no end of input.
- `server.mode` not set in `config.toml` is `agent` when the Platform key is stored and `hybrid` without it; a mode
  set there is kept. `motus status` shows the mode in force.
## 0.3.3 - 2026-12-11

- `motus mcp stdio --port COMn` serves MCP on a serial port instead of stdin and stdout, for a machine with no network
  (a virtual machine whose port is a named pipe on its host). The port is opened at 115200 8N1 before anything else,
  and Motus writes `{"jsonrpc":"2.0","method":"notifications/motus/ready"}` on it first, since bytes sent before it
  was open are lost.
- Motus's agent compares a window before and after each act on it (`control_click`, `windows_control_act`,
  `screen_click_label`, `control_scroll`, `control_drag`): a step that changed nothing visible says
  `screen_unchanged`, and the same act changing nothing twice ends the run as `needs_operator` (M-50). The pictures
  stay in Motus; no model is asked.
- `motus doctor` names another `motus.exe` that comes before this one on PATH, so `motus` typed at a prompt does
  not silently run an old build (BUG-049).
## 0.3.2 - 2026-12-11

- `motus run` (the autostart Run key, a shortcut, the installer) lets go of a console opened only for it, as a
  double click does: no terminal window stays over the desktop, and closing one no longer ends Motus. Typed at a
  prompt it still prints there; `--no-tray` keeps its console.
- `windows_inspect` lists a window's own controls (a browser's address bar, its tabs) before the content of its
  documents, so a long page no longer uses up the 200 elements first (BUG-062).
- Under `--browse` the agent may bring a window to the front, so a covered window can be read (BUG-060), and a
  browsing objective is given an agent that offers `browser_go`, never the reader (BUG-061).
- Motus's agent is told in its key tool that the Windows key is refused except win+tab, and to open Start with
  ctrl+esc, before it spends a step on win+r (BUG-039).
## 0.3.1 - 2026-12-11

- `motus do --browse`, and `browse` on `motus_execute` and `motus_submit`: with changes off, the agent may still open an
  http(s) address, go back and go forward in a browser window (`browser_go`); every other change stays refused, a click
  on a page link included (BACKLOG M-51).
- A tool call with an argument the tool does not take names it in the report (`ignored_arguments`) instead of
  passing over it; from 2027-01-15 a local caller's unknown argument will be refused, as a peer's already is
  (BUG-055, deprecation).
- Test only: the stdio start-up test picks a port nothing answers on instead of failing when another process
  took the free port it was given (BUG-051).
- `status` marks each recent operation `yours: true` or `false`: every local session shares one scope, and another
  session's acts were shown as the caller's (BUG-058). Each operation now records the local session that ran it.
## 0.3.0 - 2026-12-11

- `motus tool` refuses a `desktop_acquire` with no `desktop_release` after it in the same call (exit 2): the turn would
  outlive the process and no other process could release it (BUG-052). Use `motus tool --batch`, one call per line.
- `screen_capture` of a window that another window covers in part is refused with `window_covered`, before any pixel
  is read; it used to return the covering window's pixels, such as the person's browser (BUG-055). Bring the window
  in front with `windows_activate` first.
- `keyboard_type_text` and `keyboard_type_file` take `by: "paste"`: the text or the file is put on the clipboard and
  pasted with one Ctrl+V instead of typed key by key. Motus's agent pastes by itself a text of several lines or over
  80 characters, such as a script for a developer console (operator, 2026-12-11). The default still types.

## 0.2.6 - 2026-12-11

- `motus do` without `--agent`, on an objective that may act, no longer picks by keywords an agent that can only read
  (`allow_mutations = false`, or no tool that changes anything); it takes the built-in agent instead (BUG-053). A
  read-only objective, or an agent asked for by name, is picked as before.
- An act on a window the agent holds no current map of (after a page changed, or before any reading) reads the window
  itself and goes on, instead of answering `inspect_first` (BUG-054: after navigating, the model met it again and
  again and the objective ended `needs_operator`). An elevated window answers `elevated_window` at once.
## 0.2.5 - 2026-12-11

- In agent mode, `screen_ask` asked the same question about a window whose picture has not changed (same hash) is
  answered again without the model (M-50): the answer carries `unchanged: true`, `model_call_skipped: true` and the
  `hash`, the step records `model_call_skipped`, and the objective's `usage` counts `model_calls_skipped`.
- The `hash` of `screen_capture` is the picture's SHA-256 (64 hex digits; it was a 16-digit FNV-1a), so two different
  pictures cannot share it. A hash kept from an earlier version no longer matches: the next capture is taken whole.
- `screen_capture` takes `unchanged_up_to_per_thousand` (1 to 50) with `unless_same_as`: a picture whose changed pixels
  per thousand, measured against the one the earlier hash names for the same caller and window or region (Motus holds
  its last 8, at most 32 MiB), are at most that counts as
  unchanged, and the answer carries `changed_per_thousand`. The agent's `screen_ask` uses 3 per thousand, so a
  blinking caret no longer costs a model call; the step records `changed_per_thousand`, and `screen_ask` with
  `fresh: true` always reads again.

## 0.2.4 - 2026-12-11

- `windows_list` leaves out windows smaller than 32 pixels on a side unless minimized (BUG-050): a 16x16 helper
  window was answered to the person as an open window.
- `motus update` returns to a caller that reads its output through a pipe (BUG-048): the update no longer passes its
  standard handles to `motus restart`, so the new `motus run` does not hold the caller's pipe open. It also starts
  `motus restart` out of the caller's job when the job allows it, so `Start-Process -Wait` on `motus update` can return.
- An objective ends with `needs_operator` after three steps answer `elevated_window` (BUG-037), instead of
  running to the step limit: only the person, or a Motus started elevated, can act on an elevated window.

## 0.2.3 - 2026-12-11

- `keyboard_type_text` and `keyboard_type_file` stop when another window takes the front while they type (BUG-045):
  the answer is `partial` (or `interrupted` with nothing typed), code `focus_moved`, with how many characters
  landed and which window took the front. Before, the rest of the text went to whichever window was in front.
- `motus clipboard copy|read|paste`: the running Motus's clipboard from the command line, as `Get-Clipboard` and
  `Set-Clipboard`. `copy` takes standard input or `--file`; `paste` copies and presses Ctrl+V in the window in front,
  or in `--window <id>` / `--name <app>` brought to the front first, inside one desktop turn released at the end. The
  text goes through no agent; `copy` and `paste` print counts, never the text.
- Motus keeps its data in `%LOCALAPPDATA%\Motus` (was `%APPDATA%\motus`). The first start copies from the old folder
  what the new one lacks, never overwriting a file already there and never changing the old folder, and notes it in
  `carried-over.txt`; the sealed credential and token still open (same user, same machine). `motus status` shows the
  folder and names the old one while it exists. `MOTUS_HOME` is unchanged.
- The tray icon has a "Borde de Motus" submenu: the glow's width (off, 20, 40, 60 or 80 px) and the colour of each
  mode (blue, orange, purple, sky blue or yellow). A choice applies at once, with no restart, and is written to
  `config.toml` (`indicator.border_pixels`, `colour_tools`, `colour_hybrid`, `colour_agent`), keeping the file's
  comments.
- Motus's own agent minimizes, maximizes, restores and closes a window with `windows_set_state` and
  `windows_close`, as the harness does, instead of moving the pointer to the frame buttons. The built-in `desktop`
  agent has both; an agent a person defines lists them. An objective that may only read, and an acquisition, change
  no window.
- The installer says Motus starts at sign-in when the Run key holds it, instead of only when `-Autostart` was passed.

## 0.2.2 - 2026-12-11

- Every notification is off by default (operator, 2026-12-11): `indicator.announce_callers` (which application is
  using Motus), `announce_acts` and the new `announce_notices` (what needs you) each turn one on. The tray menu
  still counts what waits for you.
- `motus update` and *Buscar actualizaciones* in the tray menu: when a newer release is published, it is downloaded,
  checked against its published SHA-256, put in place of the running program (the old one kept as
  `motus.exe.<version>.bak`) and Motus restarts from it. `motus update --check` only says whether one exists.
- `install.ps1 -UpdateRunning` names the copy it replaced outside its folder as a second copy that may be deleted.

## 0.2.1 - 2026-12-11

- `motus autostart on|off|status`: Motus starts when you sign in (the user's Run key, no administrator rights).
- `motus restart`: the running Motus quits over its control pipe and this program starts in its place; the control
  pipe answers a new operation, `quit`.
- The act notice of 0.2.0 is off by default: the notice that names the application using Motus, once and again only
  after 5 minutes without it, is the one left. Turned on (`indicator.announce_acts = true`) it comes once for a run
  of acts and when the mode changes, not each time the glow comes back up: one per act covered the screen in
  captures.
- `motus serve` starts the server again, as `run` does, with a notice; it is removed after 2027-01-31.
- `install.ps1` puts its folder first on the user PATH and warns when another `motus.exe` still answers; it moves a
  running file aside instead of failing, restarts the running Motus, and takes `-UpdateRunning` (replace a Motus
  running from another folder) and `-Autostart`.

## 0.2.0 - 2026-12-11

- The modes of Motus (`server.mode` in `config.toml`): `tools` offers a harness the desktop tools only, `agent` only
  Motus's own agent (objectives, missions, operations), `hybrid` (the default) both. `motus status` shows it.
- The hybrid mode lets the harness and Motus's agent talk while an operation runs: `motus_message` sends words to
  one of your running operations, its agent reads them before its next model request, and what it answers with
  `message_caller` is in `messages_to_caller` of `motus_operation` (`messages_unread` counts what it never read).
- The debugger mode records every request to the model and its answer for fine-tuning, sealed with DPAPI, in
  `debug\` of the data folder; `motus debug` turns it on and off and exports it.
- A soft glow on the edge of the screen replaces the red border while Motus acts (`indicator.border_pixels`, 40 by
  default). Its colour says who decided the act: blue when a harness called a tool, purple when Motus's agent works
  on an objective, orange once the harness talks with that agent (`indicator.colour_tools`, `colour_agent`,
  `colour_hybrid`, `#RRGGBB`).
- When the glow comes up, a notification from "Motus" names the act and its mode, "Clic · modo herramientas"
  (`indicator.announce_acts`). `motus.exe` carries a version resource, so Windows names it Motus, not motus.exe.
- `motus tool <name> [json]` calls one MCP tool of the running Motus; `--batch` runs one call per stdin line in one
  process, `--images <dir>` writes the pictures.
- A cosmetic setting out of range (the glow's width or times, the recording rate, a colour) takes its default and a
  warning in `motus status` and `motus doctor` instead of stopping Motus (BUG-046).
- A `motus mcp stdio` process that ended loses its desktop turn and its place in the queue at once, not after
  5 minutes (BUG-047).
- Missions (`motus_mission_submit`, contract `mission/1`) with a budget, checkpoints, approvals and resume.
- The agent can click an exact label read by OCR (`screen_click_label`) and bring a window to the front.
- An acquisition that reaches a sign-in (a password field, or the source's sign-in page such as
  `accounts.google.com`) stops with `waiting_for_person`, keeps nothing of that window, and tells the person with
  a notice naming `motus acquisitions resume <id>`. Left 30 minutes without a resume, it ends
  `person_not_available`.
- An ended acquisition whose requester never confirmed delivery keeps its evidence on this machine for
  `[acquisition] spool_days` (1 to 365, 7 by default); then its readings, records and hand-off folder are
  deleted and its response says `expired`. Swept when Motus starts and at each submit. A paused acquisition
  whose evidence is gone is not taken up again.
- `[acquisition.origins]` in `config.toml` names where a source lives on this machine (`gmail =
  "http://127.0.0.1:8123"` for a local test site): an acquisition opens it and its origin checks follow it. A
  value that is not a scheme, a host and a port rejects the request with `source_not_configured`.
- An acquisition the person's input, the session lock or the emergency stop pauses ends `interrupted`
  with that cause, and `motus acquisitions resume <id>` takes it up again under the same id, once the
  desktop is free for Motus and once per pause. A requester takes up only a pause it asked
  (`motus_cancel` with `pause`, then with `resume`). The duration limit counts executing time only.
- An accepted acquisition starts on the desktop: Motus opens a new Edge window on the source's origin and runs
  the acquirer there with the platform's model, bound to that window (another window is neither listed, read
  nor acted on; input goes only while it is in front). A desktop that is paused or stopped, Edge not found or
  no AI key ends the execution `failed` with that reason, before anything is opened.

- An acquisition is taken only from a requester listed in `[acquisition.requesters]` (`sounding = ["gmail"]`)
  or admitted by the person: an unlisted requester is rejected `requester_not_admitted` and leaves an approval
  request (`motus approvals approve <id>`), which admits that requester for that source from then on. It is
  rejected `model_not_platform` when `ai.base_url` is not the platform's. `[acquisition] mark_read = "deny"`
  rejects a request that asks to open messages; with `allow` (the default) a message it opens is reported as
  marked read (`opening_marks_read`).

- `motus_submit` takes an evidence request of the contract `acquisition/1` (`acquisition`, given alone) from a
  local client that declared its name, and answers the contract's response under `acquisition`. The same
  `request_id` from the same client answers the same execution; another body is rejected `request_id_reused`.
  `motus_operation` reads an acquisition again, for its requester only, with `records_from` / `records_limit`.
  Motus does not read a source yet: an accepted request's execution ends `failed` with `acquirer_not_built`.
  The operations database moves to schema 12 (table `acquisitions`).
- An acquisition keeps what it reads and the records it builds in a spool of its own, `acquisitions/<execution_id>/`
  under the data folder (`handoff_dir` in the response). `motus_operation` pages its records; `motus_cancel` with
  `delivered: true` deletes Motus's copy once the requester took them (limitation `delivered`). The agent loop has
  an acquisition mode (tools `evidence_add`, `evidence_limit`): a record's text is lines Motus read, copied, never
  written by the model, with `content_sha256` over them; fields the model names are listed in `derived_fields`
  and kept out of the step history. The loop is not started on the desktop yet (slice A4).
- The red border stays up for a whole objective: from its first act to its end, however long the model
  thinks between acts, instead of fading between them. It goes 1.5 s after the last act (`indicator.border_linger_ms`
  now defaults to 1500, from 500), and at once on the emergency stop.
- After 30 seconds without an action, the next action that sends input opens with a gesture: the red border
  comes up and the pointer makes a fast, uneven zigzag or an oval of one or two turns that never closes, of a
  random size, then the action runs from where the pointer was. Input from the person during the gesture stops
  the action. The action's report and its step row say which gesture it was (`start_gesture`).
- One Motus per Windows user, in the notification area: `motus mcp stdio` starts it when none is running and
  sends every call to it, instead of building an engine of its own; `--own-engine` keeps the old behaviour.
  `motus run`, `motus` alone or a double click while a Motus runs start nothing more.
- `task install` installs the program from the checkout with `cargo install --locked`.
- The Motus that `motus mcp stdio` starts no longer holds the client's pipes, so the client sees the end of the
  stdio server's output when it closes.
- A failed or refused step of an objective keeps the tool's reason (`detail`, at most 300 characters), and
  `motus operations show` prints it under the step as `why:`.
- `motus ai key set` at a terminal takes the key typed or pasted, showing `aik_` and four characters and masking
  the rest, instead of refusing it; a stored key is named as `aik_` with four characters at each end.

## 0.1.1 - 2026-12-03

- An objective that meets an elevated window (Device Manager, for example) is told `elevated_window` when it tries to act on it, instead of being sent to read it again.
- Motus's model calls trust the Windows certificate store in addition to the built-in roots, and honour HTTPS_PROXY/NO_PROXY and the Windows system proxy when MOTUS_AI_PROXY is not set; a failed certificate or proxy is reported as 	ls: or proxy:.

## 0.1.0 - 2026-12-03

The first public version.

- The MCP server on `127.0.0.1` (Streamable HTTP behind a token) and over stdio: screen capture, the window list,
  the map of a window's controls, pointer, keyboard, and actions on a control without the pointer.
- The person comes first: keyboard or mouse input pauses the agent; a red border marks the screen from half a
  second before an action to half a second after it; a tray icon says who is using Motus.
- Motus's own agent, optional, with a credential of the model platform: `motus do`, `motus_execute`,
  `motus_submit`; operations that can be paused, resumed and cancelled; scheduled jobs; approval by the person of
  what the policy refuses.
- The credential is stored from the tray menu or with `motus ai key set`, sealed with Windows DPAPI.
- Double-clicking `motus.exe` starts the server with the tray icon and no console window.
- Installation by a PowerShell script from the GitHub release, or with `cargo install --git`.
- AutoItX 3.3.18.0 travels inside the program under the AutoIt licence, whose text is in the repository and
  attached to the release.
