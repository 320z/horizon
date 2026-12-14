use super::{Entry, TagLayers};
use std::{borrow::Cow, collections::HashMap};

impl TagLayers {
    /// `TagLoader.build`: resolve one registry's layered tags once, in
    /// dependency order (`DependencySorter.orderByDependencies`, which uses
    /// `isCyclic` to avoid cycle-closing edges). `TagLoader.tryBuildTag`
    /// fails a tag when one of its entries is missing and required
    /// (`TagEntry.build` returns `!required`): a `#tag` that isn't defined or
    /// failed itself, or an element `known` doesn't have
    /// (`ElementLookup.fromFrozenRegistry`). `TagLoader.build` publishes only
    /// the tags that built, so a failed tag is omitted here, as the registry
    /// binds it after the reload; a tag that built empty stays, with no
    /// members. A missing optional entry adds nothing, and a removal never
    /// fails its tag.
    ///
    /// The sorter adds required edges first, then optional ones, each only
    /// when it would not close a cycle (`addDependencyIfNotCyclic`: the
    /// edge is dropped exactly when its target already reaches its source
    /// through retained edges), and builds in postorder over the retained
    /// edges, so a required `#tag` whose target was not published before
    /// it fails its tag, while an optional (or removal) reference to a
    /// not-yet-built tag just adds/removes nothing. A cycle through
    /// optional or removal references therefore publishes its tags along
    /// the retained chain (in a three-tag optional ring the last-built
    /// tag expands a fully built successor and holds every element),
    /// while edges the sorter dropped expand nothing; only a cycle
    /// through required references fails every tag on it, whose required
    /// dependents then fail in turn.
    ///
    /// Graph traversal is O(V + E), plus the reachability check for each
    /// in-component edge when a multi-tag component's retained edges are
    /// selected, plus the work of applying members in entry order for
    /// successfully built tags.
    pub fn resolve_all(
        raw: HashMap<String, Self>,
        known: impl Fn(&str) -> bool,
    ) -> HashMap<String, Vec<String>> {
        let (names, layers): (Vec<_>, Vec<_>) = raw.into_iter().unzip();
        let index: HashMap<_, _> = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.as_str(), i))
            .collect();
        let dependencies: Vec<Vec<_>> = layers
            .iter()
            .map(|layer| {
                layer
                    .tags()
                    .filter_map(|name| index.get(name).copied())
                    .collect()
            })
            .collect();
        // Required references that add members: the edges a cycle through
        // which fails its tags. Optional references and removals are in
        // `dependencies` for ordering but never fail their tag.
        let required_dependencies: Vec<Vec<_>> = layers
            .iter()
            .map(|layer| {
                layer
                    .0
                    .iter()
                    .filter(|entry| entry.required && !entry.remove)
                    .filter_map(|entry| entry.id.strip_prefix('#'))
                    .filter_map(|name| index.get(name).copied())
                    .collect()
            })
            .collect();
        let mut resolved = vec![Vec::<String>::new(); names.len()];
        let mut failed = vec![false; names.len()];
        let mut built = vec![false; names.len()];

        // Components come out of Kosaraju's second pass in dependents-first order.
        let all_components = components(&dependencies);
        // Tags on a required cycle, computed only when a multi-tag component
        // needs them decided (a required cycle is inside one by construction).
        let mut required_cycle = vec![false; names.len()];
        if all_components.iter().any(|tags| tags.len() > 1) {
            for tags in components(&required_dependencies) {
                if tags.len() > 1 {
                    for tag in tags {
                        required_cycle[tag] = true;
                    }
                }
            }
            for (tag, required) in required_dependencies.iter().enumerate() {
                if required.contains(&tag) {
                    required_cycle[tag] = true;
                }
            }
        }
        let mut ordered_seen = vec![false; names.len()];
        let mut component_mark = vec![false; names.len()];
        // Retained edges per tag, filled only inside a multi-tag component
        // and cleared again before the next one.
        let mut retained: Vec<Vec<usize>> = vec![Vec::new(); names.len()];
        let mut reach_seen = vec![false; names.len()];
        for tags in all_components.into_iter().rev() {
            let order: Vec<usize> = match tags.as_slice() {
                &[tag] => vec![tag],
                _ => {
                    // A cycle through required references fails its tags; the
                    // rest build in the sorter's retained-edge postorder,
                    // expanding a reference to a tag built later in the
                    // component as nothing, as `TagEntry.build` does for an
                    // unpublished tag.
                    let mut buildable = Vec::new();
                    for &tag in &tags {
                        if required_cycle[tag] {
                            failed[tag] = true;
                        } else {
                            buildable.push(tag);
                        }
                    }
                    if buildable.len() <= 1 {
                        buildable
                    } else {
                        for &tag in &tags {
                            component_mark[tag] = true;
                        }
                        // `DependencySorter.orderByDependencies` adds edges
                        // required first, then optional, each only when the
                        // target does not already reach the source through
                        // retained edges (`addDependencyIfNotCyclic` over
                        // `isCyclic`), over every tag in the component --
                        // required-cycle tags included, as in vanilla; they
                        // are skipped when their turn to build comes. Removals
                        // have no vanilla sorter pass; they are added last,
                        // optional-like, as before. Ingestion order is
                        // `names` order (the index).
                        let mut ingestion = tags.clone();
                        ingestion.sort_unstable();
                        for pass in 0..3 {
                            for &tag in &ingestion {
                                for entry in &layers[tag].0 {
                                    let category = if entry.remove {
                                        2
                                    } else if entry.required {
                                        0
                                    } else {
                                        1
                                    };
                                    let Some(name) = entry.id.strip_prefix('#') else {
                                        continue;
                                    };
                                    let Some(&child) = index.get(name) else {
                                        continue;
                                    };
                                    if category != pass || !component_mark[child] {
                                        continue;
                                    }
                                    if !reaches(&retained, child, tag, &mut reach_seen) {
                                        retained[tag].push(child);
                                    }
                                }
                            }
                        }
                        let order = postorder(ingestion.iter().copied(), &retained, |tag| {
                            component_mark[tag] && !std::mem::replace(&mut ordered_seen[tag], true)
                        });
                        for &tag in &tags {
                            component_mark[tag] = false;
                            ordered_seen[tag] = false;
                            retained[tag].clear();
                        }
                        order
                    }
                }
            };
            for tag in order {
                // Tags on a required cycle were failed above; the retained
                // postorder still walks through them, as vanilla's does.
                if failed[tag] {
                    continue;
                }
                let missing: Vec<&str> = layers[tag]
                    .0
                    .iter()
                    .filter(|entry| entry.required && !entry.remove)
                    .map(|Entry { id, .. }| id.as_str())
                    .filter(|id| match id.strip_prefix('#') {
                        Some(name) => index
                            .get(name)
                            .is_none_or(|&child| child == tag || !built[child]),
                        None => !known(id),
                    })
                    .collect();
                if !missing.is_empty() {
                    log::error!(
                        "Couldn't load tag {} as it is missing following references: {}",
                        names[tag],
                        missing.join(", ")
                    );
                    failed[tag] = true;
                    continue;
                }
                resolved[tag] = layers[tag].build_ordered(
                    |name| {
                        let members = index
                            .get(name)
                            .map_or(&[][..], |&id| resolved[id].as_slice());
                        members.iter().map(|id| Cow::Borrowed(id.as_str()))
                    },
                    &known,
                );
                built[tag] = true;
            }
        }

        names
            .into_iter()
            .zip(resolved)
            .zip(failed)
            .filter_map(|((name, members), failed)| (!failed).then_some((name, members)))
            .collect()
    }
}

