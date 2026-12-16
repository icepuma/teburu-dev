use super::{
    CapabilityRequest, CapabilityRequestDto, CapabilityResult, CapabilityResultDto, FormSpec,
    FormSpecDto, InputRequest, InputRequestDto, InputResponse, InputResponseDto, InputSpec,
    InputSpecDto, MessageEvent, MessageEventDto, RuntimeWireError, RuntimeWireLimits, convert,
};

impl InputSpecDto {
    /// Converts a domain input spec to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the spec definition is invalid.
    pub fn from_spec(spec: &InputSpec) -> Result<Self, RuntimeWireError> {
        convert::input_spec_to_dto(spec)
    }

    /// Converts this input spec DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the spec definition is invalid.
    pub fn to_spec(&self) -> Result<InputSpec, RuntimeWireError> {
        convert::input_spec_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl FormSpecDto {
    /// Converts a domain form spec to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the form definition is invalid.
    pub fn from_form(form: &FormSpec) -> Result<Self, RuntimeWireError> {
        convert::form_spec_to_dto(form)
    }

    /// Converts this form spec DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the form definition is invalid.
    pub fn to_form(&self) -> Result<FormSpec, RuntimeWireError> {
        convert::form_spec_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl MessageEventDto {
    /// Converts a domain message event to its wire DTO.
    #[must_use]
    pub fn from_event(event: &MessageEvent) -> Self {
        convert::message_event_to_dto(event)
    }

    /// Converts this message event DTO to the domain type.
    #[must_use]
    pub fn to_event(&self) -> MessageEvent {
        convert::message_event_from_dto(self)
    }
}

impl InputRequestDto {
    /// Converts a domain input request to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or spec is invalid.
    pub fn from_request(request: &InputRequest) -> Result<Self, RuntimeWireError> {
        convert::input_request_to_dto(request)
    }

    /// Converts this input request DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or spec is invalid.
    pub fn to_request(&self) -> Result<InputRequest, RuntimeWireError> {
        convert::input_request_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl InputResponseDto {
    /// Converts a domain input response to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or value is invalid.
    pub fn from_response(response: &InputResponse) -> Result<Self, RuntimeWireError> {
        convert::input_response_to_dto(response)
    }

    /// Converts this input response DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request id or value is invalid.
    pub fn to_response(&self) -> Result<InputResponse, RuntimeWireError> {
        convert::input_response_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl CapabilityRequestDto {
    /// Converts a domain capability request to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request definition/policy is invalid.
    pub fn from_request(request: &CapabilityRequest) -> Result<Self, RuntimeWireError> {
        convert::capability_request_to_dto(request)
    }

    /// Converts this capability request DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] when the request definition/policy is invalid.
    pub fn to_request(&self) -> Result<CapabilityRequest, RuntimeWireError> {
        convert::capability_request_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}

impl CapabilityResultDto {
    /// Converts a domain capability result to its wire DTO.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on non-finite/encoding failures.
    pub fn from_result(result: &CapabilityResult) -> Result<Self, RuntimeWireError> {
        convert::capability_result_to_dto(result)
    }

    /// Converts this capability result DTO to the domain type with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`RuntimeWireError`] on malformed Base64 or invalid values.
    pub fn to_result(&self) -> Result<CapabilityResult, RuntimeWireError> {
        convert::capability_result_from_dto(self, &RuntimeWireLimits::DEFAULT)
    }
}
