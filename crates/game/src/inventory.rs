use zc_voxel::BlockId;

pub const HOTBAR: usize = 9;
pub const SLOTS: usize = HOTBAR * 4;
pub const STACK_SIZE: u8 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    pub block: BlockId,
    pub count: u8,
}

impl Stack {
    pub fn is_empty(self) -> bool {
        self.count == 0 || self.block == BlockId::AIR
    }
}

/// Index 0 through 8 is the hotbar. Dragging swaps slots only on drop, so a
/// cancelled drag or closing the screen can never discard the held item.
#[derive(Clone, Debug)]
pub struct Inventory {
    slots: [Stack; SLOTS],
    selected: usize,
}

impl Default for Inventory {
    fn default() -> Self {
        let first = [
            BlockId::STONE,
            BlockId::DIRT,
            BlockId::GRASS,
            BlockId::SAND,
            BlockId::WATER,
            BlockId::WOOD,
            BlockId::LEAVES,
            BlockId::COBBLESTONE,
            BlockId::GRAVEL,
        ];
        let mut inventory = Self::empty();
        let remaining = BlockId::ALL
            .into_iter()
            .filter(|b| *b != BlockId::AIR && !first.contains(b));
        for (slot, block) in inventory
            .slots
            .iter_mut()
            .zip(first.into_iter().chain(remaining))
        {
            *slot = Stack {
                block,
                count: STACK_SIZE,
            };
        }
        inventory
    }
}