/// `DependencySorter.isCyclic`: whether `target` reaches `from` in at
/// least one retained step. `seen` is scratch, restored before returning.
fn reaches(retained: &[Vec<usize>], from: usize, target: usize, seen: &mut [bool]) -> bool {
    let mut pending: Vec<usize> = retained[from].clone();
    let mut visited = Vec::new();
    while let Some(tag) = pending.pop() {
        #[cfg(test)]
        super::work_budget::check_step();
        if seen[tag] {
            continue;
        }
        seen[tag] = true;
        visited.push(tag);
        if tag == target {
            for tag in visited {
                seen[tag] = false;
            }
            return true;
        }
        pending.extend(retained[tag].iter().copied());
    }
    for tag in visited {
        seen[tag] = false;
    }
    false
}

fn components(dependencies: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut dependents = vec![Vec::new(); dependencies.len()];
    for (tag, children) in dependencies.iter().enumerate() {
        for &child in children {
            dependents[child].push(tag);
        }
    }

    let mut seen = vec![false; dependencies.len()];
    let order = postorder(0..dependencies.len(), dependencies, |tag| {
        !std::mem::replace(&mut seen[tag], true)
    });
    seen.fill(false);
    let mut components = Vec::new();
    for root in order.into_iter().rev() {
        if !seen[root] {
            components.push(postorder([root], &dependents, |tag| {
                !std::mem::replace(&mut seen[tag], true)
            }));
        }
    }
    components
}

