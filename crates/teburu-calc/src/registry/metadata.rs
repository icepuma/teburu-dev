//! Worksheet function categories, evaluation modes and metadata.

use super::{BTreeSet, FunctionOrigin, RegistryError, canonical_function_name, fmt};

/// High-level category of a worksheet function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionCategory {
    /// Logical and conditional functions (`IF`, `AND`, ...).
    Logical,
    /// Information functions (`ISERROR`, `TYPE`, ...).
    Information,
    /// Mathematical and trigonometric functions.
    Math,
    /// Statistical, distribution, and regression functions.
    Statistical,
    /// Text functions.
    Text,
    /// Date and time functions.
    Date,
    /// Lookup and reference functions.
    Lookup,
    /// Dynamic-array and lambda-helper functions.
    Array,
    /// Financial functions.
    Financial,
    /// Engineering functions.
    Engineering,
    /// Database functions.
    Database,
    /// Cube/OLAP functions.
    Cube,
    /// Web and external capability functions.
    Web,
    /// Host/custom/VBA user-defined functions.
    UserDefined,
    /// Any other category.
    Other,
}

impl FunctionCategory {
    /// Returns the stable lowercase identifier for this category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Logical => "logical",
            Self::Information => "information",
            Self::Math => "math",
            Self::Statistical => "statistical",
            Self::Text => "text",
            Self::Date => "date",
            Self::Lookup => "lookup",
            Self::Array => "array",
            Self::Financial => "financial",
            Self::Engineering => "engineering",
            Self::Database => "database",
            Self::Cube => "cube",
            Self::Web => "web",
            Self::UserDefined => "user_defined",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for FunctionCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Volatility classification for recalculation scheduling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Volatility {
    /// Deterministic given arguments and workbook state.
    NonVolatile,
    /// Depends on time, randomness, or environment state and must be
    /// recalculated each calculation pass.
    Volatile,
}

impl Volatility {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NonVolatile => "non_volatile",
            Self::Volatile => "volatile",
        }
    }
}

impl fmt::Display for Volatility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Argument evaluation strategy requested by a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArgMode {
    /// Eagerly evaluate arguments to dereferenced values.
    Value,
    /// Evaluate arguments preserving worksheet references.
    Reference,
    /// Pass unevaluated argument expressions for lazy/short-circuit evaluation.
    Lazy,
}

impl ArgMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Reference => "reference",
            Self::Lazy => "lazy",
        }
    }
}

impl fmt::Display for ArgMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Declared array behavior of a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArrayBehavior {
    /// Operates on scalars only; callers may lift elementwise or return
    /// `#VALUE!`.
    Scalar,
    /// Supports elementwise array lifting/broadcasting.
    ElementwiseLifted,
    /// Accepts arrays/references directly and shapes its own result.
    ArrayAware,
}

impl ArrayBehavior {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::ElementwiseLifted => "elementwise_lifted",
            Self::ArrayAware => "array_aware",
        }
    }
}

impl fmt::Display for ArrayBehavior {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Complete metadata record for a registered worksheet function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMetadata {
    /// Canonical uppercase prefix-stripped name.
    pub canonical_name: String,
    /// Alternative/legacy names resolving to this function.
    pub aliases: Vec<String>,
    /// Minimum number of arguments (including omitted placeholders).
    pub min_args: usize,
    /// Maximum number of arguments, or `None` for variadic functions.
    pub max_args: Option<usize>,
    /// Function category.
    pub category: FunctionCategory,
    /// Volatility classification.
    pub volatility: Volatility,
    /// Argument evaluation strategy.
    pub arg_mode: ArgMode,
    /// Declared array behavior.
    pub array_behavior: ArrayBehavior,
    /// Capability/provider requirement names (empty for pure functions).
    pub capabilities: Vec<String>,
    /// OOXML/future-function prefix chain (for example `_xlfn.`), when any.
    pub prefix: Option<String>,
    /// Function/ABI version metadata string.
    pub version: String,
    /// Origin classification (built-in, host, VBA, custom).
    pub origin: FunctionOrigin,
}

impl FunctionMetadata {
    /// Creates metadata with defaults: no aliases, `Value` arg mode,
    /// `ElementwiseLifted`? No: `Scalar` array behavior, non-volatile, no
    /// capabilities, version `"1.0"`, and [`FunctionOrigin::Builtin`].
    ///
    /// `canonical_name` is normalized through
    /// [`crate::functions::canonical_function_name`] (recognized `_xlfn`/
    /// `_xlws`/`_xlpm` prefixes stripped and uppercased).
    #[must_use]
    pub fn new(
        canonical_name: impl AsRef<str>,
        min_args: usize,
        max_args: Option<usize>,
        category: FunctionCategory,
    ) -> Self {
        let canonical = canonical_function_name(canonical_name.as_ref());
        let prefix = teburu_formula::lookup_function_metadata(&canonical).and_then(|meta| {
            if meta.name.eq_ignore_ascii_case(&canonical) && !meta.future_prefixes.is_empty() {
                Some(
                    meta.future_prefixes
                        .iter()
                        .map(|prefix| prefix.as_str())
                        .collect::<String>(),
                )
            } else {
                None
            }
        });
        Self {
            canonical_name: canonical,
            aliases: Vec::new(),
            min_args,
            max_args,
            category,
            volatility: Volatility::NonVolatile,
            arg_mode: ArgMode::Value,
            array_behavior: ArrayBehavior::Scalar,
            capabilities: Vec::new(),
            prefix,
            version: "1.0".to_owned(),
            origin: FunctionOrigin::Builtin,
        }
    }

