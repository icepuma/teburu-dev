#!/usr/bin/env bash
# Seeds fuzz/corpus from checked-in synthetic fixtures and the screened wild corpus.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
corpus="$root/fuzz/corpus"
mkdir -p \
  "$corpus/ooxml_import" \
  "$corpus/ooxml_emit" \
  "$corpus/formula_parse" \
  "$corpus/formula_eval" \
  "$corpus/runtime_manifest" \
  "$corpus/runtime_protocol" \
  "$corpus/bundle_json" \
  "$corpus/bundle_zip" \
  "$corpus/bundle_ndjson" \
  "$corpus/vba_project" \
  "$corpus/vba_source" \
  "$corpus/vba_runtime" \
  "$corpus/vba_wire"

find "$root/fixtures/wild/demo-set-1" -type f \
  \( -name '*.xlsx' -o -name '*.xlsm' -o -name '*.xltx' -o -name '*.xltm' \) \
  -size -262144c -print0 |
  while IFS= read -r -d '' file; do
    rel="${file#"$root/fixtures/wild/demo-set-1/"}"
    safe="${rel//\//__}"
    cp "$file" "$corpus/ooxml_import/$safe"
    cp "$file" "$corpus/ooxml_emit/$safe"
  done

for file in "$root"/crates/teburu-wasm/tests/fixtures/*.xlsx \
            "$root"/crates/teburu-wasm/tests/fixtures/*.xlsm; do
  cp "$file" "$corpus/ooxml_import/"
  cp "$file" "$corpus/ooxml_emit/"
done
cp "$root"/crates/teburu-wasm/tests/fixtures/*-vba.bin "$corpus/vba_project/"
cp "$root/crates/teburu-wasm/tests/fixtures/quote-manifest.json" \
   "$corpus/runtime_manifest/quote-manifest.json"
cp "$root/crates/teburu-wasm/tests/fixtures/manifest.json" \
   "$corpus/runtime_manifest/manifest.json"
cp "$root"/fuzz/seeds/runtime_protocol/* "$corpus/runtime_protocol/"
cp "$root"/fuzz/seeds/bundle_json/* "$corpus/bundle_json/"
cp "$root"/fuzz/seeds/bundle_zip/* "$corpus/bundle_zip/"
cp "$root"/fuzz/seeds/bundle_ndjson/* "$corpus/bundle_ndjson/"
cp "$root"/fuzz/seeds/vba_wire/* "$corpus/vba_wire/"

seed_formula() {
  local name="$1"
  local text="$2"
  printf '%s\n' "$text" > "$corpus/formula_parse/$name"
  printf '%s\n' "$text" > "$corpus/formula_eval/$name"
}
seed_formula sum '=SUM(A1:A10)'
seed_formula xlookup '=IFERROR(XLOOKUP("a",A:A,B:B),0)'
seed_formula lambda '=LET(x,SEQUENCE(10),SUM(x))'
seed_formula dynamic '=SORT(UNIQUE(FILTER(A1:B10,A1:A10>0)))'

seed_vba() {
  local name="$1"
  local text="$2"
  printf '%s\n' "$text" > "$corpus/vba_source/$name"
  printf '%s\n' "$text" > "$corpus/vba_runtime/$name"
}
seed_vba hello $'Public Sub Hello()\n  MsgBox "hi"\nEnd Sub'
seed_vba loop $'Function LoopSum(n As Long) As Long\n  Dim i As Long, s As Long\n  For i = 1 To n\n    s = s + i\n  Next i\n  LoopSum = s\nEnd Function'
