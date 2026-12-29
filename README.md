# dechrono

**Find what will silently change when you move a Rust project from chrono to jiff.**

[繁體中文](README.zh-TW.md)

`chrono` was marked unmaintained in November 2026 ([RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html)). [jiff](https://github.com/BurntSushi/jiff) is one of the two replacements the advisory names, and a good library. Most of the move is easy, because the compiler shows you every line that has to change.

This tool is about the rest: lines that compile after the obvious rewrite and then do something else.

| | chrono | jiff |
|---|---|---|
| three days and five minutes apart | `(b - a).num_days()` is `3` | `a.until(b)?.get_days()` is `0` |
| `"%+"` | `2024-03-10T14:07:08+00:00` | `%+` |
| reading `03.5` with `%S.%f` | 3.000000005 seconds | 3.5 seconds |
| JSON of a UTC time | `"…08.100Z"` | `"…08.1Z"` |
| reading `"…T01:02:03+08:00"` as a time without a zone | an error | `01:02:03`, the offset is dropped |
| one day after a UTC time | the next day | a panic |

Every row is something dechrono finds in your code.

## Use it

```
cargo install --git https://github.com/nullmax001-cyber/dechrono
cd your-project
dechrono
```

You need Rust 1.88 or newer. It reads your source and prints. It changes nothing, runs none of your code and does not use the network.

```
Silent: compiles, and gives a different result

  format (1): this format string prints something else in jiff
    use the respelled format string if one is shown; otherwise pin the output with a test before you migrate
    src/export.rs:41:22  let stamp = now.format("%c").to_string();
        "%c" of 2024-03-10T06:07:08.007Z: chrono `Sun Mar 10 06:07:08 2024`, jiff `2024 M03 10, Sun 06:07:08`; "%a %b %e %H:%M:%S %Y" prints what chrono printed
…
504 lines using chrono in 60 files (446 read). 45 silent, 13 runtime, 37 to decide.
```

- `dechrono --markdown` writes a checklist for your issue or pull request.
- `dechrono --check` exits with 1 while something silent or runtime is left. Put `// dechrono: ok` on a line you have dealt with.
- `dechrono format '%c'` and `dechrono parse '%d/%m/%y' '01/02/69'` try one string in both libraries.
- `dechrono explain` runs the proof behind every rule.
- `--json` is there for other tools, and for coding agents that do the rewrite.

**Already moved?** Run it anyway. It also reads jiff code, and reports units that are always 0, days added to a `Timestamp` or asked of the time between two, and format strings jiff does not know.

## Why you can believe it

Nothing here is a list of differences somebody remembered. dechrono contains both libraries.

- Each format string found in your code is run through chrono 0.4 and jiff 1 on eight times, chosen to show padding, fractions, two-digit years and odd offsets. A replacement is only suggested if it printed the same text for all of them.
- Each rule has a proof that runs both sides. The tests fail if the two sides agree, and they run every Monday against the newest releases.

### Checked against bugs people fixed after moving

We looked for projects that moved in November and December 2026 and then fixed something the move had changed. We ran dechrono on the commit before each move.

| Project | What was fixed after the move | Reported on the code before |
|---|---|---|
| [rustrade](https://github.com/Niqnil/rustrade/commit/7e2e2a3) | times just before 1970 landed in the wrong candle | yes, `before-1970`, at all four places in the fix |
| [baukit](https://github.com/PatrickKoss/baukit/commit/acd237bba) | the same, in a job scheduler | yes, on the line itself |
| [omni-dev](https://github.com/rust-works/omni-dev/commit/5521ddd3) | JSON times lost their trailing zeros | yes, `serde-output`, on the field |
| [omni-dev](https://github.com/rust-works/omni-dev/commit/cc83b8a2) | an epoch past year 9999 became 1970 | yes, `epoch-range`, in the same file |
| [vmark](https://github.com/xiaolai/vmark/commit/c7baee08) | malformed expiry times were accepted, long fractions refused | yes, `rfc3339-parse`, in 4 of the files |
| [santacita](https://github.com/itwormz/santacita/commit/82abad2) | exported times lost their offset | yes, `rfc3339-parse`, in the same file |
| [itd-odd-save-manager](https://github.com/andromarces/itd-odd-save-manager/commit/797cc92) | folder names used another local time than Windows shows | **no** |

This is how the rules were tuned, not an independent benchmark: `rfc3339-parse` and `epoch-range` exist because of these fixes.

## What it does not do

- **It has no type checker.** It follows types through imports, signatures, fields, aliases and constructors. A value that arrives through a generic, a macro or another crate's method can be missed. No findings does not mean no differences.
- **It does not rewrite code.** The compiler guides you through that part, and a coding agent does it well. Give the agent the checklist.
- **It reports what can differ, not what matters to you.** `before-1970` is noise if you only handle new times.
- `rkyv`, locales (`format_localized`), `DurationRound` and leap-second arithmetic are not covered.
- It compares with jiff only, not with `time`.
- The table of crates that support jiff was read from crates.io on 2026-12-27 and ages.
- dechrono depends on chrono, on purpose. `cargo deny` will say so if you add this repository to a workspace; install it as a tool instead.

## Rules

| Rule | Level | |
|---|---|---|
| `format`, `format-unknown` | silent | a strftime string prints something else |
| `parse` | silent | the same text is read as another value |
| `parse-rejected` | runtime | text that chrono read is refused |
| `display`, `duration-display`, `weekday-debug` | silent | `{}`, `{:?}` or `to_string()` changed |
| `rfc3339` | silent | `Z` for `+00:00`, and a `[zone]` suffix |
| `rfc3339-parse`, `fromstr` | silent | other rules for what is valid |
| `serde-output`, `serde-input` | silent | JSON you write, JSON you accept |
| `num-units` | silent | totals became components |
| `zoned-days` | silent | 24 hours became a calendar day |
| `local-gap` | silent | skipped and repeated local times are resolved |
| `before-1970` | silent | rounding of negative times |
| `timestamp-days` | runtime | a panic |
| `epoch-range`, `min-max` | runtime | years after 9999 |
| `format-dynamic`, `serde-with`, `public-api`, `dependency` | decision | needs a person |
| `jiff-span-get`, `jiff-format` | silent | in code that already uses jiff |
| `jiff-timestamp-days`, `jiff-until-unit` | runtime | in code that already uses jiff |

## How this is made

One maintainer, with AI tools writing much of the code. That is a reason to check it, which is why every rule is a program you can run and not a sentence you have to trust. If it misses something in your project, [tell us the line](CONTRIBUTING.md): that is worth more than a patch.

MIT licence. Not affiliated with chrono or jiff.
