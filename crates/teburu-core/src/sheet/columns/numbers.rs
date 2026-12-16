//! Lossless numeric storage for one column in a 256-row band.
//! Only the builder holds uncompressed scratch values. Reads use bitmap rank
//! as a direct index, including after a value moves to the sparse edit store.

#[derive(Clone, Debug)]
pub(super) enum Numbers {
    Raw(Vec<f64>),
    Constant(f64),
    Integers(Vec<i32>),
    Offset8(i32, Vec<u8>),
    Offset16(i32, Vec<u16>),
    Dictionary { values: Box<[f64]>, ids: Vec<u8> },
}

impl Default for Numbers {
    fn default() -> Self {
        Self::Raw(Vec::new())
    }
}

impl Numbers {
    pub(super) fn encode(mut values: Vec<f64>) -> Self {
        let Some(&first) = values.first() else {
            return Self::default();
        };
        if values.iter().all(|v| v.to_bits() == first.to_bits()) {
            return Self::Constant(first);
        }

        let n = values.len();
        if let Some((base, span)) = integer_range(&values) {
            // An 8-bit offset already costs one byte per cell. A dictionary
            // would also need a table of distinct values.
            if u8::try_from(span).is_ok() {
                return Self::Offset8(
                    base,
                    values.iter().map(|&v| (v as i32 - base) as u8).collect(),
                );
            }
            if u16::try_from(span).is_ok() {
                return dictionary(&values, n * size_of::<u16>()).unwrap_or_else(|| {
                    Self::Offset16(
                        base,
                        values.iter().map(|&v| (v as i32 - base) as u16).collect(),
                    )
                });
            }
            return dictionary(&values, n * size_of::<i32>())
                .unwrap_or_else(|| Self::Integers(values.iter().map(|&v| v as i32).collect()));
        }
        dictionary(&values, n * size_of::<f64>()).unwrap_or_else(|| {
            values.shrink_to_fit();
            Self::Raw(values)
        })
    }

    pub(super) fn get(&self, index: usize) -> f64 {
        match self {
            Self::Raw(values) => values[index],
            Self::Constant(value) => *value,
            Self::Integers(values) => f64::from(values[index]),
            Self::Offset8(base, offsets) => f64::from(*base + i32::from(offsets[index])),
            Self::Offset16(base, offsets) => f64::from(*base + i32::from(offsets[index])),
            Self::Dictionary { values, ids } => values[ids[index] as usize],
        }
    }

    pub(super) fn remove(&mut self, index: usize) -> f64 {
        let value = self.get(index);
        match self {
            Self::Raw(values) => {
                values.remove(index);
            }
            Self::Constant(_) => {}
            Self::Integers(values) => {
                values.remove(index);
            }
            Self::Offset8(_, ids) | Self::Dictionary { ids, .. } => {
                ids.remove(index);
            }
            Self::Offset16(_, offsets) => {
                offsets.remove(index);
            }
        }
        value
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Raw(values) => values.capacity() * size_of::<f64>(),
            Self::Constant(_) => 0,
            Self::Integers(values) => values.capacity() * size_of::<i32>(),
            Self::Offset8(_, offsets) => offsets.capacity(),
            Self::Offset16(_, offsets) => offsets.capacity() * size_of::<u16>(),
            Self::Dictionary { values, ids } => size_of_val(values.as_ref()) + ids.capacity(),
        }
    }
}

fn integer_range(values: &[f64]) -> Option<(i32, u32)> {
    let mut min = i32::MAX;
    let mut max = i32::MIN;
    for &v in values {
        let int = v as i32;
        // A numeric comparison would incorrectly accept negative zero.
        if f64::from(int).to_bits() != v.to_bits() {
            return None;
        }
        min = min.min(int);
        max = max.max(int);
    }
    Some((min, max.abs_diff(min)))
}

