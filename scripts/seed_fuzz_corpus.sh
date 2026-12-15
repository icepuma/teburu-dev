#!/usr/bin/env bash
# Seeds fuzz/corpus from checked-in synthetic fixtures and the screened wild corpus.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
corpus="$root/fuzz/corpus"
mkdir -p \
  "$corpus/ooxml_import" \
  "$corpus/formula_parse" \
  "$corpus/runtime_manifest" \
  "$corpus/bundle_json" \
  "$corpus/bundle_zip" \
  "$corpus/vba_project" \
  "$corpus/vba_source"

find "$root/fixtures/wild/demo-set-1" -type f \
  \( -name '*.xlsx' -o -name '*.xlsm' -o -name '*.xltx' -o -name '*.xltm' \) \
  -size -262144c -print0 |
  while IFS= read -r -d '' file; do
    rel="${file#"$root/fixtures/wild/demo-set-1/"}"
    safe="${rel//\//__}"
    cp "$file" "$corpus/ooxml_import/$safe"
  done

cp "$root"/crates/teburu-wasm/tests/fixtures/*.xlsx \
   "$root"/crates/teburu-wasm/tests/fixtures/*.xlsm \
   "$corpus/ooxml_import/"
cp "$root"/crates/teburu-wasm/tests/fixtures/*-vba.bin "$corpus/vba_project/"
cp "$root/crates/teburu-wasm/tests/fixtures/quote-manifest.json" \
   "$corpus/runtime_manifest/quote-manifest.json"
cp "$root/crates/teburu-wasm/tests/fixtures/manifest.json" \
   "$corpus/runtime_manifest/manifest.json"
cp "$root"/fuzz/seeds/bundle_json/* "$corpus/bundle_json/"
cp "$root"/fuzz/seeds/bundle_zip/* "$corpus/bundle_zip/"

printf '=SUM(A1:A10)\n' > "$corpus/formula_parse/sum"
printf '=IFERROR(XLOOKUP("a",A:A,B:B),0)\n' > "$corpus/formula_parse/xlookup"
printf '=LET(x,SEQUENCE(10),SUM(x))\n' > "$corpus/formula_parse/lambda"
printf 'Public Sub Hello()\n  MsgBox "hi"\nEnd Sub\n' > "$corpus/vba_source/hello"