impl Inventory {
    pub fn empty() -> Self {
        Self {
            slots: [Stack::default(); SLOTS],
            selected: 0,
        }
    }
    pub fn slots(&self) -> &[Stack; SLOTS] {
        &self.slots
    }
    /// Replace a slot without ever storing an oversized or invalid stack.
    /// An empty stack clears the slot. Failure leaves the old value intact.
    pub fn set(&mut self, index: usize, stack: Stack) -> bool {
        let Some(slot) = self.slots.get_mut(index) else {
            return false;
        };
        if stack.count > STACK_SIZE || (stack.block == BlockId::AIR && stack.count != 0) {
            return false;
        }
        *slot = if stack.is_empty() {
            Stack::default()
        } else {
            stack
        };
        true
    }
    pub fn count(&self, block: BlockId) -> u32 {
        self.slots
            .iter()
            .filter(|slot| slot.block == block)
            .map(|slot| u32::from(slot.count))
            .sum()
    }
    pub fn contains(&self, block: BlockId) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.block == block && !slot.is_empty())
    }
    /// A partial stack can accept more of its own kind even if there are
    /// no vacant slots. Use the return from add for item-specific overflow.
    pub fn is_full(&self) -> bool {
        self.slots.iter().all(|slot| slot.count == STACK_SIZE)
    }
    pub fn clear(&mut self) {
        self.slots.fill(Stack::default());
    }
    pub fn selected(&self) -> usize {
        self.selected
    }
    pub fn held(&self) -> Stack {
        self.slots[self.selected]
    }
    pub fn select(&mut self, slot: usize) {
        if slot < HOTBAR {
            self.selected = slot;
        }
    }
    pub fn scroll(&mut self, steps: i32) {
        self.selected = (self.selected as i64 - steps as i64).rem_euclid(HOTBAR as i64) as usize;
    }
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < SLOTS && b < SLOTS {
            self.slots.swap(a, b);
        }
    }

    /// Returns the overflow, including every item if the inventory is full.
    pub fn add(&mut self, block: BlockId, mut count: u32) -> u32 {
        if block == BlockId::AIR {
            return count;
        }
        for fill_empty in [false, true] {
            for slot in &mut self.slots {
                if count == 0 {
                    return 0;
                }
                if slot.is_empty() != fill_empty || (!fill_empty && slot.block != block) {
                    continue;
                }
                let n = count.min(u32::from(STACK_SIZE - slot.count));
                slot.block = block;
                slot.count += n as u8;
                count -= n;
            }
        }
        count
    }

    pub fn remove(&mut self, index: usize, count: u8) -> Option<Stack> {
        let slot = self.slots.get_mut(index)?;
        if slot.is_empty() || count == 0 {
            return None;
        }
        let stack = Stack {
            block: slot.block,
            count: count.min(slot.count),
        };
        slot.count -= stack.count;
        if slot.count == 0 {
            *slot = Stack::default();
        }
        Some(stack)
    }

    pub fn remove_held(&mut self, count: u8) -> Option<Stack> {
        self.remove(self.selected, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotbar_and_drag() {
        let mut inventory = Inventory::default();
        assert_eq!(inventory.held().block, BlockId::STONE);
        inventory.scroll(1);
        assert_eq!(inventory.held().block, BlockId::GRAVEL);
        inventory.swap(8, 9);
        assert_eq!(inventory.slots()[9].block, BlockId::GRAVEL);
        inventory.scroll(-10);
        assert_eq!(inventory.selected(), 0);
        inventory.select(99);
        assert_eq!(inventory.selected(), 0);
    }
    #[test]
    fn top_up_existing_stacks_before_new_slots_and_report_overflow() {
        let mut inventory = Inventory::empty();
        assert_eq!(inventory.add(BlockId::SAND, 100), 0);
        assert_eq!(inventory.remove(0, 64).unwrap().count, 64);
        assert_eq!(inventory.add(BlockId::SAND, 25), 0);
        assert_eq!(inventory.slots()[1].count, 61);
        assert!(inventory.held().is_empty());
        assert_eq!(inventory.add(BlockId::SAND, 64 * SLOTS as u32), 61);
        assert_eq!(inventory.add(BlockId::DIRT, 1), 1);
    }

    #[test]
    fn invalid_replacements_preserve_the_slot_and_clearing_preserves_selection() {
        let mut inventory = Inventory::default();
        inventory.select(4);
        let initial = inventory.held();
        assert!(inventory.is_full());
        assert!(!inventory.set(SLOTS, initial));
        assert!(!inventory.set(
            4,
            Stack {
                count: STACK_SIZE + 1,
                ..initial
            }
        ));
        assert!(!inventory.set(
            4,
            Stack {
                block: BlockId::AIR,
                ..initial
            }
        ));
        assert_eq!(inventory.held(), initial);
        assert!(inventory.set(
            4,
            Stack {
                count: 0,
                ..initial
            }
        ));
        assert_eq!(inventory.held(), Stack::default());
        assert!(!inventory.is_full());
        inventory.clear();
        assert_eq!(inventory.selected(), 4);
        assert!(inventory.slots().iter().all(|slot| slot.is_empty()));
        assert!(!inventory.contains(BlockId::AIR));
        assert_eq!(inventory.count(BlockId::STONE), 0);
        assert_eq!(inventory.remove_held(1), None);
    }

    #[test]
    fn stacking_conserves_every_item_even_when_only_a_partial_stack_fits() {
        let mut inventory = Inventory::empty();
        let capacity = SLOTS as u32 * u32::from(STACK_SIZE);
        assert_eq!(inventory.add(BlockId::WOOD, capacity), 0);
        inventory.select(2);
        assert_eq!(inventory.remove_held(5).unwrap().count, 5);
        assert!(!inventory.is_full());
        assert!(inventory.contains(BlockId::WOOD));
        assert_eq!(inventory.add(BlockId::DIRT, 2), 2);
        assert_eq!(inventory.add(BlockId::WOOD, u32::MAX), u32::MAX - 5);
        assert!(inventory.is_full());
        assert_eq!(inventory.count(BlockId::WOOD), capacity);
        assert_eq!(inventory.remove_held(255).unwrap().count, STACK_SIZE);
        assert!(inventory.held().is_empty());
        assert_eq!(inventory.add(BlockId::DIRT, 2), 0);
        assert_eq!(inventory.count(BlockId::DIRT), 2);
        assert_eq!(
            inventory.count(BlockId::WOOD),
            capacity - u32::from(STACK_SIZE)
        );
    }

    #[test]
    fn scrolling_wraps_extreme_deltas_without_overflow() {
        let mut inventory = Inventory::empty();
        for slot in 0..HOTBAR {
            for steps in [i32::MIN, -1000, -1, 0, 1, 1000, i32::MAX] {
                inventory.select(slot);
                inventory.scroll(steps);
                assert_eq!(
                    inventory.selected(),
                    (slot + HOTBAR - steps.rem_euclid(HOTBAR as i32) as usize) % HOTBAR
                );
            }
        }
    }
}
