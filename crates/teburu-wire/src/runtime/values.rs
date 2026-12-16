use super::{
    BindingManifest, BindingManifestDto, InputValue, InputValueDto, MANIFEST_SCHEMA_ID,
    MANIFEST_SCHEMA_VERSION, OutputValue, OutputValueDto, RuntimeWireError, RuntimeWireLimits,
    check_dto_header, convert, deserialize_value, encode_canonical, migrate_manifest_to_current,
    parse_value_bytes, parse_value_str,
};

impl InputValueDto {
    /// Converts a domain input value to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for non-finite numbers or oversized
    /// matrix dimensions.
    pub fn from_input_value(value: &InputValue) -> Result<Self, RuntimeWireError> {
        convert::input_value_to_dto(value)
    }

    /// Converts this input value DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices or
    /// malformed/oversized Base64.
    pub fn to_input_value(&self) -> Result<InputValue, RuntimeWireError> {
        self.to_input_value_with_limits(&RuntimeWireLimits::DEFAULT)
    }

    /// Converts this input value DTO to the domain type with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices or
    /// malformed/oversized Base64.
    pub fn to_input_value_with_limits(
        &self,
        limits: &RuntimeWireLimits,
    ) -> Result<InputValue, RuntimeWireError> {
        convert::input_value_from_dto(self, limits)
    }
}

impl OutputValueDto {
    /// Converts a domain output value to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for non-finite numbers or oversized
    /// matrix dimensions.
    pub fn from_output_value(value: &OutputValue) -> Result<Self, RuntimeWireError> {
        convert::output_value_to_dto(value)
    }

    /// Converts this output value DTO to the domain type.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] for invalid dates/errors/matrices.
    pub fn to_output_value(&self) -> Result<OutputValue, RuntimeWireError> {
        convert::output_value_from_dto(self)
    }
}

impl BindingManifestDto {
    /// Converts a domain binding manifest to its versioned DTO (validating
    /// structure, reserved/duplicate names, constraints, and defaults).
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeWireError::Validation`] with diagnostics when the
    /// manifest is structurally invalid, or a non-finite/encoding error.
    pub fn from_manifest(manifest: &BindingManifest) -> Result<Self, RuntimeWireError> {
        convert::manifest_to_dto(manifest)
    }

    /// Converts this manifest DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on unsupported schema/version, invalid
    /// values, or validation diagnostics.
    pub fn to_manifest(&self) -> Result<BindingManifest, RuntimeWireError> {
        self.to_manifest_with_limits(&RuntimeWireLimits::DEFAULT)
    }

    /// Converts this manifest DTO to the domain type with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on unsupported schema/version, invalid
    /// values, limit exhaustion, or validation diagnostics.
    pub fn to_manifest_with_limits(
        &self,
        limits: &RuntimeWireLimits,
    ) -> Result<BindingManifest, RuntimeWireError> {
        check_dto_header(
            &self.schema,
            self.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        convert::manifest_from_dto(self, limits)
    }

    /// Serializes this manifest DTO as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when schema/version or values are invalid.
    pub fn to_canonical_json_string(&self) -> Result<String, RuntimeWireError> {
        let _ = self.to_manifest()?;
        encode_canonical(self, "encode binding manifest")
    }

    /// Serializes this manifest DTO as canonical JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on validation or serialization failure.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, RuntimeWireError> {
        self.to_canonical_json_string().map(String::into_bytes)
    }

    /// Decodes a manifest DTO from JSON text with default limits, applying the
    /// ordered manifest migration framework and checking schema/version.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON, unsupported
    /// schema/version, unknown fields, invalid fields, or validation errors.
    pub fn from_json_str(input: &str) -> Result<Self, RuntimeWireError> {
        Self::from_json_str_with_limits(input, &RuntimeWireLimits::DEFAULT)
    }

    /// Decodes a manifest DTO from JSON text with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed JSON, unsupported
    /// schema/version, unknown fields, invalid fields, limit exhaustion, or
    /// validation errors.
    pub fn from_json_str_with_limits(
        input: &str,
        limits: &RuntimeWireLimits,
    ) -> Result<Self, RuntimeWireError> {
        let value = parse_value_str(input, limits)?;
        let value = migrate_manifest_to_current(value)?;
        let dto: Self = deserialize_value(value, "deserialize binding manifest")?;
        check_dto_header(
            &dto.schema,
            dto.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        let _ = dto.to_manifest_with_limits(limits)?;
        Ok(dto)
    }

    /// Decodes a manifest DTO from JSON bytes with default limits.
    ///
    /// # Errors
    ///
    /// See [`Self::from_json_str`].
    pub fn from_json_bytes(input: &[u8]) -> Result<Self, RuntimeWireError> {
        Self::from_json_bytes_with_limits(input, &RuntimeWireLimits::DEFAULT)
    }

    /// Decodes a manifest DTO from JSON bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// See [`Self::from_json_str_with_limits`].
    pub fn from_json_bytes_with_limits(
        input: &[u8],
        limits: &RuntimeWireLimits,
    ) -> Result<Self, RuntimeWireError> {
        let value = parse_value_bytes(input, limits)?;
        let value = migrate_manifest_to_current(value)?;
        let dto: Self = deserialize_value(value, "deserialize binding manifest")?;
        check_dto_header(
            &dto.schema,
            dto.schema_version,
            MANIFEST_SCHEMA_ID,
            MANIFEST_SCHEMA_VERSION,
        )?;
        let _ = dto.to_manifest_with_limits(limits)?;
        Ok(dto)
    }
}