fn postorder(
    roots: impl IntoIterator<Item = usize>,
    edges: &[Vec<usize>],
    mut enter: impl FnMut(usize) -> bool,
) -> Vec<usize> {
    enum Step {
        Enter(usize),
        Exit(usize),
    }

    let mut order = Vec::new();
    let mut pending = Vec::new();
    for root in roots {
        pending.push(Step::Enter(root));
        while let Some(step) = pending.pop() {
            #[cfg(test)]
            super::work_budget::check_step();
            match step {
                Step::Enter(tag) if enter(tag) => {
                    pending.push(Step::Exit(tag));
                    pending.extend(edges[tag].iter().rev().copied().map(Step::Enter));
                }
                Step::Exit(tag) => order.push(tag),
                Step::Enter(_) => {}
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tag_layers::work_budget;
    use serde_json::{Value, json};

    fn layers(values: Value) -> TagLayers {
        TagLayers::from_file(&json!({"values": values}))
    }

    #[test]
    fn cycle_rejects_its_tags_and_dependents_but_keeps_unrelated_tags() {
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:a".into(),
                    layers(json!(["minecraft:stick", "#b"])),
                ),
                (
                    "minecraft:b".into(),
                    layers(json!(["minecraft:dirt", "#a"])),
                ),
                (
                    "minecraft:c".into(),
                    layers(json!(["minecraft:apple", "#a"])),
                ),
                ("minecraft:d".into(), layers(json!(["minecraft:stone"]))),
                (
                    "minecraft:e".into(),
                    layers(json!(["minecraft:sand", "#c"])),
                ),
            ]),
            |_| true,
        );
        for id in ["minecraft:a", "minecraft:b", "minecraft:c", "minecraft:e"] {
            assert!(!resolved.contains_key(id), "{id}");
        }
        assert_eq!(resolved["minecraft:d"], ["minecraft:stone"]);
    }

    #[test]
    fn optional_only_cycle_builds_truncated_tags() {
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:a".into(),
                    layers(json!([
                        "minecraft:stick",
                        {"id": "#minecraft:b", "required": false}
                    ])),
                ),
                (
                    "minecraft:b".into(),
                    layers(json!([
                        "minecraft:dirt",
                        {"id": "#minecraft:a", "required": false}
                    ])),
                ),
                (
                    "minecraft:c".into(),
                    layers(json!(["minecraft:apple", "#minecraft:a"])),
                ),
            ]),
            |_| true,
        );
        // Neither tag fails: the sorter drops whichever optional edge would
        // close the cycle, so one tag builds before the other and expands
        // nothing for the back-reference, the other expands the first.
        let a = &resolved["minecraft:a"];
        let b = &resolved["minecraft:b"];
        assert!(a.contains(&"minecraft:stick".to_string()), "{a:?}");
        assert!(b.contains(&"minecraft:dirt".to_string()), "{b:?}");
        assert_ne!(
            a.contains(&"minecraft:dirt".to_string()),
            b.contains(&"minecraft:stick".to_string()),
            "exactly one tag is truncated: a={a:?} b={b:?}"
        );
        // A required dependent of a cycle member still resolves.
        let c = &resolved["minecraft:c"];
        assert!(c.contains(&"minecraft:apple".to_string()), "{c:?}");
        assert!(c.contains(&"minecraft:stick".to_string()), "{c:?}");
        assert_eq!(
            c.contains(&"minecraft:dirt".to_string()),
            a.contains(&"minecraft:dirt".to_string()),
            "c expands a as published: c={c:?} a={a:?}"
        );
    }

    #[test]
    fn optional_three_ring_builds_a_chain_with_one_full_tag() {
        // Ring of optional references a -> b -> c -> a. The sorter retains
        // two of the three optional edges and drops the one that would
        // close the cycle, then builds postorder along the retained chain,
        // so member counts are 1, 2 and 3 and the last-built tag (which
        // expands the middle tag, which expanded the first) holds all
        // three elements. Which tag is last depends on ingestion order,
        // so this pins the chain shape, not the names.
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:a".into(),
                    layers(json!([
                        "minecraft:stick",
                        {"id": "#minecraft:b", "required": false}
                    ])),
                ),
                (
                    "minecraft:b".into(),
                    layers(json!([
                        "minecraft:dirt",
                        {"id": "#minecraft:c", "required": false}
                    ])),
                ),
                (
                    "minecraft:c".into(),
                    layers(json!([
                        "minecraft:apple",
                        {"id": "#minecraft:a", "required": false}
                    ])),
                ),
            ]),
            |_| true,
        );
        let own = [
            ("minecraft:a", "minecraft:stick"),
            ("minecraft:b", "minecraft:dirt"),
            ("minecraft:c", "minecraft:apple"),
        ];
        let mut by_size: Vec<_> = own
            .iter()
            .map(|(tag, element)| {
                let members = &resolved[*tag];
                assert!(
                    members.contains(&(*element).to_string()),
                    "{tag} keeps its own element: {members:?}"
                );
                (*tag, members.clone())
            })
            .collect();
        by_size.sort_by_key(|(_, members)| members.len());
        let sizes: Vec<usize> = by_size.iter().map(|(_, m)| m.len()).collect();
        assert_eq!(sizes, [1, 2, 3], "chain member counts: {by_size:?}");
        // The sets nest: each tag expands the next tag in the retained
        // chain, so the 2-tag holds the 1-tag's element plus its own and
        // the 3-tag holds everything.
        assert_eq!(by_size[0].1.len(), 1);
        assert!(
            by_size[1].1.contains(&by_size[0].1[0]),
            "middle expands first: {by_size:?}"
        );
        assert!(
            by_size[1].1.iter().all(|m| by_size[2].1.contains(m)),
            "full tag expands middle: {by_size:?}"
        );
        assert_eq!(by_size[2].1.len(), 3);
    }

    #[test]
    fn required_three_ring_still_fails_every_tag() {
        // A cycle through required references only: the sorter drops one
        // required edge for ordering, the first-built tag then misses its
        // required reference to the unpublished next tag and fails, and
        // the failure cascades around the ring.
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:a".into(),
                    layers(json!(["minecraft:stick", "#minecraft:b"])),
                ),
                (
                    "minecraft:b".into(),
                    layers(json!(["minecraft:dirt", "#minecraft:c"])),
                ),
                (
                    "minecraft:c".into(),
                    layers(json!(["minecraft:apple", "#minecraft:a"])),
                ),
            ]),
            |_| true,
        );
        assert!(resolved.is_empty(), "{resolved:?}");
    }

    #[test]
    fn mixed_required_optional_cycles_build_truncated_like_the_sorter() {
        // `#x` required, `#y` optional back to `#x`: `y` builds first and
        // its optional reference to the not-yet-built `x` adds nothing.
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:x".into(),
                    layers(json!(["minecraft:stick", "#minecraft:y"])),
                ),
                (
                    "minecraft:y".into(),
                    layers(json!([
                        "minecraft:dirt",
                        {"id": "#minecraft:x", "required": false}
                    ])),
                ),
                (
                    "minecraft:p".into(),
                    layers(json!([
                        "minecraft:stone",
                        {"id": "#minecraft:q", "required": false}
                    ])),
                ),
                (
                    "minecraft:q".into(),
                    layers(json!(["minecraft:sand", "#minecraft:p"])),
                ),
            ]),
            |_| true,
        );
        assert_eq!(resolved["minecraft:y"], ["minecraft:dirt"]);
        assert_eq!(
            resolved["minecraft:x"],
            ["minecraft:stick", "minecraft:dirt"]
        );
        assert_eq!(resolved["minecraft:p"], ["minecraft:stone"]);
        assert_eq!(
            resolved["minecraft:q"],
            ["minecraft:sand", "minecraft:stone"]
        );
    }

    #[test]
    fn removal_only_cycle_builds_without_failing() {
        let mut a = layers(json!(["minecraft:stone", "minecraft:dirt"]));
        a.push(&json!({"values": [], "remove": ["#minecraft:b"]}));
        let mut b = layers(json!(["minecraft:dirt", "minecraft:apple"]));
        b.push(&json!({"values": [], "remove": ["#minecraft:a"]}));
        let resolved = TagLayers::resolve_all(
            HashMap::from([("minecraft:a".into(), a), ("minecraft:b".into(), b)]),
            |_| true,
        );
        // A removal never fails its tag: whichever builds second removes the
        // first tag's members from its own list, the first removes nothing.
        let a = &resolved["minecraft:a"];
        let b = &resolved["minecraft:b"];
        assert!(
            (a == &["minecraft:stone", "minecraft:dirt"] && b == &["minecraft:apple"])
                || (b == &["minecraft:dirt", "minecraft:apple"] && a == &["minecraft:stone"]),
            "a={a:?} b={b:?}"
        );
    }

    #[test]
    fn self_reference_rejects_its_tag() {
        let resolved = TagLayers::resolve_all(
            HashMap::from([(
                "minecraft:a".into(),
                layers(json!(["minecraft:stick", "#a"])),
            )]),
            |_| true,
        );
        assert!(!resolved.contains_key("minecraft:a"));
    }

    #[test]
    fn optional_missing_and_empty_references_contribute_no_members() {
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                ("minecraft:empty".into(), layers(json!([]))),
                (
                    "minecraft:a".into(),
                    layers(json!([
                        "stick",
                        {"id": "#unknown", "required": false},
                        {"id": "not_an_item", "required": false},
                        "#empty",
                        "apple"
                    ])),
                ),
            ]),
            |id| id != "minecraft:not_an_item",
        );
        assert_eq!(
            resolved["minecraft:a"],
            ["minecraft:stick", "minecraft:apple"]
        );
        // A tag that built empty is still published, unlike a failed one.
        assert_eq!(resolved["minecraft:empty"], Vec::<String>::new());
    }

    #[test]
    fn missing_required_reference_fails_the_tag_and_tags_requiring_it() {
        let mut removes_missing = layers(json!(["stone"]));
        removes_missing.push(&json!({"values": [], "remove": ["not_a_block", "#typo"]}));
        let resolved = TagLayers::resolve_all(
            HashMap::from([
                (
                    "minecraft:mineable/pickaxe".into(),
                    layers(json!(["stone", "not_a_block"])),
                ),
                (
                    "minecraft:typo_ref".into(),
                    layers(json!(["dirt", "#typo"])),
                ),
                (
                    "minecraft:requires_failed".into(),
                    layers(json!(["dirt", "#mineable/pickaxe"])),
                ),
                (
                    "minecraft:optional_failed".into(),
                    layers(json!([
                        "dirt",
                        {"id": "#mineable/pickaxe", "required": false}
                    ])),
                ),
                ("minecraft:removes_missing".into(), removes_missing),
            ]),
            |id| id != "minecraft:not_a_block",
        );
        for id in [
            "minecraft:mineable/pickaxe",
            "minecraft:typo_ref",
            "minecraft:requires_failed",
        ] {
            assert!(!resolved.contains_key(id), "{id}");
        }
        assert_eq!(resolved["minecraft:optional_failed"], ["minecraft:dirt"]);
        assert_eq!(resolved["minecraft:removes_missing"], ["minecraft:stone"]);
    }

    #[test]
    fn dense_cycle_has_linear_traversal_work() {
        const TAGS: usize = 128;
        let tags = (0..TAGS)
            .map(|tag| {
                let references: Vec<_> = (0..TAGS)
                    .filter(|&other| other != tag)
                    .map(|other| format!("#test:cycle/{other}"))
                    .chain(["stick".into()])
                    .collect();
                (format!("test:cycle/{tag}"), layers(json!(references)))
            })
            .collect();

        // Two SCC passes (all references, then required ones) over this
        // dense graph, each linear in its edges.
        let resolved =
            work_budget::with_limit(8 * TAGS * TAGS, || TagLayers::resolve_all(tags, |_| true));
        assert!(resolved.is_empty());
    }

    #[test]
    fn deep_diamond_dag_has_linear_traversal_work() {
        const DEPTH: usize = 40;
        let mut tags = HashMap::new();
        for depth in 0..DEPTH {
            for side in ["left", "right"] {
                tags.insert(
                    format!("test:{side}/{depth}"),
                    layers(json!([format!("#test:join/{}", depth + 1)])),
                );
            }
            tags.insert(
                format!("test:join/{depth}"),
                layers(json!([
                    format!("#test:left/{depth}"),
                    format!("#test:right/{depth}")
                ])),
            );
        }
        tags.insert(
            format!("test:join/{DEPTH}"),
            layers(json!(["stick", "dirt"])),
        );

        let resolved = work_budget::with_limit(4 * (tags.len() + 4 * DEPTH), || {
            TagLayers::resolve_all(tags, |_| true)
        });
        assert_eq!(
            resolved["test:join/0"],
            ["minecraft:stick", "minecraft:dirt"]
        );
    }
}
