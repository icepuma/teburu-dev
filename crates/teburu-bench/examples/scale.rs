//! Release measurements at the original performance budget sizes.
use std::error::Error;
use std::hint::black_box;
use std::time::Instant;
use teburu::bundle::{export_bundle_zip_bytes, import_bundle_zip_bytes};
use teburu::workbook::ImportedWorkbook;
use teburu_calc::{MockEnvironment, Value, evaluate_workbook};
use teburu_core::{CellAddr, CellValue, Limits};
use teburu_testkit::{dense_xlsx, linear_formula_workbook};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn median<T>(name: &str, bytes: usize, mut run: impl FnMut() -> Result<T>) -> Result<()> {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        drop(black_box(run()?));
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    let seconds = samples[2].as_secs_f64();
    if bytes == 0 {
        println!("{name}: {:.3} ms", seconds * 1000.);
        return Ok(());
    }
    println!(
        "{name}: {:.3} ms ({bytes} bytes, {:.2} MB/s)",
        seconds * 1000.,
        bytes as f64 / seconds / 1e6
    );
    Ok(())
}

fn main() -> Result<()> {
    let workbook = linear_formula_workbook(100_000)?;
    let registry = teburu::teburu_functions::builtin_registry();
    let last = CellAddr::parse_a1("B100000")?;
    median("cold full recalc 100k", 0, || {
        let result = evaluate_workbook(
            &workbook,
            &registry,
            &mut MockEnvironment::default(),
            &Limits::default(),
        )?;
        assert_eq!(result.len(), 100_000);
        assert_eq!(
            result.cell_value(workbook.sheets()[0].id(), last),
            Some(&Value::Number(200001.))
        );
        Ok(result)
    })?;
    let sheet = workbook.sheets()[0].id().clone();
    let mut session = teburu_calc::workbook_session_builder(workbook, registry).build();
    session.recalculate_full()?;
    let first = CellAddr::parse_a1("A1")?;
    let mut value = 1.;
    median("single edit 100k", 0, || {
        value += 1.;
        session.set_cell_value(&sheet, first, CellValue::Number(value))?;
        let result = session.recalculate()?;
        assert_eq!(result.stats().evaluated_cells, 1);
        Ok(result)
    })?;
    drop(session);
    measure_graph(32_000, true)?;
    measure_graph(150_000, false)?;
    measure_bundle()
}

fn measure_graph(rows: u32, expand: bool) -> Result<()> {
    let data = dense_xlsx(rows, 10)?;
    let bytes = data.bytes.len();
    assert!(bytes >= if expand { 1_000_000 } else { 5_000_000 });
    median("dense import", bytes, || {
        Ok(ImportedWorkbook::from_bytes(&data.bytes)?)
    })?;
    let book = ImportedWorkbook::from_bytes(&data.bytes)?;
    let sheet = book.workbook().sheets()[0].id();
    let input = CellAddr::new(rows, 1)?;
    let output = CellAddr::new(rows, 10)?;
    median("cold dependency graph and two lookups", bytes, || {
        let graph = book.build_graph();
        assert!(graph.diagnostics.is_empty());
        assert_eq!(graph.graph.node_count(), rows as usize * 11 + 4);
        let source = graph
            .graph
            .cell_node_id(sheet, input)
            .ok_or("missing source")?;
        let target = graph
            .graph
            .cell_node_id(sheet, output)
            .ok_or("missing target")?;
        assert_eq!(
            graph.graph.direct_dependents(source),
            std::slice::from_ref(target)
        );
        assert_eq!(
            graph.graph.direct_precedents(target),
            std::slice::from_ref(source)
        );
        Ok(graph)
    })?;
    median("cold packed graph, all records and indexes", bytes, || {
        let graph = book.packed_graph();
        assert!(graph.diagnostics.is_empty());
        assert_eq!(graph.node_count(), rows as usize * 11 + 4);
        assert_eq!(graph.edge_count(), rows as usize * 11 + 3);
        let source = graph.cell_id(sheet, input).ok_or("missing input")?;
        let target = graph.cell_id(sheet, output).ok_or("missing output")?;
        assert_eq!(
            graph.cell_precedents(&target),
            std::slice::from_ref(&source)
        );
        assert_eq!(
            graph.cell_dependents(&source),
            std::slice::from_ref(&target)
        );
        for record in graph.node_records() {
            black_box(record);
        }
        for record in graph.edge_records() {
            black_box(record);
        }
        Ok(graph)
    })?;
    if !expand {
        return Ok(());
    }
    // Check every v1 property and ID outside the timed construction loops.
    {
        let packed = book.packed_graph();
        let owned = book.build_graph();
        assert_eq!(packed.diagnostics, owned.diagnostics);
        assert!(packed.nodes().eq(owned.graph.nodes().iter().cloned()));
        assert!(packed.edges().eq(owned.graph.edges().iter().cloned()));
    }
    median("cold graph including all property records", bytes, || {
        let graph = book.build_graph();
        assert_eq!(graph.graph.nodes().len(), graph.graph.node_count());
        assert_eq!(graph.graph.edges().len(), graph.graph.edge_count());
        Ok(graph)
    })?;
    // General traversal also builds secondary indexes. Keep that cost visible
    // even when a caller that only exports records no longer needs to pay it.
    median(
        "cold graph with all records and traversal indexes",
        bytes,
        || {
            let graph = book.build_graph();
            let root = graph.graph.workbook_node().ok_or("missing workbook")?;
            assert!(graph.graph.outgoing_edges(&root.id).next().is_some());
            assert_eq!(graph.graph.nodes().len(), graph.graph.node_count());
            assert_eq!(graph.graph.edges().len(), graph.graph.edge_count());
            Ok(graph)
        },
    )
}

fn measure_bundle() -> Result<()> {
    let fixture = dense_xlsx(10_000, 10)?;
    let document = ImportedWorkbook::from_bytes(&fixture.bytes)?.into_document();
    let zip = export_bundle_zip_bytes(&document)?;
    assert!(zip.len() >= 10_000_000);
    median("bundle ZIP export", zip.len(), || {
        Ok(export_bundle_zip_bytes(&document)?)
    })?;
    median("bundle ZIP import", zip.len(), || {
        let restored = import_bundle_zip_bytes(&zip)?;
        assert_eq!(restored.document()?.workbook().cell_count(), 100_000);
        Ok(restored)
    })
}
