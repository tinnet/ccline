# CLAUDE.md

## Project Overview
`ccline` — Rust CLI that serves as Claude Code's status line. Reads JSON from stdin, outputs ANSI-formatted status line.

## Build & Test
- `cargo build` / `cargo build --release`
- `cargo test`
- `mise run bench` — benchmark against bash baseline

## Architecture
Single file: `src/main.rs`. No CLI args, no config. Hardcoded layout.

## Input
JSON on stdin from Claude Code. Full schema: https://code.claude.com/docs/en/statusline#available-data

Key fields used: `workspace.current_dir`, `model.display_name`, `effort.level`, `cost.total_cost_usd`, `context_window.used_percentage` (relative to the auto-compact window since Claude Code v2.1.336, so no window size is shown next to it), `rate_limits.five_hour.used_percentage`, `rate_limits.seven_day.used_percentage`, `rate_limits.*.resets_at`, `rate_limits.spend_limit.*`

## Output
Pipe-separated ANSI line: `Model (effort) | ◆ path | branch* | % ctx | %/5h %/7d (↻time once ≥80%) | $used/$limit/period | ~$cost` (◆ = per-repo shape × color mark, hashed from the repo folder name; rate limits only appear on Pro/Max, each window independently; the spend limit only appears behind a Claude apps gateway, as `% spend` until dollars arrive)

Note: `context_window.total_input_tokens`/`total_output_tokens` are the tokens in the current context (last API response), not session totals, so they are not shown.

`docs/example.svg` shows the colored output in the README. Update it whenever the layout changes.

## Benchmarking
`mise run bench` benchmarks the Rust binary against `bench/ccline.sh` (the equivalent POSIX shell script) and other status line tools using hyperfine.
When changing the output format of `ccline`, always update `bench/ccline.sh` to match.
The sample JSON input (`bench/bench-input.json`) must include all fields the binary reads. The bench task rewrites its `current_dir` to the checkout, so the git work is part of the measurement.

## Testing
Integration tests in `tests/cli.rs` use `assert_cmd` to invoke the binary and pipe JSON on stdin. Tests assert on stdout content including ANSI escape codes.

## Releasing
Releases are managed by cargo-dist. To release:
1. Bump version in `Cargo.toml` and `plugin/.claude-plugin/plugin.json` (a test enforces they match)
   and move the `[Unreleased]` notes in `CHANGELOG.md` under a new version heading (cargo-dist uses that section as the GitHub release notes)
2. `git commit && git tag v<version> && git push && git push origin v<version>`
3. GitHub Actions builds binaries for macOS, Linux, and Windows
4. Install via `mise use -g github:tinnet/ccline`

## Claude Code plugin
`.claude-plugin/marketplace.json` makes this repo a plugin marketplace; the plugin itself lives in `plugin/`.
- `plugin/scripts/install.sh` (run by a SessionStart hook) downloads the cargo-dist release archive for `v<plugin.json version>` into `${CLAUDE_PLUGIN_DATA}/bin`. It relies on cargo-dist's asset names (`ccline-<target>.tar.xz` / `.zip`), so keep the `targets` in `dist-workspace.toml` in sync with its target detection.
- Plugins can't set `statusLine`, so `/ccline:setup` (`plugin/skills/setup/SKILL.md`) writes it to the user's settings.
- Validate with `claude plugin validate . && claude plugin validate ./plugin`.
