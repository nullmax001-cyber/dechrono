# Contributing

The most useful thing you can send is a difference that dechrono missed: what the code did with chrono, what it does with jiff, and the line that caused it. Open an issue with those three things. No patch needed.

## Adding a rule

1. Add it to `RULES` in `src/rules.rs`, with a `proof` that runs both libraries. The test suite runs every proof and fails if a silent rule shows no difference, so a rule cannot be a guess.
2. Report it from `src/scan.rs`.
3. Add a line to `tests/fixture/src/` with a `//~ rule-id` mark, and a similar line without a mark that must stay quiet. The test compares both ways.

```
cargo test
cargo clippy --all-targets
cargo fmt
```

A rule should name something that compiles and goes wrong. What the compiler already reports is left to the compiler.

## False alarms

These count as bugs. Send the line and the types involved.

## AI tools

This project is written with AI tools, and patches written with them are welcome. You answer for what you send: run the tests, and say in the pull request what you checked yourself.
