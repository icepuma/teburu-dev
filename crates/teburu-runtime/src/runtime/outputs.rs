use super::{
    BTreeMap, CellAddr, ErrorAnalysis, ErrorCell, ErrorExplanation, OutputMetadata, OutputRead,
    OutputValue, RuntimeError, SessionState, WorkbookRuntime, convert_output_value,
};

impl WorkbookRuntime {
    /// Returns freshness metadata for an output binding.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownOutput`] for unknown names.
    pub fn output_metadata(&self, name: &str) -> Result<OutputMetadata, RuntimeError> {
        if self.manifest.output(name).is_none() {
            return Err(RuntimeError::UnknownOutput {
                name: name.to_owned(),
            });
        }
        let is_workbook = self
            .manifest
            .output(name)
            .is_some_and(|binding| binding.target.is_workbook_target());
        Ok(OutputMetadata {
            fresh: if is_workbook {
                !self.dirty && self.evaluation.is_some()
            } else {
                self.workflow_outputs.contains_key(name)
                    || matches!(self.state, SessionState::Completed)
            },
            recalc_generation: self.recalc_generation,
            working_revision: self.working_revision,
        })
    }

    /// Reads one output binding with typed/shape/constraint conversion and
    /// freshness enforcement.
    ///
    /// In manual mode a dirty session returns [`RuntimeError::OutputStale`];
    /// call [`Self::recalculate`] first. Excel error values are returned as
    /// [`OutputValue::Error`], not errors.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownOutput`], [`RuntimeError::OutputStale`],
    /// or [`RuntimeError::OutputConversion`].
    pub fn read_output(&self, name: &str) -> Result<OutputValue, RuntimeError> {
        let binding = self
            .manifest
            .output(name)
            .ok_or_else(|| RuntimeError::UnknownOutput {
                name: name.to_owned(),
            })?;
        if !binding.target.is_workbook_target() {
            if let Some(value) = self.workflow_outputs.get(name) {
                return Ok(value.clone());
            }
            if let crate::binding::BindingTarget::WorkflowReturn { workflow }
            | crate::binding::BindingTarget::ProcedureReturn {
                procedure: workflow,
            } = &binding.target
                && let Some(value) = self.workflow_outputs.get(workflow)
            {
                return Ok(value.clone());
            }
            if let crate::binding::BindingTarget::MessageEvent { name: event_name } =
                &binding.target
            {
                if let Some(message) = self
                    .messages
                    .iter()
                    .rev()
                    .find(|message| {
                        message
                            .title
                            .as_deref()
                            .is_some_and(|title| title.eq_ignore_ascii_case(event_name))
                    })
                    .or_else(|| {
                        (event_name.eq_ignore_ascii_case("message")
                            || event_name.eq_ignore_ascii_case("last"))
                        .then(|| self.messages.last())
                        .flatten()
                    })
                {
                    return Ok(OutputValue::Text(message.text.clone()));
                }
                if let Some(value) = self
                    .messages
                    .last()
                    .map(|message| OutputValue::Text(message.text.clone()))
                {
                    return Ok(value);
                }
            }
            return Ok(OutputValue::Empty);
        }
        if self.dirty || self.evaluation.is_none() {
            return Err(RuntimeError::OutputStale {
                output: name.to_owned(),
            });
        }
        let Some(evaluation) = self.evaluation.as_ref() else {
            return Err(RuntimeError::OutputStale {
                output: name.to_owned(),
            });
        };
        let Some(target) = self.resolved_outputs.get(name) else {
            return Err(RuntimeError::UnknownOutput {
                name: name.to_owned(),
            });
        };
        let raw = crate::validation::read_raw_output(
            self.base.workbook(),
            target,
            binding.shape,
            evaluation,
            &self.overlays,
        )
        .map_err(|error| RuntimeError::OutputConversion {
            output: name.to_owned(),
            error,
        })?;
        convert_output_value(
            raw,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            target.rows,
            target.cols,
            self.date_system(),
        )
        .map_err(|error| RuntimeError::OutputConversion {
            output: name.to_owned(),
            error,
        })
    }

    /// Convenience alias for [`Self::read_output`].
    ///
    /// # Errors
    ///
    /// See [`Self::read_output`].
    pub fn output(&self, name: &str) -> Result<OutputValue, RuntimeError> {
        self.read_output(name)
    }

    /// Reads one output with freshness metadata.
    ///
    /// # Errors
    ///
    /// See [`Self::read_output`].
    pub fn read_output_with_metadata(&self, name: &str) -> Result<OutputRead, RuntimeError> {
        let value = self.read_output(name)?;
        let metadata = self.output_metadata(name)?;
        Ok(OutputRead {
            name: name.to_owned(),
            value,
            metadata,
        })
    }

    /// Reads every output binding in manifest order.
    ///
    /// # Errors
    ///
    /// Propagates the first output error.
    pub fn read_outputs(&self) -> Result<BTreeMap<String, OutputValue>, RuntimeError> {
        let mut outputs = BTreeMap::new();
        for output in &self.manifest.outputs {
            outputs.insert(output.name.clone(), self.read_output(&output.name)?);
        }
        Ok(outputs)
    }

    /// Returns the cached error analysis from the last recalculation.
    #[must_use]
    pub const fn error_analysis(&self) -> Option<&ErrorAnalysis> {
        self.analysis.as_ref()
    }

    /// Returns error-valued cells from the last recalculation.
    #[must_use]
    pub fn error_cells(&self) -> &[ErrorCell] {
        self.analysis
            .as_ref()
            .map_or(&[], |analysis| analysis.error_cells.as_slice())
    }

    /// Returns output error states from the last recalculation.
    #[must_use]
    pub fn output_errors(&self) -> &[crate::validation::OutputErrorState] {
        self.analysis
            .as_ref()
            .map_or(&[], |analysis| analysis.output_errors.as_slice())
    }

    /// Explains an error cell from the last recalculation.
    #[must_use]
    pub fn explain_error(&self, sheet_name: &str, cell: CellAddr) -> Option<ErrorExplanation> {
        self.analysis
            .as_ref()
            .and_then(|analysis| analysis.explain_error(sheet_name, cell))
    }

    /// Explains an output's error state from the last recalculation.
    #[must_use]
    pub fn explain_output(&self, output: &str) -> Option<ErrorExplanation> {
        self.analysis
            .as_ref()
            .and_then(|analysis| analysis.explain_output(output))
    }
}
