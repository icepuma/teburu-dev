# Teburu fuzz targets

Coverage-guided fuzz harnesses for untrusted parsers and codecs, run by the
scheduled `fuzz` job in `.github/workflows/nightly.yml` using `cargo-fuzz` and
`libfuzzer-sys`. Targets are intentionally outside the workspace (`[workspace]`
in `fuzz/Cargo.toml`) so they do not add dependencies to published crates.

Targets cover OOXML/ZIP/XML import, formula lexing/parsing, runtime manifest/wire
JSON, canonical bundle JSON/ZIP, VBA CFB/MS-OVBA project parsing, VBA
lexer/parser/program compilation, and VBA wire/session DTO decoding. The nightly
job seeds `fuzz/corpus` with screened wild-corpus workbooks and synthetic
fixtures via `scripts/seed_fuzz_corpus.sh`, then runs each target for a bounded
campaign; crashes/artifacts are uploaded if produced.

Local usage:

```bash
bash scripts/seed_fuzz_corpus.sh
cargo fuzz run ooxml_import -- -max_total_time=60
cargo fuzz list
```
