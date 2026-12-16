use super::{
    BundleError, Cell, CellAddr, CellChange, CellChangeDto, CellOverlay, CellValue,
    GraphComputationOverlay, OverlayDto, OverlayKind, ScalarComputationValue, SheetId,
    cell_state_from_dto, cell_state_to_dto, cell_value_from_dto, cell_value_to_dto,
    parse_canonical_addr, parse_canonical_range, parse_sheet_id,
};

/// Converts a cell change into its DTO.
pub(crate) fn change_to_dto(
    change: &CellChange,
    context: &str,
) -> Result<CellChangeDto, BundleError> {
    let baseline = change
        .baseline()
        .map(|cell| cell_state_to_dto(cell, context))
        .transpose()?;
    let current = change
        .current()
        .map(|cell| cell_state_to_dto(cell, context))
        .transpose()?;
    Ok(CellChangeDto {
        sheet_id: change.sheet().as_str().to_owned(),
        address: change.addr().to_a1(),
        baseline,
        current,
    })
}

/// Converts a cell-change DTO into its validated core components.
pub(crate) fn change_from_dto(
    dto: &CellChangeDto,
) -> Result<(SheetId, CellAddr, Option<Cell>, Option<Cell>), BundleError> {
    let sheet = parse_sheet_id(&dto.sheet_id)?;
    let addr = parse_canonical_addr(&dto.address, "change", "address")?;
    let baseline = dto
        .baseline
        .as_ref()
        .map(|cell| cell_state_from_dto(cell, "change.baseline"))
        .transpose()?;
    let current = dto
        .current
        .as_ref()
        .map(|cell| cell_state_from_dto(cell, "change.current"))
        .transpose()?;
    if baseline == current {
        return Err(BundleError::InvalidDocument {
            reason: format!(
                "change on sheet {} cell {} equals its baseline",
                dto.sheet_id, dto.address
            ),
        });
    }
    Ok((sheet, addr, baseline, current))
}

/// Converts a document overlay into its DTO.
pub(crate) fn overlay_to_dto(overlay: &CellOverlay) -> Result<OverlayDto, BundleError> {
    Ok(OverlayDto {
        sheet_id: overlay.sheet().as_str().to_owned(),
        address: overlay.addr().to_a1(),
        kind: overlay.kind().as_str().to_owned(),
        value: cell_value_to_dto(overlay.value(), "overlay.value")?,
    })
}

/// Converts an overlay DTO into its validated core components.
pub(crate) fn overlay_from_dto(
    dto: &OverlayDto,
) -> Result<(SheetId, CellAddr, CellValue, OverlayKind), BundleError> {
    let sheet = parse_sheet_id(&dto.sheet_id)?;
    let addr = parse_canonical_addr(&dto.address, "overlay", "address")?;
    let kind = match dto.kind.as_str() {
        "runtime_input" => OverlayKind::RuntimeInput,
        "calculation_result" => OverlayKind::CalculationResult,
        other => {
            return Err(BundleError::invalid_field(
                "overlay",
                "kind",
                format!("unknown overlay kind {other:?}"),
            ));
        }
    };
    let value = cell_value_from_dto(&dto.value, "overlay.value")?;
    Ok((sheet, addr, value, kind))
}

fn scalar_from_cell_value(value: CellValue) -> ScalarComputationValue {
    match value {
        CellValue::Empty => ScalarComputationValue::Empty,
        CellValue::Number(number) => ScalarComputationValue::Number(number),
        CellValue::Text(text) => ScalarComputationValue::Text(text),
        CellValue::Bool(flag) => ScalarComputationValue::Bool(flag),
        CellValue::Error(error) => ScalarComputationValue::Error(error),
    }
}

fn scalar_to_cell_value(value: &ScalarComputationValue) -> CellValue {
    match value {
        ScalarComputationValue::Empty => CellValue::Empty,
        ScalarComputationValue::Number(number) => CellValue::Number(*number),
        ScalarComputationValue::Text(text) => CellValue::Text(text.clone()),
        ScalarComputationValue::Bool(flag) => CellValue::Bool(*flag),
        ScalarComputationValue::Error(error) => CellValue::Error(*error),
    }
}

fn scalar_to_dto(
    value: &ScalarComputationValue,
    context: &str,
) -> Result<super::super::dto::CellValueDto, BundleError> {
    cell_value_to_dto(&scalar_to_cell_value(value), context)
}

fn scalar_from_dto(
    dto: &super::super::dto::CellValueDto,
    context: &str,
) -> Result<ScalarComputationValue, BundleError> {
    Ok(scalar_from_cell_value(cell_value_from_dto(dto, context)?))
}

