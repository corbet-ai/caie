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

One verdict (`VerdictEvent`), handed in by the caller: order id (`order_id`),
verdict (`LAND` or `FIX`), reviewer (`by`, optional) and timestamp (`ts`). Also
optional: the reviewed commits (`base` and `tip`), the reviewer's `maker` and
`session_id`, and the `request_id` of the attempt. The shape is
`schemas/verdict-event.schema.json`; `examples/` holds one line of each kind.

`base` and `tip` are full commit ids and come together. A verdict with them is
*bound* to that change; one without them (every record written before them) is
read as before and is not bound (`VerdictEvent::is_bound`). Whoever decides
about a commit asks for bound verdicts only (`load_bound_verdicts`) and compares
`base` and `tip` with the commit in hand.

The outcome of an attempt is the factory's report, and nothing else: this crate
never derives one (a `LAND` verdict is not a landing). A report is JSON with
`version` (`1`), `request_id`, either `landed_commit` or `not_landed_reason`,
and, where the attempt got that far, `review` (`verdict`, `base`, `tip`) and
`check` (`green` or `red`). Unknown fields are kept; an unknown version is
refused. The shape is `schemas/outcome-event.schema.json`.

## Output

One JSON line per verdict appended to a file and fsynced (`append_verdict`),
with `by` omitted when empty; all verdicts loaded back (`load_verdicts`).
Writers take an exclusive lock on `<file>.lock` and readers a shared one, so
several processes may share one file.

A recorded outcome (`record_outcome`) is the report plus `"event": "outcome"`
and `ts`; a line without `event` is a verdict. There is one outcome per
`request_id`: the same report again writes nothing, a different one is refused.
`load_verdicts`, `load_outcomes` and `load_events` read one kind or both.

## Where it runs

Inside the `cai` process that depends on the `caie` crate. State stays in the
caller's `events.jsonl` file; this crate holds none of its own.

## What it adopts

Moved from `corbet-ai/cai` letter `e`, using `serde_json` JSON-lines formatting
and the file locks of the Rust standard library.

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
