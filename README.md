# caie: Events

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Events: the events of the `cai` family, appended as JSON lines: reviewer
verdicts (`LAND`/`FIX`) per order, joined by `cai report`, and the final outcome
of each attempt as the factory reports it.

CI is declared in `.ci/ccid.toml` and rendered to `.forgejo/workflows/ci.yml`.
Releases are declared in `.ci/release.toml` and cut on demand through `cidr` as a forge-only release (tag `caie-v<version>`, source archive `caie-<version>-src.tar.gz`, no external registry).

## Input

Three ids with three meanings run through every event of a job: `order_id` is
what was asked for, `slice_id` one piece of it that lands, `request_id` one
attempt at that piece.

One verdict (`VerdictEvent`), handed in by the caller: order id (`order_id`),
verdict (`LAND` or `FIX`), reviewer (`by`, optional), timestamp (`ts`) and the
slice reviewed (`slice_id`, optional). Also
optional, and only together: the reviewed commits (`base` and `tip`), the
reviewer's `maker` and `session_id`, and the `request_id` of the attempt. The
shape is `schemas/verdict-event.schema.json`; `examples/` holds one line of each
kind.

A verdict is *bound* when all five are there, `base` and `tip` are different
full commit ids and `request_id` has no leading or trailing space
(`VerdictEvent::is_bound`). A new verdict with only some of the five is refused.
A line already in a journal with only some of them, or with none (every record
written before them), is read and is not bound. Unknown fields are kept; a
`version` other than `1` is refused. Whoever decides about a commit asks for
bound verdicts only (`load_bound_verdicts`) and compares `base` and `tip` with
the commit in hand.

The outcome of an attempt is the factory's report, and nothing else: this crate
never derives one (a `LAND` verdict is not a landing). A report is JSON with
`version` (`1`), `order_id`, `slice_id`, `request_id`, either `landed_commit` or
`not_landed_reason`,
and, where the attempt got that far, `review` (`verdict`, `base`, `tip`) and
`check` (`green` or `red`). Unknown fields are kept; an unknown version is
refused, and so is a `landed_commit` beside a `FIX` review or a red check. The
shape is `schemas/outcome-event.schema.json`.

## Output

One JSON line per verdict appended to a file and fsynced (`append_verdict`),
with `by` omitted when empty; all verdicts loaded back (`load_verdicts`).
Writers take an exclusive lock on `<file>.lock` and readers a shared one, so
several processes may share one file.

A last line without its newline that is not a whole JSON value was never
acknowledged: readers ignore it, the next writer moves it to `<journal>.torn`,
and both warn on standard error. A whole record without its newline is read and
the next writer completes it. A whole value that is refused, and any broken line
that ends in a newline, is an error. An append that fails leaves the journal as
it was. A symlinked journal is locked and written where it points.

A verdict with a `request_id` is recorded once: the same request, session,
`base`, `tip` and verdict again writes nothing (`ts` is not compared), and the
other verdict for them is refused, as is another `order_id` or `slice_id`.
Another session on the same request is a second review and is kept. Verdicts
without `request_id` are all appended.

A recorded outcome (`record_outcome`) is the report plus `"event": "outcome"`
and `ts`; a line without `event` is a verdict. There is one outcome per
`request_id`: the same report again writes nothing, a different one is refused.
So is a report that contradicts the latest bound verdict the file holds for that
request: landed against a `FIX`, another verdict on the same commits, or
another order or slice.
`load_verdicts`, `load_outcomes` and `load_events` read one kind or both.

## Command

    caie verdict <order-id> LAND|FIX --by <reviewer> --events FILE
                 [--slice-id S] [--base ID --tip ID --maker M --session-id S --request-id R]
    caie outcome --events FILE [--from REPORT]
    caie list --events FILE [--json] [--bound]

`outcome` reads the factory's report from a file or standard input. `list`
prints one tab-separated line per event, or with `--json` an array in which each
verdict also carries `bound`; `--bound` lists only verdicts bound to a commit.
Exit status: 0 done, 1 refused or failed, 2 wrong arguments.

## Where it runs

As the `caie` program, or inside a process that depends on the `caie` crate.
The command line is the `cli` feature, on by default so that the program builds;
a library user depends on the crate with `default-features = false` and compiles
no command-line parser. State stays in the caller's `events.jsonl` file; `caie` holds none of its own.

## What it adopts

Moved from `corbet-ai/cai` letter `e`, using `serde_json` JSON-lines formatting,
the file locks of the Rust standard library, `clap` for the command line (feature `cli`) and
`jsonschema` to check the examples in the tests.

## Fixtures

`examples/` (checked against `schemas/` and the reader by `tests/examples.rs`),
the round-trip unit test in `src/lib.rs`, and `tests/`.

## State

The crate was named `cai-e` in `corbet-ai/cai` (`e/`), which still carries its
own copy, as do the readers in `caiu` and `cail`. Those copies take no lock and
fail on an outcome line. Until they read through this crate, record outcomes in
a file of their own, not in the verdict file they read.

## Licences

`LGPL-3.0-only WITH LGPL-3.0-linking-exception`. See [LICENSE](LICENSE).
