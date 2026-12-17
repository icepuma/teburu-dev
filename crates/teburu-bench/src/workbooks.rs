use super::{
    CellEdit, CellValue, ImportedWorkbook, Limits, Prepared, dense_xlsx, emit_document_default, fs,
    model_memory_bytes, sparse_large_xlsx, table_xlsx,
};

pub(super) fn prepare_import_table(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 20 } else { 120 };
    let dataset = table_xlsx(rows).map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    let cells = dataset.cells as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let imported = ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            Ok(imported.workbook().cell_count() ^ cells ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: "includes defined name + structured table; memory proxy = SheetData::memory_estimate_bytes sum".to_owned(),
    })
}

pub(super) fn prepare_graph_build(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let graph = imported.graph();
            // Include materialization even when a compact index can answer counts.
            Ok(graph.nodes().len() as u64 * 1_000_003 + graph.edges().len() as u64)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: "graph build excludes package import".to_owned(),
    })
}

pub(super) fn prepare_emit_f0(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let expected_len = input_bytes;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = imported.emit().map_err(|error| error.to_string())?;
            if !emitted.report.f0_byte_identical || emitted.bytes.len() as u64 != expected_len {
                return Err("F0 emission was not byte-identical".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: expected_len,
        memory_proxy_bytes: memory,
        notes: "O(1) pass-through path; memory proxy = SheetData::memory_estimate_bytes sum"
            .to_owned(),
    })
}

pub(super) fn prepare_patch_emit(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    let mut document = imported.into_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    document
        .apply_a1_edit(
            &sheet_id,
            "A1",
            CellEdit::SetValue(CellValue::number(123_456.0).map_err(|error| error.to_string())?),
        )
        .map_err(|error| error.to_string())?;
    let document = std::sync::Arc::new(document);
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = emit_document_default(&document).map_err(|error| error.to_string())?;
            if emitted.report.f0_byte_identical {
                return Err("edited emission unexpectedly reported F0".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: memory,
        notes: "document clone/edit occurs in setup; timed step is surgical patch+emit".to_owned(),
    })
}

pub(super) fn prepare_xml_scan(quick: bool) -> Result<Prepared, String> {
    let dataset = if quick {
        dense_xlsx(24, 8)
    } else {
        dense_xlsx(110, 10)
    }
    .map_err(|error| error.to_string())?;
    let package = teburu::teburu_ooxml::read_package(&dataset.bytes, &Limits::default())
        .map_err(|error| error.to_string())?;
    let core_package = package.into_package();
    let part = core_package
        .part_by_name("xl/worksheets/sheet1.xml")
        .ok_or_else(|| "worksheet part missing".to_owned())?;
    let xml = std::sync::Arc::new(part.payload().to_vec());
    let input_bytes = xml.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let tokens = teburu::teburu_ooxml::validate::tokenize_xml(&xml)
                .map_err(|error| error.to_string())?;
            Ok(((tokens.len() as u64) << 32) ^ input_bytes ^ 0x51)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 3,
        notes: "lossless XML token scanner; memory proxy ~ token/span estimate 3x input".to_owned(),
    })
}

fn large_dense_dataset(quick: bool) -> Result<teburu_testkit::Dataset, String> {
    let dataset = if quick {
        dense_xlsx(250, 10)
    } else {
        dense_xlsx(1000, 10)
    };
    dataset.map_err(|error| error.to_string())
}

