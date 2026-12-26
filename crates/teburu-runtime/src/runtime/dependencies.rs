use super::{
    BTreeMap, BTreeSet, CellLocation, Dependency, NodeKind, RuntimeError, ValidationMode,
    ValidationOptions, ValidationReport, WorkbookRuntime, collect_static_diagnostics,
    extract_dependencies, graph_location, runtime_dependency_touches_target,
};

impl WorkbookRuntime {
    fn bound_dependencies_by_location(&self) -> BTreeMap<CellLocation, Vec<Dependency>> {
        let mut sheet_names = BTreeMap::new();
        for sheet in self.base.workbook().sheets() {
            sheet_names.insert(sheet.id().clone(), sheet.name().as_str().to_owned());
        }
        let mut result = BTreeMap::new();
        for entry in &self.bound.formulas {
            let Some(bound_formula) = entry.result.bound.as_ref() else {
                continue;
            };
            let Some(sheet_name) = sheet_names.get(&entry.sheet_id) else {
                continue;
            };
            let location =
                CellLocation::new(entry.sheet_id.clone(), sheet_name.clone(), entry.address);
            result.insert(location, extract_dependencies(bound_formula).dependencies);
        }
        result
    }

    /// Maps each input binding name to output binding names whose values depend
    /// on it (directly or transitively), using static dependencies and the
    /// property graph.
    #[must_use]
    pub fn input_to_output_dependencies(&self) -> BTreeMap<String, Vec<String>> {
        let formula_deps = self.bound_dependencies_by_location();
        let mut map = BTreeMap::new();
        for input in &self.manifest.inputs {
            let Some(target) = self.resolved_inputs.get(&input.name) else {
                continue;
            };
            let mut impacted: BTreeSet<CellLocation> = BTreeSet::new();
            for (formula_location, deps) in &formula_deps {
                if deps
                    .iter()
                    .any(|dependency| runtime_dependency_touches_target(dependency, target))
                {
                    impacted.insert(formula_location.clone());
                }
            }
            // Also use graph impact analysis for present cells covered by the
            // input target.
            for node in self.graph.nodes_of_kind(NodeKind::Cell) {
                let Some(location) = graph_location(node) else {
                    continue;
                };
                if location.sheet_id != target.sheet_id || !target.contains(location.cell) {
                    continue;
                }
                for dependent in self.graph.transitive_dependents(&node.id) {
                    if let Some(node) = self.graph.node(&dependent)
                        && let Some(location) = graph_location(node)
                    {
                        impacted.insert(location);
                    }
                }
            }
            // Propagate from static formula dependents through the graph too.
            let direct_formulas: Vec<CellLocation> = impacted.iter().cloned().collect();
            for location in direct_formulas {
                if let Some(node_id) = self.graph.cell_node_id(&location.sheet_id, location.cell) {
                    for dependent in self.graph.transitive_dependents(node_id) {
                        if let Some(node) = self.graph.node(&dependent)
                            && let Some(dependent_location) = graph_location(node)
                        {
                            impacted.insert(dependent_location);
                        }
                    }
                }
            }
            let mut outputs = Vec::new();
            for output in &self.manifest.outputs {
                let Some(output_target) = self.resolved_outputs.get(&output.name) else {
                    continue;
                };
                let overlaps_input = output_target.overlaps(target);
                let downstream = impacted.iter().any(|location| {
                    location.sheet_id == output_target.sheet_id
                        && output_target.contains(location.cell)
                });
                if overlaps_input || downstream {
                    outputs.push(output.name.clone());
                }
            }
            map.insert(input.name.clone(), outputs);
        }
        map
    }

    /// Returns output bindings that depend on a specific input binding.
    #[must_use]
    pub fn outputs_affected_by_input(&self, input: &str) -> Vec<String> {
        self.input_to_output_dependencies()
            .remove(input)
            .unwrap_or_default()
    }

    /// Maps error cell location strings (`"Sheet1!A1"`) to affected output
    /// binding names from the last recalculation.
    #[must_use]
    pub fn error_to_affected_outputs(&self) -> BTreeMap<String, Vec<String>> {
        let mut map = BTreeMap::new();
        for cell in self.error_cells() {
            map.insert(cell.location.to_string(), cell.affected_outputs.clone());
        }
        map
    }

    /// Runs full validation using the runtime's configured validation policy
    /// and lints.
    ///
    /// # Errors
    ///
    /// Propagates recalculation/api errors (for example exhausted limits).
    pub fn validate(&mut self) -> Result<ValidationReport, RuntimeError> {
        let options = ValidationOptions {
            mode: ValidationMode::Full,
            policy: self.options.validation_policy,
            lints: self.options.lints.clone(),
        };
        self.validate_with(options)
    }

    /// Runs validation with explicit mode/policy/lints.
    ///
    /// Static-only mode never recalculates. Full mode recalculates if the
    /// session is dirty or has no current results, then includes post-calc
    /// error analysis and diagnostics.
    ///
    /// # Errors
    ///
    /// Propagates recalculation/api errors when full mode recalculates.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned ValidationOptions for ergonomic callers"
    )]
    pub fn validate_with(
        &mut self,
        options: ValidationOptions,
    ) -> Result<ValidationReport, RuntimeError> {
        let mut diagnostics = collect_static_diagnostics(
            self.base.workbook(),
            &self.bound,
            &self.graph,
            &self.graph_diagnostics,
            &self.manifest,
            &self.manifest_diagnostics,
            &self.resolved_inputs,
            &self.resolved_outputs,
            &options.lints,
            &self.options.limits,
            &self.session_diagnostics,
        );
        let mut analysis = None;
        if options.mode == ValidationMode::Full {
            if self.dirty || self.current_evaluation().is_none() || self.analysis.is_none() {
                self.recalculate()?;
            }
            if let Some(current) = &self.analysis {
                diagnostics.extend(current.diagnostics.iter().cloned());
                analysis = Some(current.clone());
            }
        }
        Ok(ValidationReport::build(
            options.mode,
            options.policy,
            diagnostics,
            analysis,
            self.pending_inputs.clone(),
            self.pending_capabilities.clone(),
        ))
    }
}
