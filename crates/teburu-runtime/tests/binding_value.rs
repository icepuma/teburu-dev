//! Binding manifest and typed boundary value tests.

#[path = "binding_value/conversion.rs"]
mod conversion;
#[path = "binding_value/manifest.rs"]
mod manifest;
#[path = "binding_value/outputs.rs"]
mod outputs;

mod common;

use common::{TestWorkbook, addr, date, time};
use std::collections::BTreeMap;
use teburu_core::date::{DateError, DateSystem};
use teburu_core::value::{CellValue, ExcelError};
use teburu_runtime::{
    BINDING_MANIFEST_VERSION, BindingConstraints, BindingManifest, BindingShape, BindingTarget,
    BindingType, BlobValue, ConversionError, InputBinding, InputValue, Matrix, OutputBinding,
    OutputValue, OverwritePolicy, RuntimeError, RuntimeOptions, TableRegionKind,
    TargetResolutionError, WorkbookRuntime, codes, convert_cell_to_output_scalar,
    convert_input_to_cells, convert_output_value, resolve_target, validate_input_value,
    validate_manifest,
};

trait CloneTarget {
    fn clone_target(self) -> Self;
}

impl CloneTarget for BindingTarget {
    fn clone_target(self) -> Self {
        self
    }
}

fn input_cells(
    value: &InputValue,
    ty: &BindingType,
    shape: &BindingShape,
    constraints: &BindingConstraints,
    rows: u32,
    cols: u32,
    system: DateSystem,
) -> Result<Vec<CellValue>, ConversionError> {
    convert_input_to_cells(value, ty, shape, constraints, rows, cols, system, 1_000_000)
}
