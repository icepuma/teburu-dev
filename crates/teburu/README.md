# teburu (Rust facade)

Primary Rust embedding facade for Teburu: lossless OOXML import/emission,
deterministic property graph, formula calculation, workbook runtime bindings,
sandboxed VBA, and portable bundle export/import. See the repository root
`README.md` and `crates/teburu/RUST-EMBEDDING.md` for the full guides.

## Quick start

```rust
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::workbook::ImportedWorkbook;

let bytes = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional)
    .build()
    .expect("fixture workbook");
let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
assert!(imported.is_f0_eligible());
assert_eq!(imported.emit().expect("emit").bytes, bytes);
let graph = imported.graph();
assert!(graph.node_count() > 0);
```
