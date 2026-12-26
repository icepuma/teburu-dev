use super::{Value, ValueError, VbaType};

/// Array dimension bounds (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrayDim {
    /// Lower bound.
    pub lower: i32,
    /// Upper bound (may be less than `lower` for an allocated empty array).
    pub upper: i32,
}

impl ArrayDim {
    /// Checked number of elements in this dimension (`Some(0)` when inverted,
    /// `None` if the extent does not fit in `usize`).
    #[must_use]
    pub(crate) fn checked_len(&self) -> Option<usize> {
        if self.upper < self.lower {
            Some(0)
        } else {
            usize::try_from(i64::from(self.upper) - i64::from(self.lower) + 1).ok()
        }
    }

    /// Number of elements in this dimension (0 for an empty range, saturating
    /// to `usize::MAX` if the extent exceeds `usize`).
    #[must_use]
    pub fn len(&self) -> usize {
        self.checked_len().unwrap_or(usize::MAX)
    }

    /// Whether the dimension has no elements.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upper < self.lower
    }
}

/// VBA array value (fixed or dynamic, one or more dimensions).
#[derive(Debug, Clone, PartialEq)]
pub struct VbaArray {
    /// Bounds per dimension; empty means an unallocated dynamic array.
    pub dims: Vec<ArrayDim>,
    /// Row-major flattened elements.
    pub elements: Vec<Value>,
    /// Declared element type (`Variant` for generic arrays).
    pub base_type: VbaType,
}

impl VbaArray {
    /// Creates an unallocated dynamic array.
    #[must_use]
    pub fn unallocated(base_type: VbaType) -> Self {
        Self {
            dims: Vec::new(),
            elements: Vec::new(),
            base_type,
        }
    }

    /// Creates an allocated array from explicit inclusive bounds.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] when a dimension is inverted (`upper < lower`)
    /// or the element product is not representable.
    pub fn new(bounds: Vec<ArrayDim>, base_type: VbaType) -> Result<Self, ValueError> {
        if bounds.is_empty() {
            return Ok(Self::unallocated(base_type));
        }
        let mut total: usize = 1;
        for (index, dim) in bounds.iter().enumerate() {
            if dim.upper < dim.lower {
                return Err(ValueError::subscript(format!(
                    "invalid array bounds for dimension {}: {} To {}",
                    index + 1,
                    dim.lower,
                    dim.upper
                )));
            }
            let length = dim
                .checked_len()
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
            total = total
                .checked_mul(length)
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
        }
        let default = base_type.default_value();
        let elements = vec![default; total];
        Ok(Self {
            dims: bounds,
            elements,
            base_type,
        })
    }

    /// Creates a 0-based array from elements (used by `Array(...)` and
    /// `ParamArray`).
    #[must_use]
    pub fn from_elements(elements: Vec<Value>, base_type: VbaType) -> Self {
        let upper = i32::try_from(elements.len())
            .ok()
            .map_or(i32::MAX, |len| len - 1);
        Self {
            dims: vec![ArrayDim { lower: 0, upper }],
            elements,
            base_type,
        }
    }

    /// Whether this array has allocated bounds.
    #[must_use]
    pub fn is_allocated(&self) -> bool {
        !self.dims.is_empty()
    }

