# am-util

Host utilities shared by the harnesses. They name no application: each is a port with a real and a test adapter, or
a small helper the harnesses would otherwise each keep a copy of.

## Crates

| Crate | What it is |
|---|---|
| `am-host-util` | `Clock` (`SystemClock` / `FixedClock`: time since the epoch, a monotonic reading, the process id, local time, a wait), `Civil` calendar time (UTC, or local through libc's `localtime_r`), `ProcessRunner` (`SystemRunner` / `FakeRunner`: run to the end, read stdout as it comes, or start a program for a conversation over its pipes), the atomic `write_text`, `closed_set!` for enums of stored names, and `Layers` for configuration merged from several TOML documents with an explain view, and `written_files`: the files a shell command writes (redirections, `tee`, `sed -i`, `perl -i`, `mv`, `cp`, `rm`, `truncate`, `dd of=`, through `cd`, wrappers and `sh -c`), read without running it |

## Gate

`nix flake check` (fmt, clippy pedantic with `-D warnings`, rustdoc, tests, ast-grep rules, taplo, cargo-deny and the
names check). Inside amon: `devenv shell`, then `nix flake check` in this folder.

## Licence

MIT or Apache-2.0, at your option.
