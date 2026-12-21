# caie: Events

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Events: the events of the `cai` family — reviewer verdicts (`LAND`/`FIX`) per
order, appended as JSON lines and joined by `cai report`.

CI is declared in `.ci/ccid.toml` and rendered to `.forgejo/workflows/ci.yml`.
Releases are declared in `.ci/release.toml` and cut on demand through `cidr` as a forge-only release (tag `caie-v<version>`, source archive `caie-<version>-src.tar.gz`, no external registry).

## Input

One verdict (`VerdictEvent`): order id (`order_id`), verdict (`LAND` or
`FIX`), reviewer (`by`, optional), and timestamp (`ts`), handed in by the
caller.

## Output

One JSON line per verdict appended to a file and fsynced (`append_verdict`),
with `by` omitted when empty; all verdicts loaded back (`load_verdicts`).

## Where it runs

Inside the `cai` process that depends on the `cai-e` crate. State stays in the
caller's `events.jsonl` file; this crate holds none of its own.

## What it adopts

Nothing new — moved as-is from `corbet-ai/cai` letter `e`, using `serde_json`
JSON-lines formatting.

## Fixtures

The round-trip unit test in `src/lib.rs` is the fixture.

## State

`cai-e` is moved here from `corbet-ai/cai` (`e/`). `corbet-ai/cai` still carries
its own copy until slice `04-cai-depend-on-caie` switches it to depend on this
repository.

## Licences

`LGPL-3.0-only WITH LGPL-3.0-linking-exception`. See [LICENSE](LICENSE).
