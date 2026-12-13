//! Merge File with Template: a file, such as a screen imported from a design tool, laid
//! over a template file that gives the structure, states and logic. The result is the
//! template, with the look of the file applied the way a stylesheet applies: each item in
//! the template whose id the file also uses takes the file's values for it, and the
//! file's own children of such an item that the template lacks are added to it. The
//! roots always match.

use std::collections::HashMap;

use crate::{ItemId, Op, PropValue, SceneDocument};

impl SceneDocument {
    /// This file merged with `template`, as QML text. Errors when the template does not
    /// read.
    pub fn merged_with_template(&self, template: &str) -> Result<String, String> {
        let mut out = SceneDocument::from_qml_with_types(template, self.types_arc())
            .map_err(|err| format!("The template does not read: {err}"))?
            .document;
        // Items of this file and the template item each corresponds to.
        let mut matched: HashMap<ItemId, ItemId> = HashMap::new();
        matched.insert(self.root(), out.root());
        for item in self.items() {
            if item.id == self.root() || item.name.is_empty() {
                continue;
            }
            if let Some(target) = out.find_by_name(&item.name) {
                if target.id != out.root() {
                    matched.insert(item.id, target.id);
                }
            }
        }
        let by_name = |doc: &SceneDocument, target: ItemId| {
            doc.item(target)
                .map(|t| t.name.clone())
                .filter(|n| !n.is_empty())
        };
        let mut ops: Vec<Op> = Vec::new();
        for module in super::header_imports(self.qml.header.as_deref().unwrap_or(""))
            .chain(self.added_imports().iter().map(String::as_str))
        {
            if !out.has_import(module) {
                ops.push(Op::AddImport {
                    module: module.to_string(),
                });
            }
        }
        let mut pairs: Vec<(ItemId, ItemId)> = matched.iter().map(|(a, b)| (*a, *b)).collect();
        // In this file's order, so what is added keeps its order.
        let order: HashMap<ItemId, usize> = self
            .flatten()
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (*id, i))
            .collect();
        pairs.sort_by_key(|(from, _)| order.get(from).copied().unwrap_or(usize::MAX));
        for (from, to) in &pairs {
            let Some(item) = self.item(*from) else {
                continue;
            };
            // Only what the template's item can hold: an Item has no color.
            let fits = |prop: &str| {
                out.type_info(*to)
                    .is_some_and(|info| info.prop(prop).is_some())
            };
            for (prop, value) in &item.props {
                if !fits(prop) {
                    continue;
                }
                // A reference keeps pointing at the item of the same name, if there is one.
                let value = match value {
                    PropValue::ItemRef(target) => {
                        match by_name(self, *target)
                            .and_then(|n| out.find_by_name(&n).map(|i| i.id))
                        {
                            Some(found) => PropValue::ItemRef(found),
                            None => continue,
                        }
                    }
                    value => value.clone(),
                };
                ops.push(Op::SetProp {
                    id: *to,
                    state: None,
                    prop: prop.clone(),
                    value: Some(value),
                });
            }
            for (name, value) in self.file_bindings(*from) {
                ops.push(Op::SetFileBinding {
                    id: *to,
                    name,
                    value: Some(value),
                });
            }
        }
        out.apply_all(ops)
            .map_err(|err| format!("Could not merge: {err}"))?;
        // Children the template lacks, under the item they belong to.
        for (from, to) in &pairs {
            let Some(item) = self.item(*from) else {
                continue;
            };
            for child in &item.children {
                if matched.contains_key(child) {
                    continue;
                }
                let fragment = out
                    .read_fragment(&self.item_qml(*child))
                    .map_err(|err| format!("Could not merge: {err}"))?;
                let index = out.item(*to).map_or(0, |t| t.children.len());
                let mut ops: Vec<Op> = fragment
                    .imports
                    .into_iter()
                    .map(|module| Op::AddImport { module })
                    .collect();
                ops.extend(fragment.subtrees.into_iter().map(|subtree| Op::InsertItem {
                    subtree,
                    parent: *to,
                    index,
                }));
                ops.extend(fragment.bindings.into_iter().map(|(id, name, value)| {
                    Op::SetFileBinding {
                        id,
                        name,
                        value: Some(value),
                    }
                }));
                out.apply_all(ops)
                    .map_err(|err| format!("Could not merge: {err}"))?;
            }
        }
        Ok(out.to_qml())
    }
}
