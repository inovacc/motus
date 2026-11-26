# Motus: demo cases of the build governor
<!-- rev:001 (RFC 3339) 2026-11-26T02:52:59Z -->

Three small Cargo projects and the cases that drive `motus build` through them with the real
Cargo. The runner is a test of the program, `crates/cli/tests/demo.rs`: it copies the projects to
a temporary folder and sets `MOTUS_HOME` there, so nothing under the real data folder and nothing
in this folder is touched.

```powershell
cargo test -p cli --test demo -- --nocapture
```

| Project | What it is for |
|---|---|
| `hello/` | One binary, no dependencies. First build, stats, the current workspace kept by `target clean`. |
| `workspace/` | Two crates (`greeter` library, `cli` binary) and a `motus.toml` with `jobs = 1`, `incremental = true` and a key a repository may not set. Run from a member folder to see the root found. |
| `broken/` | Does not compile. Cargo's error must show and exit 101 must come back. |

| Case | Shows |
|---|---|
| 1 | `build doctor` in `hello`: Cargo found, the project found, its target directory not created yet |
| 2 | First build: managed directory and marker made, no `target` in the project, the binary there, a run recorded |
| 3 | A workspace member: the root is the workspace, `motus.toml` lowers the jobs to 1, the key it may not set is named in a warning |
| 4 | `--jobs 3` does not raise the 1 of `motus.toml`; `--jobs 1` lowers a cap of 2 |
| 5 | The project that does not compile: Cargo's text, exit 101, a record with `exit_code` 101 |
| 6 | `build target stats`: the directories and the last runs |
| 7 | `build metadata`: nothing but Cargo's JSON on stdout, nothing recorded |
| 8 | sccache off and a `RUSTC_WRAPPER` inherited from the shell that does not exist: the build still runs |
| 9 | `build target clean`: a dry run by default, the age rule, a directory without a marker left, the current workspace kept, `--delete` removes only the stale managed ones |

Left out of the source's cases: the rebuild through a real sccache (it needs the program
installed and its server), the `config` commands (not in Motus) and the two cases of builds on
other machines (later deliverables).
