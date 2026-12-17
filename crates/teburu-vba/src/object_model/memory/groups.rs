//! Group membership is independent of the live metadata of each shape.
use super::{HostError, MemorySheet, MemoryWorkbook, ShapeInfo, validate_shape};
use std::collections::BTreeSet;

impl MemorySheet {
    pub(super) fn grouped_names(&self) -> BTreeSet<&str> {
        self.groups.values().flatten().map(String::as_str).collect()
    }
    pub(super) fn remove_drawing(&mut self, index: usize) -> Result<(), HostError> {
        if self
            .grouped_names()
            .contains(self.shapes[index].name.as_str())
        {
            return Err(HostError::InvalidArgument(
                "Ungroup before deleting a child".into(),
            ));
        }
        let mut pending = vec![self.shapes[index].name.clone()];
        let mut deleted = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if let Some(children) = self.groups.remove(&name) {
                pending.extend(children);
            }
            deleted.insert(name);
        }
        self.shapes.retain(|s| !deleted.contains(&s.name));
        Ok(())
    }
}

impl MemoryWorkbook {
    pub(super) fn join_shapes(
        &mut self,
        sheet: &str,
        names: &[String],
    ) -> Result<String, HostError> {
        let ws = self.memory_sheet_mut(sheet)?;
        let wanted: BTreeSet<_> = names.iter().map(|name| name.to_ascii_lowercase()).collect();
        if wanted.len() < 2 || wanted.len() != names.len() {
            return Err(HostError::InvalidArgument(
                "Select at least two distinct shapes".into(),
            ));
        }
        let mut group = ShapeInfo::new(String::new(), 6);
        group.left = f64::INFINITY;
        group.top = f64::INFINITY;
        let mut right = f64::NEG_INFINITY;
        let mut bottom = f64::NEG_INFINITY;
        let mut children = Vec::new();
        let grouped = ws.grouped_names();
        for shape in &ws.shapes {
            if !wanted.contains(&shape.name.to_ascii_lowercase())
                || grouped.contains(shape.name.as_str())
            {
                continue;
            }
            group.left = group.left.min(shape.left);
            group.top = group.top.min(shape.top);
            right = right.max(shape.left + shape.width);
            bottom = bottom.max(shape.top + shape.height);
            group.z_order_position = group.z_order_position.max(shape.z_order_position);
            children.push(shape.name.clone());
        }
        if children.len() != names.len() {
            return Err(HostError::InvalidArgument("Invalid group member".into()));
        }
        group.width = right - group.left;
        group.height = bottom - group.top;
        let mut n = ws.groups.len() + 1;
        while ws
            .all_shapes()
            .any(|s| s.name.eq_ignore_ascii_case(&format!("Group {n}")))
        {
            n += 1;
        }
        group.name = format!("Group {n}");
        validate_shape(&group).map_err(HostError::InvalidArgument)?;
        let name = group.name.clone();
        ws.groups.insert(name.clone(), children);
        ws.shapes.push(group);
        self.revision += 1;
        self.record_effect("shape.group", format!("{sheet}!{name}"), names.join(","));
        Ok(name)
    }

    pub(super) fn members(
        &mut self,
        sheet: &str,
        name: &str,
        ungroup: bool,
    ) -> Result<Vec<String>, HostError> {
        let ws = self.memory_sheet_mut(sheet)?;
        let children = ws
            .groups
            .get(name)
            .cloned()
            .ok_or_else(|| HostError::InvalidArgument("Not a shape group".into()))?;
        if ungroup {
            if ws.grouped_names().contains(name) {
                return Err(HostError::InvalidArgument(
                    "Ungroup the parent first".into(),
                ));
            }
            ws.groups.remove(name);
            ws.shapes.retain(|s| s.name != name);
            self.revision += 1;
            self.record_effect(
                "shape.ungroup",
                format!("{sheet}!{name}"),
                children.join(","),
            );
        }
        Ok(children)
    }
}