pub(super) fn prepare_large_dense_import(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let input_bytes = dataset.bytes.len() as u64;
    let cells = dataset.cells as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    Ok(Prepared {
        step: Box::new(move || {
            let imported =
                ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            Ok(cells ^ imported.workbook().cell_count() ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "cells={cells}; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

pub(super) fn prepare_large_sparse_import(quick: bool) -> Result<Prepared, String> {
    let requested = if quick { 256 } else { 2048 };
    let dataset = sparse_large_xlsx(requested).map_err(|error| error.to_string())?;
    let input_bytes = dataset.bytes.len() as u64;
    let cells = dataset.cells as u64;
    let measure =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(measure.workbook());
    let bytes = dataset.bytes;
    Ok(Prepared {
        step: Box::new(move || {
            let imported =
                ImportedWorkbook::from_bytes(&bytes).map_err(|error| error.to_string())?;
            Ok(cells ^ imported.workbook().cell_count() ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "cells={cells}; scattered over XFD1048576 bounds; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

pub(super) fn prepare_large_dense_xml_scan(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let archive_bytes = dataset.bytes.len() as u64;
    let package = teburu::teburu_ooxml::read_package(&dataset.bytes, &Limits::default())
        .map_err(|error| error.to_string())?;
    let core_package = package.into_package();
    let part = core_package
        .part_by_name("xl/worksheets/sheet1.xml")
        .ok_or_else(|| "worksheet part missing".to_owned())?;
    let xml = std::sync::Arc::new(part.payload().to_vec());
    let input_bytes = xml.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let tokens = teburu::teburu_ooxml::validate::tokenize_xml(&xml)
                .map_err(|error| error.to_string())?;
            Ok(((tokens.len() as u64) << 32) ^ input_bytes ^ 0x51)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes.saturating_mul(3),
        notes: format!(
            "worksheet XML={input_bytes} bytes from {archive_bytes}-byte archive; memory proxy ~ token/span estimate 3x input"
        ),
    })
}

pub(super) fn prepare_large_dense_emit_f0(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let input_bytes = dataset.bytes.len() as u64;
    let expected_len = input_bytes;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = imported.emit().map_err(|error| error.to_string())?;
            if !emitted.report.f0_byte_identical || emitted.bytes.len() as u64 != expected_len {
                return Err("large F0 emission was not byte-identical".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: expected_len,
        memory_proxy_bytes: memory,
        notes: format!(
            "O(1) pass-through path; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

pub(super) fn prepare_large_dense_patch_emit(quick: bool) -> Result<Prepared, String> {
    let dataset = large_dense_dataset(quick)?;
    let input_bytes = dataset.bytes.len() as u64;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    let memory = model_memory_bytes(imported.workbook());
    let mut document = imported.into_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    document
        .apply_a1_edit(
            &sheet_id,
            "A1",
            CellEdit::SetValue(CellValue::number(123_456.0).map_err(|error| error.to_string())?),
        )
        .map_err(|error| error.to_string())?;
    let document = std::sync::Arc::new(document);
    Ok(Prepared {
        step: Box::new(move || {
            let emitted = emit_document_default(&document).map_err(|error| error.to_string())?;
            if emitted.report.f0_byte_identical {
                return Err("edited large emission unexpectedly reported F0".to_owned());
            }
            Ok(emitted.bytes.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: memory,
        notes: format!(
            "surgical patch+emit; archive={input_bytes} bytes; memory proxy = SheetData::memory_estimate_bytes sum"
        ),
    })
}

fn large_wild_files(quick: bool) -> Result<Vec<Vec<u8>>, String> {
    let corpus = teburu_testkit::load_demo_set_1().map_err(|error| error.to_string())?;
    let limit = if quick { 3 } else { 8 };
    let mut metadata: Vec<_> = corpus
        .files()
        .iter()
        .filter(|file| file.category.is_demo())
        .collect();
    metadata.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.local_path.cmp(&right.local_path))
    });
    let mut files = Vec::new();
    for file in metadata.into_iter().take(limit) {
        let path = corpus.root().join(&file.local_path);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push(bytes);
    }
    Ok(files)
}

pub(super) fn prepare_wild_large_import_emit(quick: bool) -> Result<Prepared, String> {
    let files = large_wild_files(quick)?;
    let total_bytes: u64 = files.iter().map(|bytes| bytes.len() as u64).sum();
    let file_count = files.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut ok_graph = 0u64;
            let mut ok_emit = 0u64;
            let mut failed = 0u64;
            let mut digest = 0u64;
            for bytes in &files {
                if let Ok(imported) = ImportedWorkbook::from_bytes(bytes) {
                    let graph = imported.graph();
                    digest ^= (graph.node_count() as u64)
                        .wrapping_mul(1_000_003)
                        .wrapping_add(graph.edge_count() as u64);
                    ok_graph += 1;
                    if let Ok(emitted) = imported.emit()
                        && emitted.report.f0_byte_identical
                    {
                        ok_emit += 1;
                    }
                } else {
                    failed += 1;
                    digest ^= 0x9e37_79b9;
                }
            }
            Ok(digest ^ (ok_graph << 40) ^ (ok_emit << 20) ^ failed ^ file_count)
        }),
        input_bytes: total_bytes,
        output_bytes: total_bytes,
        memory_proxy_bytes: total_bytes,
        notes: format!(
            "parse-only, no macro execution; {file_count} largest demo fixtures; memory proxy = input bytes"
        ),
    })
}

pub(super) fn prepare_wild_large_xml_scan(quick: bool) -> Result<Prepared, String> {
    let files = large_wild_files(quick)?;
    let mut worksheets = Vec::new();
    for bytes in &files {
        let Ok(package) = teburu::teburu_ooxml::read_package(bytes, &Limits::default()) else {
            continue;
        };
        for part in package.package().parts() {
            let name = part.name().as_str();
            if name.starts_with("xl/worksheets/") && name.ends_with(".xml") {
                worksheets.push(std::sync::Arc::new(part.payload().to_vec()));
            }
        }
    }
    if worksheets.is_empty() {
        return Err("no worksheet XML parts in wild fixtures".to_owned());
    }
    let input_bytes: u64 = worksheets.iter().map(|xml| xml.len() as u64).sum();
    let worksheet_count = worksheets.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut digest = worksheet_count;
            for xml in &worksheets {
                let tokens = teburu::teburu_ooxml::validate::tokenize_xml(xml)
                    .map_err(|error| error.to_string())?;
                digest ^= ((tokens.len() as u64) << 32) ^ (xml.len() as u64);
            }
            Ok(digest)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes.saturating_mul(3),
        notes: format!(
            "lossless XML token scanner over {worksheet_count} wild worksheet parts; memory proxy ~ 3x input"
        ),
    })
}

pub(super) fn prepare_wild_demo(quick: bool) -> Result<Prepared, String> {
    let corpus = teburu_testkit::load_demo_set_1().map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    let limit = if quick { 8 } else { 24 };
    for file in corpus
        .files()
        .iter()
        .filter(|file| file.category.is_demo() && file.bytes <= 64 * 1024)
    {
        if files.len() >= limit {
            break;
        }
        let path = corpus.root().join(&file.local_path);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        files.push(bytes);
    }
    let total_bytes: u64 = files.iter().map(|bytes| bytes.len() as u64).sum();
    let file_count = files.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut ok_graph = 0u64;
            let mut ok_emit = 0u64;
            let mut failed = 0u64;
            let mut digest = 0u64;
            for bytes in &files {
                if let Ok(imported) = ImportedWorkbook::from_bytes(bytes) {
                    let graph = imported.graph();
                    digest ^= (graph.node_count() as u64)
                        .wrapping_mul(1_000_003)
                        .wrapping_add(graph.edge_count() as u64);
                    ok_graph += 1;
                    if let Ok(emitted) = imported.emit()
                        && emitted.report.f0_byte_identical
                    {
                        ok_emit += 1;
                    }
                } else {
                    failed += 1;
                    digest ^= 0x9e37_79b9;
                }
            }
            Ok(digest ^ (ok_graph << 40) ^ (ok_emit << 20) ^ failed ^ file_count)
        }),
        input_bytes: total_bytes,
        output_bytes: total_bytes,
        memory_proxy_bytes: total_bytes,
        notes: format!(
            "parse-only, no macro execution; {file_count} demo fixtures; memory proxy = input bytes"
        ),
    })
}
