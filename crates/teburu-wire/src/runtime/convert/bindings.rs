use super::{
    BINDING_MANIFEST_VERSION, BindingManifest, BindingManifestDto, Diagnostic, InputBinding,
    InputBindingDto, OutputBinding, OutputBindingDto, RuntimeWireError, RuntimeWireLimits,
    binding_shape_from_dto, binding_shape_to_dto, binding_type_from_dto, binding_type_to_dto,
    constraints_from_dto, constraints_to_dto, input_value_from_dto, input_value_to_dto,
    overwrite_from_dto, overwrite_to_dto, target_from_dto, target_to_dto,
    validate_manifest_structure,
};

fn input_binding_to_dto(binding: &InputBinding) -> Result<InputBindingDto, RuntimeWireError> {
    Ok(InputBindingDto {
        name: binding.name.clone(),
        target: target_to_dto(&binding.target),
        value_type: binding_type_to_dto(&binding.value_type),
        shape: binding_shape_to_dto(binding.shape),
        constraints: constraints_to_dto(&binding.constraints)?,
        default: binding
            .default
            .as_ref()
            .map(input_value_to_dto)
            .transpose()?,
        overwrite: overwrite_to_dto(binding.overwrite),
        description: binding.description.clone(),
    })
}

fn input_binding_from_dto(
    dto: &InputBindingDto,
    limits: &RuntimeWireLimits,
) -> Result<InputBinding, RuntimeWireError> {
    Ok(InputBinding {
        name: dto.name.clone(),
        target: target_from_dto(&dto.target)?,
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        default: dto
            .default
            .as_ref()
            .map(|value| input_value_from_dto(value, limits))
            .transpose()?,
        overwrite: overwrite_from_dto(dto.overwrite),
        description: dto.description.clone(),
    })
}

fn output_binding_to_dto(binding: &OutputBinding) -> Result<OutputBindingDto, RuntimeWireError> {
    Ok(OutputBindingDto {
        name: binding.name.clone(),
        target: target_to_dto(&binding.target),
        value_type: binding_type_to_dto(&binding.value_type),
        shape: binding_shape_to_dto(binding.shape),
        constraints: constraints_to_dto(&binding.constraints)?,
        description: binding.description.clone(),
    })
}

fn output_binding_from_dto(dto: &OutputBindingDto) -> Result<OutputBinding, RuntimeWireError> {
    Ok(OutputBinding {
        name: dto.name.clone(),
        target: target_from_dto(&dto.target)?,
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        description: dto.description.clone(),
    })
}

fn validate_manifest_domain(manifest: &BindingManifest) -> Result<(), RuntimeWireError> {
    let diagnostics = validate_manifest_structure(manifest);
    if diagnostics.iter().any(Diagnostic::is_error) {
        return Err(RuntimeWireError::Validation {
            context: "binding manifest",
            diagnostics,
        });
    }
    Ok(())
}

/// Converts a domain binding manifest to its versioned wire DTO.
pub(crate) fn manifest_to_dto(
    manifest: &BindingManifest,
) -> Result<BindingManifestDto, RuntimeWireError> {
    if manifest.version != BINDING_MANIFEST_VERSION {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: super::super::MANIFEST_SCHEMA_ID,
            found: u64::from(manifest.version),
            supported: BINDING_MANIFEST_VERSION,
        });
    }
    validate_manifest_domain(manifest)?;
    Ok(BindingManifestDto {
        schema: super::super::MANIFEST_SCHEMA_ID.to_owned(),
        schema_version: super::super::MANIFEST_SCHEMA_VERSION,
        version: manifest.version,
        inputs: manifest
            .inputs
            .iter()
            .map(input_binding_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        outputs: manifest
            .outputs
            .iter()
            .map(output_binding_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a manifest DTO to the domain type with fail-closed validation.
pub(crate) fn manifest_from_dto(
    dto: &BindingManifestDto,
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    if dto.version != BINDING_MANIFEST_VERSION {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: super::super::MANIFEST_SCHEMA_ID,
            found: u64::from(dto.version),
            supported: BINDING_MANIFEST_VERSION,
        });
    }
    let manifest = BindingManifest {
        version: dto.version,
        inputs: dto
            .inputs
            .iter()
            .map(|binding| input_binding_from_dto(binding, limits))
            .collect::<Result<Vec<_>, _>>()?,
        outputs: dto
            .outputs
            .iter()
            .map(output_binding_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
    };
    validate_manifest_domain(&manifest)?;
    Ok(manifest)
}
