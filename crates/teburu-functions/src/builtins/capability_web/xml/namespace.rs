//! Terminal namespace axis. Visit declarations in scope without copying
//! inherited namespace maps into every element in the tree.
use super::{
    BTreeMap, EvalError, FunctionResult, MAX_XML_BYTES, MAX_XML_NODES, XML_NS, XPathStep, XmlNode,
};

pub(super) fn select<'a>(
    tree: &[&'a XmlNode],
    parents: &[&XmlNode],
    step: &XPathStep,
    result: &mut BTreeMap<(usize, usize), &'a str>,
) -> FunctionResult<()> {
    // Mark selected contexts once, including overlapping descendant intervals.
    let mut selected = vec![false; tree.len()];
    let mut visited = 0;
    for node in parents {
        let end = if step.descendant { node.last } else { node.id };
        if end >= visited {
            selected[node.id.max(visited)..=end].fill(true);
            visited = end + 1;
        }
    }
    let mut scope = BTreeMap::from([("xml", XML_NS)]);
    let mut stack = Vec::new();
    let mut budget = MAX_XML_BYTES;
    let exceeded = || EvalError::ResourceLimitExceeded {
        resource: "xpath_namespace_work",
        limit: MAX_XML_BYTES as u64,
    };
    for node in tree.iter().skip(1) {
        while let Some(&(last, key, prev)) = stack.last() {
            if last >= node.id {
                break;
            }
            stack.pop();
            if let Some(value) = prev {
                scope.insert(key, value);
            } else {
                scope.remove(key);
            }
        }
        for (prefix, uri) in &node.declarations {
            let key = prefix.as_str();
            let prev = if uri.is_empty() {
                scope.remove(key)
            } else {
                scope.insert(key, uri.as_str())
            };
            stack.push((node.last, key, prev));
        }
        if !selected[node.id] {
            continue;
        }
        let mut candidates = Vec::new();
        for (index, (&name, &uri)) in scope.iter().enumerate() {
            budget = budget.checked_sub(1).ok_or_else(exceeded)?;
            if step.name != "*" && step.name != name {
                continue;
            }
            budget = budget
                .checked_sub(name.len() + uri.len())
                .ok_or_else(exceeded)?;
            candidates.push((
                index,
                uri,
                XmlNode {
                    name: name.to_owned(),
                    text: uri.to_owned(),
                    ..Default::default()
                },
            ));
        }
        for predicate in &step.predicates {
            let last = candidates.len();
            let mut pos = 0;
            candidates.retain(|(_, _, candidate)| {
                pos += 1;
                predicate.matches(candidate, pos, last)
            });
        }
        for (index, uri, _) in candidates {
            if result.len() >= MAX_XML_NODES && !result.contains_key(&(node.offset, index + 1)) {
                return Err(EvalError::ResourceLimitExceeded {
                    resource: "xpath_namespace_results",
                    limit: MAX_XML_NODES as u64,
                }
                .into());
            }
            // Namespace nodes precede attributes in document order.
            result.insert((node.offset, index + 1), uri);
        }
    }
    Ok(())
}
