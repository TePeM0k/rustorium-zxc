use serde::{Deserialize, Serialize};

use crate::{item::Item, voxel::Block};

pub const SLOT_COUNT: usize = 9;
pub const STACK_LIMIT: u8 = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Backpack(usize),
    Hotbar(usize),
}

impl Slot {
    pub fn all() -> impl Iterator<Item = Self> {
        (0..SLOT_COUNT)
            .map(Self::Backpack)
            .chain((0..SLOT_COUNT).map(Self::Hotbar))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Stack {
    #[serde(rename = "block", alias = "item")]
    pub item: Item,
    pub count: u8,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct Storage {
    hotbar: [Option<Stack>; SLOT_COUNT],
    backpack: [Option<Stack>; SLOT_COUNT],
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Items {
    survival: Storage,
    creative: Option<Storage>,
}

impl Items {
    pub fn is_valid(&self) -> bool {
        std::iter::once(&self.survival)
            .chain(self.creative.iter())
            .flat_map(|storage| storage.hotbar.iter().chain(&storage.backpack))
            .flatten()
            .all(|stack| stack.item.is_valid() && (1..=STACK_LIMIT).contains(&stack.count))
    }

    pub fn is_admin(&self) -> bool {
        self.creative.is_some()
    }

    pub fn set_admin(&mut self, enabled: bool) {
        if enabled {
            if self.creative.is_none() {
                self.creative = Some(self.survival);
            }
        } else if let Some(creative) = self.creative.take() {
            // Keep items taken/arranged in creative mode when returning to survival.
            self.survival = creative;
        }
    }

    pub fn hotbar(&self, index: usize) -> Option<Stack> {
        self.stack(Slot::Hotbar(index))
    }

    pub fn stack(&self, slot: Slot) -> Option<Stack> {
        let storage = self.creative.as_ref().unwrap_or(&self.survival);
        match slot {
            Slot::Backpack(index) => storage.backpack[index],
            Slot::Hotbar(index) => storage.hotbar[index],
        }
    }

    pub fn move_stack(&mut self, source: Slot, target: Slot) {
        if source == target || self.stack(source).is_none() {
            return;
        }
        let storage = self.creative.as_mut().unwrap_or(&mut self.survival);
        match (source, target) {
            (Slot::Backpack(from), Slot::Backpack(to)) => storage.backpack.swap(from, to),
            (Slot::Hotbar(from), Slot::Hotbar(to)) => storage.hotbar.swap(from, to),
            (Slot::Backpack(backpack), Slot::Hotbar(hotbar))
            | (Slot::Hotbar(hotbar), Slot::Backpack(backpack)) => {
                std::mem::swap(&mut storage.backpack[backpack], &mut storage.hotbar[hotbar]);
            }
        }
    }

    pub fn discard_stack(&mut self, slot: Slot) {
        let storage = self.creative.as_mut().unwrap_or(&mut self.survival);
        match slot {
            Slot::Backpack(index) => storage.backpack[index] = None,
            Slot::Hotbar(index) => storage.hotbar[index] = None,
        }
    }

    pub fn choose_creative(&mut self, index: usize, item: Item) {
        if let Some(storage) = &mut self.creative {
            storage.hotbar[index] = Some(Stack {
                item,
                count: STACK_LIMIT,
            });
        }
    }

    pub fn take_hotbar(&mut self, index: usize, all: bool) -> Option<Stack> {
        let storage = self.creative.as_mut().unwrap_or(&mut self.survival);
        let stack = storage.hotbar[index]?;
        let taken = if all { stack.count } else { 1 };
        let remaining = stack.count - taken;
        storage.hotbar[index] = (remaining > 0).then_some(Stack {
            item: stack.item,
            count: remaining,
        });
        Some(Stack {
            item: stack.item,
            count: taken,
        })
    }

    pub fn collect(&mut self, block: Block) -> bool {
        self.collect_item(Item::Block(block))
    }

    pub fn collect_item(&mut self, item: Item) -> bool {
        self.collect_stack(Stack { item, count: 1 }) == 1
    }

    /// Adds as much of a stack as fits, returning how many items were actually collected.
    pub fn collect_stack(&mut self, stack: Stack) -> u8 {
        let mut remaining = stack.count;
        let slots = self
            .survival
            .hotbar
            .iter_mut()
            .chain(&mut self.survival.backpack);
        let mut free = None;
        for slot in slots {
            if remaining == 0 {
                break;
            }
            match slot {
                Some(existing) if existing.item == stack.item && existing.count < STACK_LIMIT => {
                    let added = (STACK_LIMIT - existing.count).min(remaining);
                    existing.count += added;
                    remaining -= added;
                }
                None if free.is_none() => free = Some(slot),
                _ => {}
            }
        }
        if remaining > 0 && let Some(slot) = free {
            *slot = Some(Stack {
                item: stack.item,
                count: remaining,
            });
            remaining = 0;
        }
        stack.count - remaining
    }

    pub fn consume(&mut self, index: usize) {
        if !self.is_admin()
            && let Some(stack) = &mut self.survival.hotbar[index]
        {
            stack.count -= 1;
            if stack.count == 0 {
                self.survival.hotbar[index] = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creative_mode_changes_persist_after_returning_to_survival() {
        let mut items = Items::default();
        assert!(items.collect(Block::Wood));
        assert!(items.collect(Block::Wood));
        assert!(items.collect(Block::Stone));

        let source = Slot::Hotbar(0);
        let backpack = Slot::Backpack(0);
        items.move_stack(source, backpack);

        // Take/arrange items while in creative (admin) mode.
        items.set_admin(true);
        items.choose_creative(2, Item::Block(Block::Leaves));
        items.discard_stack(backpack);
        assert_eq!(items.stack(backpack), None);
        assert_eq!(
            items.hotbar(2),
            Some(Stack {
                item: Item::Block(Block::Leaves),
                count: STACK_LIMIT,
            })
        );

        // Returning to survival should keep the creative inventory state.
        items.set_admin(false);
        assert_eq!(items.stack(backpack), None);
        assert_eq!(items.hotbar(1), Some(Stack { item: Item::Block(Block::Stone), count: 1 }));
        assert_eq!(
            items.hotbar(2),
            Some(Stack {
                item: Item::Block(Block::Leaves),
                count: STACK_LIMIT,
            })
        );
    }

    #[test]
    fn take_hotbar_can_drop_one_item_or_the_whole_stack() {
        let mut items = Items::default();
        for _ in 0..3 {
            assert!(items.collect(Block::Wood));
        }
        assert_eq!(items.hotbar(0).unwrap().count, 3);

        let one = items.take_hotbar(0, false).unwrap();
        assert_eq!(one.count, 1);
        assert_eq!(items.hotbar(0).unwrap().count, 2);

        let rest = items.take_hotbar(0, true).unwrap();
        assert_eq!(rest.count, 2);
        assert!(items.hotbar(0).is_none());
    }

    #[test]
    fn moving_stacks_preserves_counts_and_swaps_occupied_slots() {
        let mut items = Items::default();
        assert!(items.collect(Block::Wood));
        assert!(items.collect(Block::Wood));
        assert!(items.collect(Block::Stone));

        let hotbar = Slot::Hotbar(0);
        let backpack = Slot::Backpack(0);
        let wood = Some(Stack {
            item: Item::Block(Block::Wood),
            count: 2,
        });
        let stone = Some(Stack {
            item: Item::Block(Block::Stone),
            count: 1,
        });

        items.move_stack(hotbar, backpack);
        assert_eq!(items.stack(hotbar), None);
        assert_eq!(items.stack(backpack), wood);
        items.move_stack(hotbar, backpack);
        assert_eq!(items.stack(hotbar), None);
        assert_eq!(items.stack(backpack), wood);

        items.move_stack(Slot::Hotbar(1), hotbar);
        items.move_stack(backpack, hotbar);
        assert_eq!(items.stack(backpack), stone);
        assert_eq!(items.stack(hotbar), wood);
        assert_eq!(items.hotbar(1), None);

        items.move_stack(backpack, Slot::Backpack(1));
        assert_eq!(items.stack(backpack), None);
        assert_eq!(items.stack(Slot::Backpack(1)), stone);
    }
}