    /// Adds aliases to this metadata record.
    #[must_use]
    pub fn with_aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for alias in aliases {
            let canonical_alias = canonical_function_name(alias.as_ref());
            if !self.aliases.contains(&canonical_alias) {
                self.aliases.push(canonical_alias);
            }
        }
        self
    }

    /// Adds one alias to this metadata record.
    #[must_use]
    pub fn with_alias(mut self, alias: impl AsRef<str>) -> Self {
        let canonical_alias = canonical_function_name(alias.as_ref());
        if !self.aliases.contains(&canonical_alias) {
            self.aliases.push(canonical_alias);
        }
        self
    }

    /// Sets the volatility classification.
    #[must_use]
    pub const fn with_volatility(mut self, volatility: Volatility) -> Self {
        self.volatility = volatility;
        self
    }

    /// Sets the argument evaluation mode.
    #[must_use]
    pub const fn with_arg_mode(mut self, arg_mode: ArgMode) -> Self {
        self.arg_mode = arg_mode;
        self
    }

    /// Sets the declared array behavior.
    #[must_use]
    pub const fn with_array_behavior(mut self, array_behavior: ArrayBehavior) -> Self {
        self.array_behavior = array_behavior;
        self
    }

    /// Adds a capability/provider requirement name.
    #[must_use]
    pub fn with_capability(mut self, capability: impl Into<String>) -> Self {
        let capability = capability.into();
        if !self.capabilities.contains(&capability) {
            self.capabilities.push(capability);
        }
        self
    }

    /// Sets the version metadata string.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Sets the OOXML/future prefix chain.
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Sets the function origin classification.
    #[must_use]
    pub const fn with_origin(mut self, origin: FunctionOrigin) -> Self {
        self.origin = origin;
        self
    }

    /// Validates the metadata arity bounds and non-empty canonical name.
    ///
    /// # Errors
    ///
    /// Returns [`RegistryError::InvalidMetadata`] when the canonical name is
    /// empty or `min_args > max_args`.
    pub fn validate(&self) -> Result<(), RegistryError> {
        if self.canonical_name.is_empty() {
            return Err(RegistryError::InvalidMetadata {
                name: self.canonical_name.clone(),
                reason: "canonical name must not be empty",
            });
        }
        if let Some(max_args) = self.max_args
            && self.min_args > max_args
        {
            return Err(RegistryError::InvalidMetadata {
                name: self.canonical_name.clone(),
                reason: "min_args must not exceed max_args",
            });
        }
        let mut seen_aliases = BTreeSet::new();
        for alias in &self.aliases {
            if alias == &self.canonical_name {
                continue;
            }
            if !seen_aliases.insert(alias.as_str()) {
                return Err(RegistryError::InvalidMetadata {
                    name: self.canonical_name.clone(),
                    reason: "duplicate alias within function metadata",
                });
            }
        }
        Ok(())
    }

    /// Returns whether the function accepts variadic trailing arguments.
    #[must_use]
    pub const fn is_variadic(&self) -> bool {
        self.max_args.is_none()
    }

    /// Returns whether a call with `arg_count` arguments satisfies arity.
    #[must_use]
    pub const fn accepts_arity(&self, arg_count: usize) -> bool {
        if arg_count < self.min_args {
            return false;
        }
        match self.max_args {
            Some(max_args) => arg_count <= max_args,
            None => true,
        }
    }
}
