//! Performance smoke tests on a reasonably large generated workbook.

mod common;

use std::time::{Duration, Instant};

use common::*;
use teburu_core::workbook::Workbook;
use teburu_graph::{NodeKind, WorkbookGraph};

fn large_workbook(rows: usize) -> Workbook {
    let wb_id = workbook_id("performance-smoke");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    for row in 1..=rows {
        set_number(&mut sheet, &format!("A{row}"), row as f64);
    }
    for row in 1..=rows {
        let next = (row + 1).min(rows);
        set_formula(
            &mut sheet,
            &format!("B{row}"),
            &format!("=SUM(A{row}:A{next})"),
        );
    }
    for row in 1..=rows {
        set_formula(&mut sheet, &format!("C{row}"), &format!("=B{row}+1"));
    }
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
}

#[test]
fn performance_smoke_builds_indexes_and_traverses_thousands_of_cells() {
    let rows = 1_500usize;
    let doc = build_doc(large_workbook(rows));
    let started = Instant::now();
    let first = WorkbookGraph::from_document(&doc);
    let build_duration = started.elapsed();

    assert!(first.diagnostics.is_empty());
    assert_eq!(first.graph.nodes_of_kind(NodeKind::Cell).count(), rows * 3);
    assert!(first.graph.nodes_of_kind(NodeKind::Range).count() >= rows * 2);
    assert!(
        first.graph.nodes_of_kind(NodeKind::Range).count() <= rows * 4,
        "range interning should keep range count linear"
    );
    assert_eq!(first.graph.validate(), Ok(()));
    assert!(
        build_duration < Duration::from_secs(10),
        "build took {build_duration:?}"
    );

    let started = Instant::now();
    let order = first
        .graph
        .topological_order()
        .expect("acyclic generated sheet");
    assert_eq!(order.len(), rows * 3);
    let a1 = cell_id(&first.graph, "Sheet1", "A1");
    let b1 = cell_id(&first.graph, "Sheet1", "B1");
    let c1 = cell_id(&first.graph, "Sheet1", "C1");
    let mut b1_precedents = vec![a1.clone(), cell_id(&first.graph, "Sheet1", "A2")];
    b1_precedents.sort();
    assert_eq!(first.graph.direct_precedents(&b1), b1_precedents);
    assert_eq!(first.graph.direct_dependents(&a1), vec![b1.clone()]);
    let mut impact = vec![b1, c1];
    impact.sort();
    assert_eq!(first.graph.impact_set(&[a1]), impact);
    let traversal_duration = started.elapsed();
    assert!(
        traversal_duration < Duration::from_secs(10),
        "traversal took {traversal_duration:?}"
    );

    let started = Instant::now();
    let second = WorkbookGraph::from_document(&doc);
    let rebuild_duration = started.elapsed();
    assert_eq!(first, second);
    assert!(
        rebuild_duration < Duration::from_secs(10),
        "rebuild took {rebuild_duration:?}"
    );
    assert!(first.graph.memory_estimate_bytes() > 0);
}