    /// Number of cells currently allocated.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.elements.len()
    }

    /// Rank (number of dimensions); 0 for unallocated dynamic arrays.
    #[must_use]
    pub fn rank(&self) -> usize {
        self.dims.len()
    }

    /// Lower bound for a 1-based dimension index.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for an invalid dimension or unallocated array.
    pub fn lower_bound(&self, dimension: usize) -> Result<i32, ValueError> {
        if dimension == 0 || dimension > self.dims.len() {
            return Err(ValueError::subscript(format!(
                "array dimension {dimension} is out of range"
            )));
        }
        Ok(self.dims[dimension - 1].lower)
    }

    /// Upper bound for a 1-based dimension index.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for an invalid dimension or unallocated array.
    pub fn upper_bound(&self, dimension: usize) -> Result<i32, ValueError> {
        if dimension == 0 || dimension > self.dims.len() {
            return Err(ValueError::subscript(format!(
                "array dimension {dimension} is out of range"
            )));
        }
        Ok(self.dims[dimension - 1].upper)
    }

    /// Computes the flattened offset for 1-based indices.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for rank mismatch or out-of-range subscripts.
    pub fn offset(&self, indices: &[i32]) -> Result<usize, ValueError> {
        if self.dims.is_empty() {
            return Err(ValueError::subscript("array is not allocated"));
        }
        if indices.len() != self.dims.len() {
            return Err(ValueError::subscript(format!(
                "expected {} subscripts, found {}",
                self.dims.len(),
                indices.len()
            )));
        }
        let mut offset = 0usize;
        for (index, dim) in indices.iter().zip(&self.dims) {
            if *index < dim.lower || *index > dim.upper {
                return Err(ValueError::subscript(format!(
                    "subscript {index} is out of range {}..={}",
                    dim.lower, dim.upper
                )));
            }
            let extent = usize::try_from(i64::from(dim.upper) - i64::from(dim.lower) + 1)
                .map_err(|_| ValueError::subscript("array extent overflow"))?;
            let relative = usize::try_from(i64::from(*index) - i64::from(dim.lower))
                .map_err(|_| ValueError::subscript("array offset overflow"))?;
            offset = offset
                .checked_mul(extent)
                .and_then(|value| value.checked_add(relative))
                .ok_or_else(|| ValueError::subscript("array offset overflow"))?;
        }
        Ok(offset)
    }

    /// Reads an element by 1-based-like indices.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices.
    pub fn get(&self, indices: &[i32]) -> Result<Value, ValueError> {
        let offset = self.offset(indices)?;
        self.elements
            .get(offset)
            .cloned()
            .ok_or_else(|| ValueError::subscript("array element out of range"))
    }

    /// Writes an element by indices without type coercion.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices.
    pub fn set_raw(&mut self, indices: &[i32], value: Value) -> Result<(), ValueError> {
        let offset = self.offset(indices)?;
        let slot = self
            .elements
            .get_mut(offset)
            .ok_or_else(|| ValueError::subscript("array element out of range"))?;
        *slot = value;
        Ok(())
    }

    /// Writes an element applying the array's declared element type coercion.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] for invalid indices or failed coercion.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned Value for ergonomic callers"
    )]
    pub fn set(&mut self, indices: &[i32], value: Value) -> Result<(), ValueError> {
        let converted = value.coerce_to(&self.base_type)?;
        self.set_raw(indices, converted)
    }

    /// Resizes a dynamic array using `ReDim`/`ReDim Preserve` rules.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] if the array is fixed (`fixed == true`), ranks
    /// differ, non-last dimensions change under `Preserve`, or bounds are
    /// invalid.
    pub fn redim(
        &mut self,
        new_bounds: Vec<ArrayDim>,
        preserve: bool,
        fixed: bool,
    ) -> Result<(), ValueError> {
        if fixed {
            return Err(ValueError::new(
                10,
                "This array is fixed or temporarily locked",
            ));
        }
        if new_bounds.is_empty() {
            return Err(ValueError::subscript(
                "ReDim requires at least one dimension",
            ));
        }
        for (index, dim) in new_bounds.iter().enumerate() {
            if dim.upper < dim.lower {
                return Err(ValueError::subscript(format!(
                    "invalid ReDim bounds in dimension {}: {} To {}",
                    index + 1,
                    dim.lower,
                    dim.upper
                )));
            }
        }
        if preserve && self.is_allocated() {
            if self.dims.len() != new_bounds.len() {
                return Err(ValueError::subscript(
                    "ReDim Preserve cannot change the number of dimensions",
                ));
            }
            for (index, (old, new)) in self.dims.iter().zip(&new_bounds).enumerate() {
                if index + 1 != new_bounds.len() && old.len() != new.len() {
                    return Err(ValueError::subscript(
                        "ReDim Preserve can only resize the last dimension",
                    ));
                }
                if index + 1 != new_bounds.len()
                    && (old.lower != new.lower || old.upper != new.upper)
                {
                    return Err(ValueError::subscript(
                        "ReDim Preserve cannot change non-last dimensions",
                    ));
                }
            }
            let new_array = Self::new(new_bounds.clone(), self.base_type.clone())?;
            let old_last = self.dims.last().copied().unwrap_or(ArrayDim {
                lower: 0,
                upper: -1,
            });
            let new_last = new_bounds.last().copied().unwrap_or(old_last);
            let prefix_count = self.dims[..self.dims.len() - 1]
                .iter()
                .try_fold(1usize, |acc, dim| {
                    dim.checked_len().and_then(|len| acc.checked_mul(len))
                })
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
            let old_last_len = old_last
                .checked_len()
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
            let new_last_len = new_last
                .checked_len()
                .ok_or_else(|| ValueError::subscript("array size overflow"))?;
            let mut merged = new_array;
            for prefix in 0..prefix_count {
                for new_index in 0..new_last_len {
                    let new_global = new_last.lower + new_index as i32;
                    if new_global >= old_last.lower && new_global <= old_last.upper {
                        let old_index = (new_global - old_last.lower) as usize;
                        let old_offset = prefix * old_last_len + old_index;
                        let new_offset = prefix * new_last_len + new_index;
                        if let Some(value) = self.elements.get(old_offset) {
                            merged.elements[new_offset] = value.clone();
                        }
                    }
                }
            }
            *self = merged;
        } else {
            let replacement = Self::new(new_bounds, self.base_type.clone())?;
            *self = replacement;
        }
        Ok(())
    }

    /// Resets the array to its default state (`Erase`).
    pub fn erase(&mut self, fixed: bool) {
        if fixed && self.is_allocated() {
            let default = self.base_type.default_value();
            for element in &mut self.elements {
                *element = default.clone();
            }
        } else if fixed {
            // Fixed array that was never initialized: leave as unallocated.
        } else {
            self.dims.clear();
            self.elements.clear();
        }
    }
}
