---
name: rust-branch-coverage-batches
description: >-
  Improve Rust branch coverage with focused test batches, quiet Cargo builds,
  and saved llvm-cov reports. Use when increasing coverage in the docutilsrs
  or sphinxdocrs workspace crates.
---

# Improve Rust Branch Coverage in Batches

Use this workflow for coverage work in `docutilsrs` and `sphinxdocrs`. Keep
each batch small enough to connect its tests to a few specific uncovered
branches, while avoiding a full rebuild after every individual edit.

## 1. Establish scope and baseline

Start at the workspace root. Read the relevant coverage plan and identify a
small group of high-value misses from the latest `llvm-cov` report. The
baseline and final acceptance runs must include the intended targets,
features, and `--branch` flag; a library-only report is not an all-target
baseline.

Create `.tmp/` for transient logs and reports:

```sh
mkdir -p .tmp
```

Save the coverage output before ranking it so both the raw summary and
interpretation are available:

```sh
RUSTUP_TOOLCHAIN=nightly cargo llvm-cov clean --profraw-only
set -o pipefail
RUSTUP_TOOLCHAIN=nightly PYTHONPATH="$PWD/src/docutils" cargo llvm-cov \
  -p docutilsrs --lib --bins --tests --features notebooks,tectonic_cli \
  --branch --summary-only -- --quiet --test-threads=4 \
  2>&1 | tee .tmp/docutilsrs-coverage.log
python3 tools/rank_llvm_cov.py .tmp/docutilsrs-coverage.log --limit 0 \
  | tee .tmp/docutilsrs-branch-rank.txt
tail -n 25 .tmp/docutilsrs-coverage.log
head -n 36 .tmp/docutilsrs-branch-rank.txt
```

For `sphinxdocrs`, set `PYTHONPATH="$PWD/src/sphinx:$PWD/src/docutils"` and
select `-p sphinxdocrs --lib --bins --tests`. Preserve the same branch and
test-thread options. `--summary-only` emits the file summary table consumed by
`rank_llvm_cov.py`; `--text` instead emits annotated source and is not suitable
for ranking. Record optional features in the report filename and do not
combine incompatible features just to reduce command count.

## 2. Make a few related changes before rebuilding

1. Inspect the uncovered lines and nearby tests; identify the condition and
   expected behavior for each branch.
2. Add focused tests in the existing module or integration test file. Prefer
   table-driven cases when multiple inputs exercise one decision point.
3. Implement the smallest production change needed for the intended behavior.
   Do not add a test solely to execute an unreachable, redundant, or
   platform-impossible guard; simplify redundant production guards or record
   genuine exclusions under the project's coverage policy.
4. Finish a small batch (normally two to five related cases) before building.
   Keep independent environment mutations isolated and preserve the existing
   parallel-test protections.

Avoid branch inflation from test-only boolean expressions: use separate
assertions rather than compound `&&` assertions, and avoid guarded
`matches!` assertions in `#[cfg(test)]` code when a direct pattern check can
express the expectation without creating extra instrumented branches.

## 3. Build and test once per batch

Use a quiet, package-scoped build and keep its output in `.tmp/`:

```sh
cargo build -q -p docutilsrs --features notebooks,tectonic_cli \
  > .tmp/docutilsrs-build.log 2>&1
build_status=$?
tail -n 30 .tmp/docutilsrs-build.log
test "$build_status" -eq 0
```

Run the narrowest relevant test selector after the build. Save output and
preserve the test exit status:

```sh
cargo test -q -p docutilsrs --lib notebook_parser::tests \
  --features notebooks > .tmp/docutilsrs-focused-test.log 2>&1
test_status=$?
tail -n 40 .tmp/docutilsrs-focused-test.log
test "$test_status" -eq 0
```

If a test fails, inspect the failure first and fix the behavior or test
assumption before expanding the run. Do not treat a successful build as
coverage evidence.

## 4. Measure and interpret the batch

Use `cargo llvm-cov test` with a test-name filter and the smallest relevant
target set for each batch. For example, this measures the EPUB unit and
integration tests without running unrelated Sphinx tests:

```sh
RUSTUP_TOOLCHAIN=nightly cargo llvm-cov clean --profraw-only
set -o pipefail
RUSTUP_TOOLCHAIN=nightly PYTHONPATH="$PWD/src/sphinx:$PWD/src/docutils" \
  cargo llvm-cov -p sphinxdocrs --lib --test builders_epub \
  --branch --summary-only -- epub --test-threads=4 \
  2>&1 | tee .tmp/sphinxdocrs-epub-coverage.txt
tail -n 25 .tmp/sphinxdocrs-epub-coverage.txt
python3 tools/rank_llvm_cov.py .tmp/sphinxdocrs-epub-coverage.txt --limit 20
```

Clean old coverage profiles before an isolated baseline or batch. Stale
profiles can make branch totals disagree with the outcomes in the detailed
report; an encoding batch, for example, changed from 56/60 to 56/56 after a
clean run. Never merge profiles from filtered test runs or different source
revisions with `--no-clean`; this can inflate totals or map execution data to
the wrong source. Only accumulate feature passes when the source revision,
target selection, and branch instrumentation are compatible. Clean before
authoritative all-target runs, and do not clean between compatible invocations
that intentionally accumulate coverage with `--no-clean`.

Prefer `cargo llvm-cov clean --profraw-only` for ordinary coverage resets; it
removes execution profiles without discarding compiled artifacts. Use the full
`cargo llvm-cov clean` only when a rebuild is intentionally required.

Keep the exact command in `.tmp/`, save the report, rank misses with
`tools/rank_llvm_cov.py`, and inspect the top remaining files and summary tail.
Compare the changed module's missed/total branches to the previous report; a
green focused test alone does not demonstrate coverage improvement.

Use the detailed `llvm-cov` text output or HTML report only for the remaining
source lines that need diagnosis. When the batch closes its branches, continue
to the next small group rather than broadening every test run. Keep transient
logs and coverage reports under `.tmp/`, and do not commit them.

## 5. Run the acceptance gate

After all targeted batches, run the plan's authoritative all-target command
with every required feature and `--branch`. Confirm the aggregate is 100%
branches, inspect per-file misses, and use the explicit failure threshold
`--fail-under-branches 100` only after the report is expected to pass.
Document any approved irreducible exclusions; do not lower the threshold or
hide whole directories to make the gate green.
