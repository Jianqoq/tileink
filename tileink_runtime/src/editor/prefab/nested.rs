//! Embedded children retain their authored overrides as a baseline. Expand
//! nested files on the worker, before resolving scene slots or mutating ECS.
use super::*;

pub(in crate::editor) fn validate_links(links: &[Link], nodes: &[Node]) -> Result<()> {
    let ids: HashSet<_> = nodes.iter().map(|n| n.id).collect();
    let mut owner = HashMap::new();
    // Children precede containers. A second claim must include the complete
    // previous instance. Equal sets and crossing subsets are ambiguous.
    for (i, l) in links.iter().enumerate() {
        ensure!(
            !l.base.is_empty()
                && l.base.len() == l.keys.len()
                && l.keys.iter().collect::<HashSet<_>>().len() == l.keys.len(),
            "invalid prefab instance"
        );
        let mut overlaps: HashMap<usize, usize> = HashMap::new();
        for n in &l.base {
            ensure!(ids.contains(&n.id), "missing prefab node");
            if let Some(old) = owner.insert(n.id, i) {
                *overlaps.entry(old).or_default() += 1;
            }
        }
        for (j, count) in overlaps {
            ensure!(
                count == links[j].base.len() && count < l.base.len(),
                "overlapping prefab instances"
            );
        }
    }
    Ok(())
}

pub(super) fn children(links: &[Link], ids: &HashSet<u32>, dir: &Path) -> Result<Vec<Link>> {
    let mut result = Vec::new();
    let mut covered = HashSet::new();
    for link in links.iter().rev() {
        if !link.base.iter().any(|n| ids.contains(&n.id)) {
            continue;
        }
        ensure!(
            link.base.len() < ids.len() && link.base.iter().all(|n| ids.contains(&n.id)),
            "select a parent containing the complete prefab"
        );
        if !covered.contains(&link.base[0].id) {
            covered.extend(link.base.iter().map(|n| n.id));
            let mut nested = link.clone();
            nested.file =
                pathdiff::diff_paths(&link.file, dir).unwrap_or_else(|| link.file.clone());
            result.push(nested);
        }
    }
    result.reverse();
    Ok(result)
}

pub(super) fn expanded(
    file: PathBuf,
    mut template: Template,
    stack: &mut Vec<PathBuf>,
    budget: &mut usize,
) -> Result<PreparedPrefab> {
    ensure!(
        stack.len() < 32 && !stack.contains(&file),
        "circular or excessively deep prefab"
    );
    *budget = budget
        .checked_sub(template.nodes.len())
        .context("expanded prefab is too large")?;
    stack.push(file.clone());
    let dir = file.parent().context("missing directory")?;
    let slots: HashMap<_, _> = template
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();
    let mut nested = Vec::new();
    validate_links(&template.nested, &template.nodes)?;
    for mut link in std::mem::take(&mut template.nested) {
        let path = dir.join(&link.file).canonicalize()?;
        let data = Template::read(&path)?;
        link.file.clone_from(&path);
        let child = expanded(path, data, stack, budget)?.template;
        ensure!(
            link.keys
                .iter()
                .copied()
                .eq(child.nodes.iter().map(|n| n.id)),
            "nested prefab structure changed"
        );
        let mapping: HashMap<_, _> = link
            .keys
            .iter()
            .copied()
            .zip(link.base.iter().map(|n| n.id))
            .collect();
        for mut inner in child.nested {
            for node in &mut inner.base {
                node.id = *mapping.get(&node.id).context("missing nested node")?;
            }
            nested.push(inner);
        }
        for (base, fresh) in link.base.iter_mut().zip(child.nodes) {
            let local = &mut template.nodes[slots[&base.id]];
            // Parent coordinates and resource indices belong to the parent
            // template. Never copy a source slot from another document.
            let next = Node {
                id: base.id,
                parent: local.parent,
                placement: local.placement,
                source: local.source,
                material: local.material,
                ..fresh
            };
            merge_node(base, local, &next)?;
            *base = next;
        }
        nested.push(link);
    }
    template.nested = nested;
    stack.pop();
    PreparedPrefab::resolve(file, template)
}

pub(super) fn merge_node(prior: &Node, local: &mut Node, next: &Node) -> Result<()> {
    let mut updated = serde_json::to_value(next)?;
    merge(
        &serde_json::to_value(prior)?,
        &serde_json::to_value(&*local)?,
        &mut updated,
    );
    // Unit quaternions cannot be merged axis by axis.
    if local.rotation != prior.rotation {
        updated["rotation"] = serde_json::to_value(local.rotation)?;
    }
    *local = serde_json::from_value(updated)?;
    Ok(())
}
pub(super) fn bind(mut children: Vec<Link>, keys: &[u32], base: &[Node]) -> Result<Vec<Link>> {
    let nodes: HashMap<_, _> = keys.iter().copied().zip(base).collect();
    for l in &mut children {
        for n in &mut l.base {
            let src = nodes.get(&n.id).context("missing template node")?;
            n.id = src.id;
            n.parent = src.parent;
            n.placement = src.placement;
            n.source = src.source;
            n.material = src.material;
        }
    }
    Ok(children)
}
