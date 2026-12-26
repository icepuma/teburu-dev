use super::{
    FormSpec, ImportedWorkbook, JsValue, JsonValue, Program, VbaProject, VbaProjectHandle,
    VbaSessionHandle, WasmError, json, json_to_js, map_facade, parse_project_forms,
    vba_args_from_js, wasm_bindgen, workbook_event_from_js,
};
use crate::error::{map_vba, map_vba_parse};

#[wasm_bindgen(js_class = "VbaProject")]
impl VbaProjectHandle {
    /// Parses a `vbaProject.bin` payload read-only.
    pub fn parse(bytes: &[u8]) -> Result<VbaProjectHandle, JsValue> {
        Self::parse_internal(bytes).map_err(|error| error.to_js())
    }

    /// Extracts and parses the `vbaProject.bin` part from workbook bytes.
    #[wasm_bindgen(js_name = "fromWorkbookBytes")]
    pub fn from_workbook_bytes(bytes: &[u8]) -> Result<VbaProjectHandle, JsValue> {
        let result = (|| -> Result<VbaProjectHandle, WasmError> {
            let imported = ImportedWorkbook::from_bytes(bytes).map_err(map_facade)?;
            let project_bytes = imported.vba_project_bytes().ok_or_else(|| {
                WasmError::not_found("workbook does not contain a vbaProject.bin part")
            })?;
            Self::parse_internal(project_bytes)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Returns a compact project summary.
    pub fn summary(&self) -> Result<JsValue, JsValue> {
        let metadata = self.project.metadata();
        let value = json!({
            "name": metadata.name,
            "protected": self.project.is_protected(),
            "executable": self.project.ensure_executable().is_ok(),
            "modules": self.project.modules().iter().map(|module| json!({
                "name": module.name,
                "kind": module.kind.as_str(),
                "streamName": module.stream_name,
                "readOnly": module.read_only,
                "private": module.private,
                "procedureCount": module.procedures.len(),
            })).collect::<Vec<_>>(),
            "warningCount": self.project.warnings().len(),
            "referenceCount": metadata.references.len(),
            "codepage": metadata.codepage,
            "programParsed": self.program.is_some(),
            "programError": self.program_error,
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns project metadata.
    pub fn metadata(&self) -> Result<JsValue, JsValue> {
        let metadata = self.project.metadata();
        let value = json!({
            "name": metadata.name,
            "codepage": metadata.codepage,
            "sysKind": metadata.sys_kind,
            "lcid": metadata.lcid,
            "lcidInvoke": metadata.lcid_invoke,
            "id": metadata.id,
            "description": metadata.description,
            "helpFilePath": metadata.help_file_path,
            "helpContext": metadata.help_context,
            "constants": metadata.constants,
            "version": metadata.version.as_ref().map(|version| json!({
                "major": version.major,
                "minor": version.minor,
            })),
            "references": metadata.references.iter().map(|reference| json!({
                "name": reference.name,
                "kind": format!("{:?}", reference.kind),
                "libid": reference.libid.as_ref().map(|libid| format!("{libid:?}")),
            })).collect::<Vec<_>>(),
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists modules with kind, stream name, and procedure count.
    pub fn modules(&self) -> Result<JsValue, JsValue> {
        let value = json!(
            self.project
                .modules()
                .iter()
                .map(|module| json!({
                    "name": module.name,
                    "kind": module.kind.as_str(),
                    "streamName": module.stream_name,
                    "docString": module.doc_string,
                    "readOnly": module.read_only,
                    "private": module.private,
                    "procedures": module.procedures.iter().map(|procedure| json!({
                        "name": procedure.name,
                        "kind": format!("{:?}", procedure.kind),
                    })).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists all parsed procedures with parameters and macro/UDF flags.
    pub fn procedures(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .procedures
                .iter()
                .map(procedure_symbol_json)
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists callable macro candidates (public `Sub`/`Function`).
    pub fn macros(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .macros
                .iter()
                .map(|candidate| json!({
                    "module": candidate.module,
                    "name": candidate.name,
                    "kind": format!("{:?}", candidate.kind),
                    "visibility": format!("{:?}", candidate.visibility),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists public UDF candidates.
    pub fn udfs(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .udfs
                .iter()
                .map(|candidate| json!({
                    "module": candidate.module,
                    "name": candidate.name,
                    "kind": format!("{:?}", candidate.kind),
                    "visibility": format!("{:?}", candidate.visibility),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists event procedures.
    #[wasm_bindgen(js_name = "eventProcedures")]
    pub fn event_procedures(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .event_procedures
                .iter()
                .map(|event| json!({
                    "module": event.module,
                    "moduleKind": event.module_kind.as_str(),
                    "name": event.name,
                    "objectName": event.object_name,
                    "eventName": event.event_name,
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Parses and lists project forms with structured form input specs.
    pub fn forms(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let forms = parse_project_forms(&self.project).map_err(|error| {
                WasmError::new("teburu.vba_forms", error.to_string()).with_details(json!({
                    "kind": "vba_forms",
                    "code": error.code,
                    "line": error.line,
                }))
            })?;
            Ok(JsonValue::Array(
                forms
                    .iter()
                    .map(|form| {
                        json!({
                            "name": form.name,
                            "spec": vba_form_spec_json(&form.spec),
                            "controls": form.controls.iter().map(|control| json!({
                                "controlType": control.control_type,
                                "name": control.name,
                                "properties": control.properties,
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect(),
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns non-fatal parse warnings.
    pub fn warnings(&self) -> Result<JsValue, JsValue> {
        let value = json!(
            self.project
                .warnings()
                .iter()
                .map(|warning| json!({
                    "code": warning.code,
                    "message": warning.message,
                    "offset": warning.offset,
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns whether the project is protected/locked.
    #[wasm_bindgen(js_name = "isProtected")]
    pub fn is_protected(&self) -> bool {
        self.project.is_protected()
    }

    /// Returns whether the project can execute without a password.
    #[wasm_bindgen(js_name = "isExecutable")]
    pub fn is_executable(&self) -> bool {
        self.project.ensure_executable().is_ok()
    }

    /// Verifies a project password without mutating project bytes.
    #[wasm_bindgen(js_name = "verifyPassword")]
    pub fn verify_password(&self, password: &str) -> Result<bool, JsValue> {
        self.project
            .verify_password(password)
            .map_err(|error| map_vba(error).to_js())
    }

    /// Reads decoded VBA text after checking project access.
    ///
    /// # Errors
    ///
    /// Returns an error for a locked project or unknown module.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen receives optional JS strings as owned values"
    )]
    #[wasm_bindgen(js_name = "moduleSource")]
    pub fn module_source(&self, name: &str, password: Option<String>) -> Result<String, JsValue> {
        self.project
            .ensure_executable_with_password(password.as_deref())
            .map_err(|error| map_vba(error).to_js())?;
        self.project
            .module(name)
            .map(|module| module.source.clone())
            .ok_or_else(|| WasmError::not_found(format!("Unknown VBA module: {name}")).to_js())
    }

    /// Compiles a separate in-memory project. Never runs code or rewrites workbook bytes.
    ///
    /// # Errors
    ///
    /// Returns an error if access, module lookup, limits or compilation fail.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen receives optional JS strings as owned values"
    )]
    #[wasm_bindgen(js_name = "withModuleSource")]
    pub fn with_module_source(
        &self,
        name: &str,
        source: String,
        password: Option<String>,
    ) -> Result<VbaProjectHandle, JsValue> {
        self.with_module_source_internal(name, source, password.as_deref())
            .map_err(|error| error.to_js())
    }

    /// Creates a resumable macro session for this project.
    #[wasm_bindgen(js_name = "createSession")]
    pub fn create_session(&self, options: Option<JsValue>) -> Result<VbaSessionHandle, JsValue> {
        VbaSessionHandle::from_project_handle(self, options).map_err(|error| error.to_js())
    }

    /// Convenience: creates a session and starts one macro invocation.
    #[wasm_bindgen(js_name = "runMacro")]
    pub fn run_macro(
        &self,
        procedure: &str,
        args: Option<JsValue>,
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut session = VbaSessionHandle::from_project_handle(self, options)?;
            let parsed_args = vba_args_from_js(args)?;
            session.start_with_args(procedure, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Convenience: creates a session and triggers one event.
    #[wasm_bindgen(js_name = "runEvent")]
    pub fn run_event(
        &self,
        event: JsValue,
        args: Option<JsValue>,
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut session = VbaSessionHandle::from_project_handle(self, options)?;
            let parsed_event = workbook_event_from_js(event)?;
            let parsed_args = vba_args_from_js(args)?;
            session.start_event_with_args(&parsed_event, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }
}

impl VbaProjectHandle {
    pub(crate) fn parse_internal(bytes: &[u8]) -> Result<Self, WasmError> {
        Self::parse_internal_with_limits(bytes, &teburu::teburu_core::Limits::default())
    }

    pub(crate) fn parse_internal_with_limits(
        bytes: &[u8],
        limits: &teburu::teburu_core::Limits,
    ) -> Result<Self, WasmError> {
        let project = VbaProject::parse_with_limits(bytes, limits).map_err(map_vba)?;
        let (program, program_error) = compile_project_partial(&project);
        Ok(Self {
            project,
            program,
            program_error,
        })
    }

    pub(crate) fn with_module_source_internal(
        &self,
        name: &str,
        source: String,
        password: Option<&str>,
    ) -> Result<Self, WasmError> {
        let project = self
            .project
            .with_module_source(name, source, password)
            .map_err(map_vba)?;
        let parser_limits = teburu::teburu_vba::ParserLimits::default();
        match Program::from_project(&project, &parser_limits) {
            Ok(program) => Ok(Self {
                project,
                program: Some(program),
                program_error: None,
            }),
            Err(first_error) => {
                // Keep unrelated broken modules from blocking edits to a valid
                // module, while still rejecting syntax errors in the edited module.
                let mut partial =
                    teburu::teburu_vba::parse_project_modules(&project, &parser_limits);
                let edited_parsed = partial
                    .modules
                    .iter()
                    .any(|module| module.name.eq_ignore_ascii_case(name));
                if !edited_parsed {
                    let Some(edited_meta) = project.module(name) else {
                        return Err(map_vba_parse(first_error));
                    };
                    match teburu::teburu_vba::parser::parse_module_named_structured(
                        &edited_meta.source,
                        Some(&edited_meta.name),
                        &parser_limits,
                    ) {
                        Ok(module) => {
                            partial.modules.push(teburu::teburu_vba::ParsedModule {
                                name: edited_meta.name.clone(),
                                kind: edited_meta.kind,
                                module,
                            });
                            partial
                                .diagnostics
                                .retain(|diag| !diag.module.eq_ignore_ascii_case(name));
                        }
                        Err(parse_error) => return Err(map_vba_parse(parse_error)),
                    }
                }
                let program = Program::from_parsed(partial.modules);
                let summary = format_skipped_modules(&partial.diagnostics, &first_error);
                Ok(Self {
                    project,
                    program: Some(program),
                    program_error: Some(summary),
                })
            }
        }
    }

    fn program_ref(&self) -> Result<&Program, WasmError> {
        match &self.program {
            Some(program) => Ok(program),
            None => Err(WasmError::new(
                "teburu.vba_parse",
                self.program_error
                    .clone()
                    .unwrap_or_else(|| "VBA project could not be compiled".to_owned()),
            )),
        }
    }
}

fn compile_project_partial(project: &VbaProject) -> (Option<Program>, Option<String>) {
    let parser_limits = teburu::teburu_vba::ParserLimits::default();
    match Program::from_project(project, &parser_limits) {
        Ok(program) => (Some(program), None),
        Err(first_error) => {
            // Keep readable modules inspectable and runnable when one module uses
            // unsupported syntax. `parse_project_modules` disables structured file
            // statements, so the error summary records every skipped module.
            let partial = teburu::teburu_vba::parse_project_modules(project, &parser_limits);
            if partial.modules.is_empty() {
                (None, Some(first_error.to_string()))
            } else {
                let program = Program::from_parsed(partial.modules);
                let summary = format_skipped_modules(&partial.diagnostics, &first_error);
                (Some(program), Some(summary))
            }
        }
    }
}

fn format_skipped_modules(
    diagnostics: &[teburu::teburu_vba::SymbolDiagnostic],
    first_error: &teburu::teburu_vba::ParseError,
) -> String {
    if diagnostics.is_empty() {
        return first_error.to_string();
    }
    let shown = diagnostics
        .iter()
        .take(5)
        .map(|diag| format!("{}: {} ({})", diag.module, diag.code, diag.message))
        .collect::<Vec<_>>()
        .join("; ");
    let remaining = diagnostics.len().saturating_sub(5);
    let suffix = if remaining > 0 {
        format!("; and {remaining} more")
    } else {
        String::new()
    };
    format!(
        "Skipped {} VBA {}: {shown}{suffix}",
        diagnostics.len(),
        if diagnostics.len() == 1 {
            "module"
        } else {
            "modules"
        }
    )
}

fn procedure_symbol_json(procedure: &teburu::teburu_vba::ProcedureSymbol) -> JsonValue {
    json!({
        "module": procedure.module,
        "moduleKind": procedure.module_kind.as_str(),
        "startLine": procedure.span.start_line,
        "name": procedure.name,
        "kind": format!("{:?}", procedure.kind),
        "visibility": format!("{:?}", procedure.visibility),
        "isDefault": procedure.is_default,
        "isStatic": procedure.is_static,
        "isEvent": procedure.is_event_procedure,
        "isUdf": procedure.is_udf_candidate,
        "isMacro": procedure.is_macro_candidate,
        "returnType": procedure.return_type,
        "parameters": procedure.parameters.iter().map(|parameter| json!({
            "name": parameter.name,
            "passMode": parameter.pass_mode.map(|mode| format!("{mode:?}")),
            "optional": parameter.optional,
            "paramArray": parameter.param_array,
            "isArray": parameter.is_array,
            "typeName": parameter.type_name,
        })).collect::<Vec<_>>(),
    })
}

pub(super) fn vba_form_spec_json(spec: &FormSpec) -> JsonValue {
    json!({
        "name": spec.name,
        "title": spec.title,
        "description": spec.description,
        "submitLabel": spec.submit_label,
        "cancelLabel": spec.cancel_label,
        "maxResponseBytes": spec.max_response_bytes,
        "fields": spec.fields.iter().map(|field| json!({
            "name": field.name,
            "label": field.label,
            "valueType": field.value_type.as_str(),
            "defaultValue": field.default_value,
            "required": field.required,
            "validation": {
                "min": field.validation.min,
                "max": field.validation.max,
                "minLength": field.validation.min_length,
                "maxLength": field.validation.max_length,
                "allowedValues": field.validation.allowed_values,
                "requiredPrefix": field.validation.required_prefix,
            },
            "options": field.options,
            "events": field.events,
            "controlType": field.control_type,
        })).collect::<Vec<_>>(),
    })
}
