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

One verdict (`VerdictEvent`), handed in by the caller: verdict (`LAND` or
`FIX`), reviewer (`by`) and timestamp (`ts`). A verdict of a job also
names `order_id`, `slice_id` and `request_id`, all three: rounds are counted per
slice. `request_id` is the attempt that was reviewed, not the review job. A
review outside a job names no order.

`by` is `<login>@<forge host>` in lower case, as in `ada@git.example.org`, or
`renovate[bot]@git.example.org` for a bot the forge names so; a
program without a login of its own is written as the login it runs for, and
`session_id` says which session it was. Writing refuses anything else, an empty
`by` too (`check_by`, for other journals that name a person). Older lines are
read as they are.

Also optional, and only together and with `request_id`: the reviewed commits
(`base` and `tip`) and the reviewer's `maker` and `session_id`. The shape is
`schemas/verdict-event.schema.json`; `examples/` holds one line of each kind.

A verdict is *bound* when `base`, `tip`, `maker`, `session_id` and `request_id`
are all there, `base` and `tip` are different full commit ids and `request_id`
has no leading or trailing space (`VerdictEvent::is_bound`). A new verdict with
only some of `base`, `tip`, `maker` and `session_id` is refused. A line already
in a journal with only some of the five, or with none (every record written
before them), is read and is not bound. Unknown fields are kept; a `version`
other than `1` is refused. Whoever decides about a commit asks for bound
verdicts only (`load_bound_verdicts`) and compares `base` and `tip` with the
commit in hand.

The outcome of an attempt is the factory's report, and nothing else: this crate
never derives one (a `LAND` verdict is not a landing). A report is JSON with
`version` (`1`), `order_id`, `slice_id`, `request_id`, either `landed_commit` or
`not_landed_reason`, and, where the attempt got that far, `review` (`verdict`,
`base`, `tip`) and `check` (`green` or `red`). Unknown fields are kept; an
unknown version is refused, and so is a `landed_commit` beside a `FIX` review or
a red check. The shape is `schemas/outcome-event.schema.json`.

`slice_closed: true` says that no further attempt at the slice follows (given up
or superseded); absent or `false` leaves it open. A landing closes its slice by
itself, so `slice_closed: false` beside `landed_commit` is refused.

## Output

One JSON line per event appended to a file and fsynced (`append_verdict`,
`record_outcome`). Writers take an exclusive lock
on `<file>.lock` and readers a shared one, so several processes may share one
file.

A last line without its newline that is not a whole JSON value was never
acknowledged: readers ignore it, the next writer moves it to `<journal>.torn`,
and both warn on standard error. A whole value without its newline is read and
the next writer completes it. An append that fails leaves the journal as it was.
A symlinked journal is locked and written where it points.

A bound verdict is recorded once: the same request, session,
`base`, `tip` and verdict again writes nothing (`ts` is not compared), and the
other verdict for them is refused, as is another `order_id`, `slice_id`, `maker`
or `by`; the refusal names the reviewer the journal holds. A line whose `by` is
from before its one spelling is not compared, and a repeat names what it says.
Another session on the same request is a second review and is kept. Unbound
verdicts are all appended.

A recorded outcome (`record_outcome`) is the report plus `"event": "outcome"`
and `ts`; a line without `event` is a verdict. A report already in the file
writes nothing. A slice is given up by sending its last outcome again with
`slice_closed: true`. A landing is a fact read back from main: it is always
recorded, whatever the verdicts or an earlier report say, and never taken back.
Nothing else follows a report of the same `request_id`: another one that leaves
the slice open is refused, as is one that did not land after a landing.

A request can so have several lines. Count requests, not lines: the last outcome
of a request counts, except that a landing stays (`counting_outcomes`).

An outcome carries `disagreement: true` when a `FIX` stands beside a `LAND` or a
landing among the verdicts on its request, the reported one included. The order
of arrival makes no difference: the line carries the mark if the file shows it
when written, and `load_events` sets it from verdicts that came later. Where
outcomes and verdicts are in two files, join the events and call
`mark_disagreements`. Nothing between two messages refuses a landing; a report
that contradicts itself is refused.

## Reading

No line fails a whole read. `load_events` returns each line as one of:

| Event | Line |
|---|---|
| `Verdict`, `Outcome` | current form |
| `OldVerdict` | names an order without `slice_id` or `request_id` |
| `OldOutcome` | lacks one of the three ids and meets every other rule; carries the whole line |
| `Broken` | cannot be read: its number (from 1) and the reason |

The caller decides what to count. `load_verdicts` (old form too),
`load_outcomes` (current form) and `load_bound_verdicts` read one kind and name
what they leave out unread on standard error. A broken line blocks no writer
either: it is kept, and new lines follow it.

## Command

    caie verdict [<order-id>] LAND|FIX --by <login>@<forge host> --events FILE
                 [--slice-id S --request-id R] [--base ID --tip ID --maker M --session-id S]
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
