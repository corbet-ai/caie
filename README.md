# caie: Events

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Events: the events of the `cai` family — reviewer verdicts (`LAND`/`FIX`) per
order, appended as JSON lines and joined by `cai report`.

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

## Output

One JSON line per verdict appended to a file and fsynced (`append_verdict`),
with `by` omitted when empty; all verdicts loaded back (`load_verdicts`).
Writers take an exclusive lock on `<file>.lock` and readers a shared one, so
several processes may share one file.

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
own copy. That copy does not take the lock, so the guarantee above holds once
every writer of a file goes through this crate.

## Licences

`LGPL-3.0-only WITH LGPL-3.0-linking-exception`. See [LICENSE](LICENSE).
