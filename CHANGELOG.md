# Changelog

## 0.1.0 (not released yet)

First version.

- Scans Rust source for places where chrono and jiff disagree, in three levels: silent, runtime, decision.
- Runs every format string it finds through both libraries, and suggests a respelling only after checking it.
- Reads code that already uses jiff for three common mistakes.
- `format`, `parse` and `explain` commands.
- Text, Markdown and JSON output, and `--check` for CI.
- Compared chrono 0.4.46 with jiff 1.1.1.
