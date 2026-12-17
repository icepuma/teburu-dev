//! Element axes use preorder intervals. Apply predicates in axis order before
//! the caller combines and sorts the results into document order.
use super::{EvalError, ExcelError, FunctionResult, MAX_XML_BYTES, StepName, XmlNode};

#[derive(Debug, Clone, Copy)]
pub(in super::super) enum Axis {
    Child,
    Parent,
    SelfNode,
    Ancestor(bool),
    Descendant(bool),
    Following(bool),
    Preceding(bool),
}

pub(super) fn parse(raw: &str) -> Result<(Axis, StepName, String), ExcelError> {
    let (axis, name) = match raw {
        "." => ("self", "*"),
        ".." => ("parent", "*"),
        _ if raw.starts_with('@') => ("attribute", &raw[1..]),
        _ => raw.split_once("::").unwrap_or(("child", raw)),
    };
    if name.is_empty() || name.contains("::") {
        return Err(ExcelError::Value);
    }
    let kind = match (axis, name) {
        ("attribute", _) => StepName::Attribute,
        ("namespace", _) if !name.contains(':') => StepName::Namespace,
        ("child", "text()") => StepName::Text,
        (_, "*") => StepName::Wildcard,
        _ if !name.contains(['(', ')']) => StepName::Element,
        _ => return Err(ExcelError::Value),
    };
    let axis = match axis {
        "attribute" | "namespace" | "child" => Axis::Child,
        "self" => Axis::SelfNode,
        "parent" => Axis::Parent,
        "ancestor" | "ancestor-or-self" => Axis::Ancestor(axis.ends_with("self")),
        "descendant" | "descendant-or-self" => Axis::Descendant(axis.ends_with("self")),
        "following" | "following-sibling" => Axis::Following(axis.ends_with("sibling")),
        "preceding" | "preceding-sibling" => Axis::Preceding(axis.ends_with("sibling")),
        _ => return Err(ExcelError::Value),
    };
    Ok((axis, kind, name.into()))
}

impl Axis {
    pub(super) fn collect<'a>(
        self,
        tree: &[&'a XmlNode],
        node: &'a XmlNode,
        out: &mut Vec<&'a XmlNode>,
        budget: &mut usize,
    ) -> FunctionResult<()> {
        let mut charge = |n| {
            *budget = budget
                .checked_sub(n)
                .ok_or(EvalError::ResourceLimitExceeded {
                    resource: "xpath_axis_work",
                    limit: MAX_XML_BYTES as u64,
                })?;
            Ok::<_, EvalError>(())
        };
        match self {
            Self::Child => out.extend(&node.children),
            Self::SelfNode => out.push(node),
            Self::Descendant(include) => {
                let start = node.id + usize::from(!include);
                charge(node.last + 1 - start)?;
                out.extend_from_slice(&tree[start..node.last + 1]);
            }
            Self::Following(false) => {
                charge(tree.len() - node.last - 1)?;
                out.extend_from_slice(&tree[node.last + 1..]);
            }
            Self::Preceding(false) => {
                charge(node.id)?;
                out.extend(
                    tree[..node.id]
                        .iter()
                        .rev()
                        .copied()
                        .filter(|n| n.last < node.id),
                );
            }
            _ => {
                if matches!(self, Self::Ancestor(true)) {
                    out.push(node);
                }
                for &parent in tree[..node.id].iter().rev() {
                    charge(1)?;
                    if parent.last < node.id {
                        continue;
                    }
                    match self {
                        Self::Ancestor(_) => {
                            out.push(parent);
                            continue;
                        }
                        Self::Parent => out.push(parent),
                        Self::Following(true) | Self::Preceding(true) => {
                            charge(parent.children.len())?;
                            if matches!(self, Self::Following(true)) {
                                out.extend(parent.children.iter().filter(|n| n.id > node.id));
                            } else {
                                out.extend(parent.children.iter().rev().filter(|n| n.id < node.id));
                            }
                        }
                        _ => {}
                    }
                    break;
                }
            }
        }
        out.retain(|n| n.id != 0);
        Ok(())
    }
}