/// Converts a domain computation overlay into its versioned DTO.
pub(crate) fn computation_to_dto(
    overlay: &GraphComputationOverlay,
) -> Result<super::super::dto::ComputationStateDto, BundleError> {
    let mut cells = Vec::with_capacity(overlay.cells.len());
    for ((sheet_id, address), state) in &overlay.cells {
        let computed_value = state
            .computed_value
            .as_ref()
            .map(|value| scalar_to_dto(value, "computation.cell.computed_value"))
            .transpose()?;
        let spill_anchor =
            state
                .spill_anchor
                .as_ref()
                .map(|anchor| super::super::dto::SpillAnchorDto {
                    bounds: anchor.bounds.to_string(),
                    rows: anchor.rows,
                    cols: anchor.cols,
                    status: anchor.status.clone(),
                    obstructed_by: anchor.obstructed_by.map(teburu_core::CellAddr::to_a1),
                    child_count: anchor.child_count,
                });
        let (spill_owner_sheet_id, spill_owner_address) = match &state.spill_owner {
            Some((owner_sheet, owner_addr)) => (
                Some(owner_sheet.as_str().to_owned()),
                Some(owner_addr.to_a1()),
            ),
            None => (None, None),
        };
        cells.push(super::super::dto::CellComputationDto {
            sheet_id: sheet_id.as_str().to_owned(),
            address: address.to_a1(),
            authored: state.authored,
            computed: state.computed,
            dirty: state.dirty,
            computed_value,
            flags: state
                .flags
                .iter()
                .map(|flag| flag.as_str().to_owned())
                .collect(),
            dynamic_functions: state.dynamic_functions.clone(),
            volatile_functions: state.volatile_functions.clone(),
            capability_functions: state.capability_functions.clone(),
            host_functions: state.host_functions.clone(),
            unresolved_references: state.unresolved_references as u64,
            spill_owner_sheet_id,
            spill_owner_address,
            spill_anchor,
        });
    }
    let dynamic_edges = overlay
        .dynamic_edges
        .iter()
        .map(|edge| super::super::dto::DynamicDependencyDto {
            dependent_sheet_id: edge.dependent_sheet_id.as_str().to_owned(),
            dependent_address: edge.dependent_address.to_a1(),
            function: edge.function.clone(),
            target_sheet_id: edge.target_sheet_id.as_str().to_owned(),
            target_sheet_name: edge.target_sheet_name.clone(),
            bounds: edge.bounds.to_string(),
        })
        .collect();
    let spills = overlay
        .spills
        .iter()
        .map(|spill| {
            let children = spill
                .children
                .iter()
                .map(|child| {
                    Ok(super::super::dto::SpillChildDto {
                        address: child.address.to_a1(),
                        value: child
                            .value
                            .as_ref()
                            .map(|value| scalar_to_dto(value, "computation.spill.child.value"))
                            .transpose()?,
                    })
                })
                .collect::<Result<Vec<_>, BundleError>>()?;
            Ok(super::super::dto::SpillStateDto {
                sheet_id: spill.sheet_id.as_str().to_owned(),
                sheet_name: spill.sheet_name.clone(),
                anchor: spill.anchor.to_a1(),
                bounds: spill.bounds.to_string(),
                rows: spill.rows,
                cols: spill.cols,
                status: spill.status.clone(),
                obstructed_by: spill.obstructed_by.map(teburu_core::CellAddr::to_a1),
                children,
            })
        })
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(super::super::dto::ComputationStateDto {
        calculation_revision: overlay.calculation_revision,
        calculation_epoch: overlay.calculation_epoch,
        dirty: overlay.dirty,
        computed_values_persisted: overlay.computed_values_persisted,
        cells,
        dynamic_edges,
        spills,
    })
}