// Abandon the table as soon as it cannot beat the alternative. At most
// 256 input values are examined. First occurrence determines each id.
fn dictionary(input: &[f64], budget: usize) -> Option<Numbers> {
    // A band has at most 256 rows. The table stays below half full:
    // even against raw f64, 224 distinct values would exhaust the budget.
    const SLOTS: usize = 512;
    const EMPTY: u8 = u8::MAX;
    let mut slots = [EMPTY; SLOTS];
    let mut values = Vec::<f64>::new();
    let mut ids = Vec::with_capacity(input.len());
    for &v in input {
        let bits = v.to_bits();
        // Mix high and low bits so that whole numbers also spread across slots.
        let hash = (bits ^ (bits >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut slot = (hash >> (64 - SLOTS.ilog2())) as usize;
        while slots[slot] != EMPTY && values[slots[slot] as usize].to_bits() != bits {
            slot = (slot + 1) % SLOTS;
        }
        if slots[slot] == EMPTY {
            if (values.len() + 1) * size_of::<f64>() + input.len() >= budget {
                return None;
            }
            slots[slot] = u8::try_from(values.len()).ok()?;
            values.push(v);
        }
        ids.push(slots[slot]);
    }
    Some(Numbers::Dictionary {
        values: values.into_boxed_slice(),
        ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(mut input: Vec<f64>) -> Numbers {
        let block = Numbers::encode(input.clone());
        assert!(block.bytes() <= input.len() * size_of::<f64>());
        let mut edited = block.clone();
        while !input.is_empty() {
            for (i, value) in input.iter().enumerate() {
                assert_eq!(edited.get(i).to_bits(), value.to_bits());
            }
            let i = input.len() / 2;
            assert_eq!(edited.remove(i).to_bits(), input.remove(i).to_bits());
        }
        block
    }

    #[test]
    fn exact_integer_boundaries_and_full_width_span() {
        let min = f64::from(i32::MIN);
        let max = f64::from(i32::MAX);
        assert!(matches!(check(vec![min + 255., min]), Numbers::Offset8(..)));
        assert!(matches!(
            check(vec![max, max - 256.]),
            Numbers::Offset16(..)
        ));
        assert!(matches!(
            check(vec![min, min + 65535.]),
            Numbers::Offset16(..)
        ));
        assert!(matches!(
            check(vec![max - 65536., max]),
            Numbers::Integers(_)
        ));
        assert!(matches!(check(vec![min, 0., max]), Numbers::Integers(_)));
        assert!(matches!(check(vec![min - 1., max + 1.]), Numbers::Raw(_)));
    }

    #[test]
    fn dictionary_stops_at_break_even_and_resolves_collisions() {
        // Equal high and low halves put every one of these finite values
        // in the same initial hash slot. Identity must still use all bits.
        let input = |distinct: u64| {
            (0..256)
                .map(|n| {
                    let v = n % distinct;
                    f64::from_bits((v << 32) | v)
                })
                .collect::<Vec<_>>()
        };
        assert!(matches!(check(input(223)), Numbers::Dictionary { .. }));
        assert!(matches!(check(input(224)), Numbers::Raw(_)));
    }

    #[test]
    fn repeated_bits_and_fractional_values_are_lossless() {
        assert!(matches!(check(vec![-0.; 256]), Numbers::Constant(_)));
        assert!(matches!(
            check(vec![0., -0., f64::MAX, f64::from_bits(1)]),
            Numbers::Raw(_)
        ));
        let mixed = [0., -0., f64::from_bits(1), -f64::MAX, 0.1].repeat(50);
        assert!(matches!(check(mixed), Numbers::Dictionary { .. }));
        assert!(matches!(
            check([0., 65536.].repeat(128)),
            Numbers::Dictionary { .. }
        ));
        assert!(matches!(
            check((0..256).map(|i| f64::from(i) + 0.25).collect()),
            Numbers::Raw(_)
        ));
    }
}
