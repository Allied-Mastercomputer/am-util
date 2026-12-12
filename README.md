# am-util

Host utilities shared by the harnesses. They name no application: each is a port with a real and a test adapter, or
a small helper the harnesses would otherwise each keep a copy of.

## Crates

| Crate | What it is |
|---|---|
| `am-host-util` | `Clock` (`SystemClock` / `FixedClock`: time since the epoch, a monotonic reading, the process id, local time, a wait), `Civil` calendar time (UTC, or local through libc's `localtime_r`), `ProcessRunner` (`SystemRunner` / `FakeRunner`: run to the end, read stdout as it comes, or start a program for a conversation over its pipes), the atomic `write_text`, `closed_set!` for enums of stored names, and `Layers` for configuration merged from several TOML documents with an explain view, and `written_files`: the files a shell command writes (redirections, `tee`, `sed -i`, `perl -i`, `mv`, `cp`, `rm`, `truncate`, `dd of=`, through `cd`, wrappers and `sh -c`), read without running it; and the project layout shared by every application (below) |

## The project layout

An application is installed once per machine; its projects are folders found by a marker file.

| Item | What it gives |
|---|---|
| `AppDirs::new(app, &Env)` | `config`, `data`, `state`, `cache` under the `XDG_*` variables (spec defaults under `HOME` when unset, empty or relative) and `runtime()` (`$XDG_RUNTIME_DIR/<app>`, else a private temp folder); `ensure_runtime()` makes it 0700 and refuses one open to others |
| `locate(&Marker, Start)` | the project: a flag, else an environment variable (each must hold the project file), else the nearest `<app>.toml` (or a legacy name) walking up from the current folder, stopping after the home folder; a marker inside the state folder (`.<app>/`) never counts; `Located::Global` when there is none |
| `ProjectId`, `ensure_id`, `new_id`, `read_id` | a random id in `<root>/.<app>/id`, so a moved project keeps its history; a copy gets a new one |
| `members`, `member_of` | member folders by `/`-separated patterns with `*` (hidden folders skipped; none listed = the project itself), and the member holding a folder |
| `Registry` | `<state>/projects.toml`: id → path, name, opened, pinned, archived, trusted; `note` tells a new, known, moved or copied project; every change under a lock, written atomically |
| `untrusted_keys` | removes the keys that start programs or load code (dotted patterns, `*` for one key of a table or every element of an array) from a project layer that is not trusted, and lists them for explain |

## Gate

`nix flake check` (fmt, clippy pedantic with `-D warnings`, rustdoc, tests, ast-grep rules, taplo, cargo-deny and the
names check). Inside amon: `devenv shell`, then `nix flake check` in this folder.

## Licence

MIT or Apache-2.0, at your option.