/// Converts a computation-state DTO back into domain types with fail-closed
/// validation of canonical addresses, ranges, ids, flags, and ordering.
pub(crate) fn computation_from_dto(
    dto: &super::super::dto::ComputationStateDto,
) -> Result<GraphComputationOverlay, BundleError> {
    let mut cells = std::collections::BTreeMap::new();
    let mut previous_cell: Option<(SheetId, CellAddr)> = None;
    for cell in &dto.cells {
        let sheet_id = parse_sheet_id(&cell.sheet_id)?;
        let address = parse_canonical_addr(&cell.address, "computation.cell", "address")?;
        let key = (sheet_id, address);
        if let Some(previous) = &previous_cell
            && previous >= &key
        {
            return Err(BundleError::InvalidField {
                context: "document.computation.cells",
                field: "cells",
                reason:
                    "computation cells must be strictly sorted and unique by (sheet_id, address)"
                        .to_owned(),
            });
        }
        previous_cell = Some(key.clone());
        let mut flags = std::collections::BTreeSet::new();
        for flag in &cell.flags {
            let Some(parsed) = teburu_graph::ComputationFlag::parse(flag) else {
                return Err(BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "flags",
                    reason: format!("unknown computation flag {flag:?}"),
                });
            };
            flags.insert(parsed);
        }
        let computed_value = cell
            .computed_value
            .as_ref()
            .map(|value| scalar_from_dto(value, "computation.cell.computed_value"))
            .transpose()?;
        let spill_anchor = match &cell.spill_anchor {
            Some(anchor) => Some(teburu_graph::SpillAnchorState {
                bounds: parse_canonical_range(
                    &anchor.bounds,
                    "computation.cell.spill_anchor",
                    "bounds",
                )?,
                rows: anchor.rows,
                cols: anchor.cols,
                status: anchor.status.clone(),
                obstructed_by: anchor
                    .obstructed_by
                    .as_deref()
                    .map(|text| {
                        parse_canonical_addr(text, "computation.cell.spill_anchor", "obstructed_by")
                    })
                    .transpose()?,
                child_count: anchor.child_count,
            }),
            None => None,
        };
        let spill_owner = match (&cell.spill_owner_sheet_id, &cell.spill_owner_address) {
            (Some(sheet), Some(address)) => Some((
                parse_sheet_id(sheet)?,
                parse_canonical_addr(address, "computation.cell", "spill_owner_address")?,
            )),
            (None, None) => None,
            _ => {
                return Err(BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "spill_owner",
                    reason: "spill owner sheet id and address must both be present or both null"
                        .to_owned(),
                });
            }
        };
        let state = teburu_graph::CellComputationState {
            authored: cell.authored,
            computed: cell.computed,
            dirty: cell.dirty,
            computed_value,
            flags,
            dynamic_functions: cell.dynamic_functions.clone(),
            volatile_functions: cell.volatile_functions.clone(),
            capability_functions: cell.capability_functions.clone(),
            host_functions: cell.host_functions.clone(),
            unresolved_references: usize::try_from(cell.unresolved_references).map_err(|_| {
                BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "unresolved_references",
                    reason: "unresolved reference count exceeds platform usize".to_owned(),
                }
            })?,
            spill_owner,
            spill_anchor,
        };
        cells.insert(key, state);
    }
    let mut dynamic_edges = Vec::with_capacity(dto.dynamic_edges.len());
    for edge in &dto.dynamic_edges {
        if edge.function.trim().is_empty() || edge.target_sheet_name.trim().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.computation.dynamic_edges",
                field: "function/target_sheet_name",
                reason: "dynamic dependency function and target sheet name must be non-empty"
                    .to_owned(),
            });
        }
        dynamic_edges.push(teburu_graph::DynamicDependencyOverlay {
            dependent_sheet_id: parse_sheet_id(&edge.dependent_sheet_id)?,
            dependent_address: parse_canonical_addr(
                &edge.dependent_address,
                "computation.dynamic_edge",
                "dependent_address",
            )?,
            function: edge.function.clone(),
            target_sheet_id: parse_sheet_id(&edge.target_sheet_id)?,
            target_sheet_name: edge.target_sheet_name.clone(),
            bounds: parse_canonical_range(&edge.bounds, "computation.dynamic_edge", "bounds")?,
        });
    }
    let mut spills = Vec::with_capacity(dto.spills.len());
    for spill in &dto.spills {
        if spill.rows == 0 || spill.cols == 0 || spill.status.trim().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.computation.spills",
                field: "rows/cols/status",
                reason: "spill dimensions must be positive and status non-empty".to_owned(),
            });
        }
        let mut children = Vec::with_capacity(spill.children.len());
        let mut previous_child: Option<CellAddr> = None;
        for child in &spill.children {
            let address =
                parse_canonical_addr(&child.address, "computation.spill.child", "address")?;
            if let Some(previous) = &previous_child
                && previous >= &address
            {
                return Err(BundleError::InvalidField {
                    context: "document.computation.spills",
                    field: "children",
                    reason: "spill children must be strictly sorted by address".to_owned(),
                });
            }
            previous_child = Some(address);
            children.push(teburu_graph::SpillChildState {
                address,
                value: child
                    .value
                    .as_ref()
                    .map(|value| scalar_from_dto(value, "computation.spill.child.value"))
                    .transpose()?,
            });
        }
        spills.push(teburu_graph::SpillOverlay {
            sheet_id: parse_sheet_id(&spill.sheet_id)?,
            sheet_name: spill.sheet_name.clone(),
            anchor: parse_canonical_addr(&spill.anchor, "computation.spill", "anchor")?,
            bounds: parse_canonical_range(&spill.bounds, "computation.spill", "bounds")?,
            rows: spill.rows,
            cols: spill.cols,
            status: spill.status.clone(),
            obstructed_by: spill
                .obstructed_by
                .as_deref()
                .map(|text| parse_canonical_addr(text, "computation.spill", "obstructed_by"))
                .transpose()?,
            children,
        });
    }
    let overlay = GraphComputationOverlay {
        calculation_revision: dto.calculation_revision,
        calculation_epoch: dto.calculation_epoch,
        dirty: dto.dirty,
        computed_values_persisted: dto.computed_values_persisted,
        cells,
        dynamic_edges,
        spills,
    };
    overlay
        .validate()
        .map_err(|reason| BundleError::InvalidField {
            context: "document.computation",
            field: "computation",
            reason,
        })?;
    Ok(overlay)
}
