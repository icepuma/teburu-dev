# How to add a wild-corpus fixture

Wild-corpus files are governed by [ADR-0010](adr/0010-wild-corpus-governance.md). The current dataset is `fixtures/wild/demo-set-1/` (100 files across 9 sources; see its [README](../fixtures/wild/demo-set-1/README.md) and `manifest.json`). Wild files test parser robustness, fail-closed behavior, and lossless round-trips—**never** serve as a semantic oracle, and wild macros are never auto-executed.

## Prerequisites

1. **License/terms review:** identify the upstream project/file license and redistribution terms. Files whose terms do not permit redistribution must remain hash-pinned external fixtures fetched on demand, never committed.
2. **Screening:** inspect for PII/secrets, malware/macros, archive/XML bombs, and unsafe content; record findings/notes. Quarantine `adversarial/` files for fail-closed tests only. Do not enable macros or open untrusted files outside isolated environments.
3. **Provenance:** record source project/repository URL, pinned commit or URL, fetch date, SHA-256, byte size, category (`demo`/`vba`/`adversarial`/`raw`), observed features, license/terms status, inspection/PII/security notes, and `FetchPolicy`/redistribution decision.

## Steps

1. Add the file under `fixtures/wild/<dataset>/...` only if redistribution is permitted; otherwise add provenance + hash to the manifest and document the fetch rule.
2. Add/update the dataset `manifest.json` entry (same schema as `fixtures/wild/demo-set-1/manifest.json`) and add license texts/notices under `LICENSES/` when required.
3. Append the next ID without changing existing IDs. Update the manifest totals and the dataset README.
   For a new source, add its pinned URL and license paths to [the fetch script](../fixtures/wild/fetch_demo_set_1.py).
   The script reads the reviewed manifest. It checks each workbook before writing and never generates new hashes for the manifest.
   Run the [stress tests](STRESS.md#reproduce) to update the import and rejection totals.
4. Run:
   ```bash
   cargo run --locked --package xtask -- fixtures verify
   python3 fixtures/wild/verify_demo_set_1.py
   python3 -B fixtures/wild/test_fetch_demo_set_1.py
   cargo nextest run --workspace --all-features --profile ci --locked
   ```
   (The loader/validator in `teburu-testkit::wild` and OOXML/wire/facade matrix tests will exercise the new manifest entry; update expected summary counts/tests if the dataset manifest summary changes.)
5. If the file reveals a parser bug: add a minimal synthetic regression fixture under the owning crate (spec-derived expected behavior) and fix fail-closed/limits; keep wild file test parse-only/robustness-only. Record new unverified parity/limitations in `docs/UNVERIFIED-PARITY.md` if needed.

## Rules

- Never label wild-corpus results "Excel-validated"; never derive expected semantic values solely from wild files/our own output.
- Wild macros stay disabled/parse-only unless a dedicated sandbox test explicitly invokes them with deterministic mocks and no host capabilities.
- Keep committed datasets compact; generated-at-test-time synthetic fixtures are preferred for large/sparse cases. CI must not require network fetching for committed fixtures.
