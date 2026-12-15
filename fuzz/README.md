# Teburu fuzz targets

Coverage-guided fuzz harnesses for untrusted parsers and codecs, run by the
scheduled `fuzz` job in `.github/workflows/nightly.yml` using `cargo-fuzz` and
`libfuzzer-sys`. Targets are intentionally outside the workspace (`[workspace]`
in `fuzz/Cargo.toml`) so they do not add dependencies to published crates.

Targets cover OOXML/ZIP/XML import, validation, document import and patched
F0/F1 emission (`ooxml_import`, `ooxml_emit`), formula lexing/parsing and
binding/evaluation (`formula_parse`, `formula_eval`), runtime manifests/session
documents and input/capability/form/message protocol JSON
(`runtime_manifest`, `runtime_protocol`), canonical bundle JSON/ZIP and NDJSON
table decoding (`bundle_json`, `bundle_zip`, `bundle_ndjson`), VBA CFB/MS-OVBA
project parsing + form/symbol extraction (`vba_project`), VBA lexer/parser/
program/form-designer/URL/range parsing (`vba_source`), sandboxed VBA
interpreter + object-model/session execution (`vba_runtime`), and VBA
wire/session/report/inventory DTO decoding (`vba_wire`). The nightly job seeds
`fuzz/corpus` with screened wild-corpus workbooks and synthetic fixtures via
`scripts/seed_fuzz_corpus.sh`, then runs each target for a bounded campaign;
crashes/artifacts are uploaded if produced.

Local usage:

```bash
bash scripts/seed_fuzz_corpus.sh
cargo fuzz run ooxml_import -- -max_total_time=60
cargo fuzz list
```
