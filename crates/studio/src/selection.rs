//! The shared selection. Its own entity, not part of the document (selecting never
//! dirties the file) and not owned by a panel, because the canvas and navigator both
//! change it and the property editor reads it.

use gpui::Context;
use scene::ItemId;

#[derive(Default)]
pub struct Selection {
    items: Vec<ItemId>,
}

impl Selection {
    pub fn items(&self) -> &[ItemId] {
        &self.items
    }

    /// The item the property editor shows: the most recently selected one.
    pub fn primary(&self) -> Option<ItemId> {
        self.items.last().copied()
    }

    pub fn contains(&self, id: ItemId) -> bool {
        self.items.contains(&id)
    }

    pub fn set(&mut self, items: Vec<ItemId>, cx: &mut Context<Self>) {
        if self.items != items {
            self.items = items;
            cx.notify();
        }
    }

    pub fn select(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.set(vec![id], cx);
    }

    /// Adds `id`, or removes it if it is already selected.
    pub fn toggle(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let mut items = self.items.clone();
        if let Some(ix) = items.iter().position(|item| *item == id) {
            items.remove(ix);
        } else {
            items.push(id);
        }
        self.set(items, cx);
    }

    /// Drops ids that `keep` rejects, such as items that no longer exist.
    pub fn retain(&mut self, keep: impl Fn(ItemId) -> bool, cx: &mut Context<Self>) {
        let items = self.items.iter().copied().filter(|id| keep(*id)).collect();
        self.set(items, cx);
    }
}
