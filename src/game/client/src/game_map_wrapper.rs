//! Port of `Sources/Client/GameMapWrapper.h` / `GameMapWrapper.cpp`.
//!
//! The wrapper keeps a connectivity map for the destructible terrain so that
//! destroying a block can find the blocks that lost their connection to the
//! ground (and which therefore should fall).
//!
//! Unlike the original, the Rust version does not store a reference to the
//! map. Every operation receives the map explicitly; this keeps the wrapper a
//! plain owned value and avoids a self-referential world. Mesh generation is
//! deliberately left to the renderer: [`GameMapWrapper::remove_blocks`]
//! returns the removed cells so a future chunk cache can be updated.

use std::collections::VecDeque;

use osp_core::math::IntVector3;

/// Position of one map cell. The C++ structure stores `short` components;
/// map coordinates fit in that range.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellPos {
    pub x: i16,
    pub y: i16,
    pub z: i16,
}

impl CellPos {
    pub fn new(x: i32, y: i32, z: i32) -> Self {
        Self {
            x: x as i16,
            y: y as i16,
            z: z as i16,
        }
    }

    pub fn int_vector(self) -> IntVector3 {
        IntVector3::make(self.x as i32, self.y as i32, self.z as i32)
    }
}

impl From<IntVector3> for CellPos {
    fn from(v: IntVector3) -> Self {
        Self::new(v.x, v.y, v.z)
    }
}

impl From<CellPos> for IntVector3 {
    fn from(v: CellPos) -> Self {
        IntVector3::make(v.x as i32, v.y as i32, v.z as i32)
    }
}

/// Direction this cell is connected to its parent in, or a traversal marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum LinkType {
    Invalid = 0,
    Root = 1,
    NegativeX = 2,
    PositiveX = 3,
    NegativeY = 4,
    PositiveY = 5,
    NegativeZ = 6,
    PositiveZ = 7,
    Marked = 8,
}

impl LinkType {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Root,
            2 => Self::NegativeX,
            3 => Self::PositiveX,
            4 => Self::NegativeY,
            5 => Self::PositiveY,
            6 => Self::NegativeZ,
            7 => Self::PositiveZ,
            8 => Self::Marked,
            _ => Self::Invalid,
        }
    }
}

/// Wraps a [`GameMap`] and provides floating-block detection.
///
/// The map itself is not stored; pass it to every method. This mirrors
/// `GameMapWrapper` while keeping both values independently owned by the
/// world.
pub struct GameMapWrapper {
    link_map: Vec<u8>,
    width: usize,
    height: usize,
    depth: usize,
}

impl GameMapWrapper {
    pub fn new(map: &crate::GameMap) -> Self {
        let width = map.width();
        let height = map.height();
        let depth = map.depth();
        Self {
            link_map: vec![0; width * height * depth],
            width,
            height,
            depth,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn depth(&self) -> usize {
        self.depth
    }

    #[inline]
    fn link_index(&self, x: i32, y: i32, z: i32) -> usize {
        (x as usize * self.height + y as usize) * self.depth + z as usize
    }

    #[inline]
    fn get_link(&self, x: i32, y: i32, z: i32) -> LinkType {
        LinkType::from_u8(self.link_map[self.link_index(x, y, z)])
    }

    #[inline]
    fn set_link(&mut self, x: i32, y: i32, z: i32, link: LinkType) {
        let index = self.link_index(x, y, z);
        self.link_map[index] = link as u8;
    }

    /// Rebuilds the whole connectivity map. Called after a map is loaded.
    pub fn rebuild(&mut self, map: &crate::GameMap) {
        self.link_map.fill(0);

        for x in 0..self.width as i32 {
            for y in 0..self.height as i32 {
                self.set_link(x, y, self.depth as i32 - 1, LinkType::Root);
            }
        }

        let mut queue: VecDeque<CellPos> = VecDeque::with_capacity(self.width * self.height * 2);

        for x in 0..self.width as i32 {
            for y in 0..self.height as i32 {
                let z = self.depth as i32 - 2;
                if map.is_solid(x, y, z) {
                    self.set_link(x, y, z, LinkType::PositiveZ);
                    queue.push_back(CellPos::new(x, y, z));
                }
            }
        }

        let width = self.width as i32;
        let height = self.height as i32;
        let depth = self.depth as i32;

        while let Some(p) = queue.pop_front() {
            let (x, y, z) = (p.x as i32, p.y as i32, p.z as i32);

            if x > 0 && map.is_solid(x - 1, y, z) && self.get_link(x - 1, y, z) == LinkType::Invalid
            {
                self.set_link(x - 1, y, z, LinkType::PositiveX);
                queue.push_back(CellPos::new(x - 1, y, z));
            }
            if x < width - 1
                && map.is_solid(x + 1, y, z)
                && self.get_link(x + 1, y, z) == LinkType::Invalid
            {
                self.set_link(x + 1, y, z, LinkType::NegativeX);
                queue.push_back(CellPos::new(x + 1, y, z));
            }
            if y > 0 && map.is_solid(x, y - 1, z) && self.get_link(x, y - 1, z) == LinkType::Invalid
            {
                self.set_link(x, y - 1, z, LinkType::PositiveY);
                queue.push_back(CellPos::new(x, y - 1, z));
            }
            if y < height - 1
                && map.is_solid(x, y + 1, z)
                && self.get_link(x, y + 1, z) == LinkType::Invalid
            {
                self.set_link(x, y + 1, z, LinkType::NegativeY);
                queue.push_back(CellPos::new(x, y + 1, z));
            }
            if z > 0 && map.is_solid(x, y, z - 1) && self.get_link(x, y, z - 1) == LinkType::Invalid
            {
                self.set_link(x, y, z - 1, LinkType::PositiveZ);
                queue.push_back(CellPos::new(x, y, z - 1));
            }
            if z < depth - 1
                && map.is_solid(x, y, z + 1)
                && self.get_link(x, y, z + 1) == LinkType::Invalid
            {
                self.set_link(x, y, z + 1, LinkType::NegativeZ);
                queue.push_back(CellPos::new(x, y, z + 1));
            }
        }
    }

    /// Adds a new block and links it to an adjacent grounded block.
    pub fn add_block(&mut self, map: &mut crate::GameMap, x: i32, y: i32, z: i32, color: u32) {
        if self.get_link(x, y, z) != LinkType::Invalid {
            debug_assert!(map.is_solid(x, y, z));
            return;
        }

        map.set(x, y, z, true, color, false);

        if self.get_link(x, y, z) != LinkType::Invalid {
            return;
        }

        let width = self.width as i32;
        let height = self.height as i32;
        let depth = self.depth as i32;

        let mut link = LinkType::Invalid;
        if x > 0 && map.is_solid(x - 1, y, z) && self.get_link(x - 1, y, z) != LinkType::Invalid {
            link = LinkType::NegativeX;
            debug_assert!(self.get_link(x - 1, y, z) != LinkType::PositiveX);
        }
        if x < width - 1
            && map.is_solid(x + 1, y, z)
            && self.get_link(x + 1, y, z) != LinkType::Invalid
        {
            link = LinkType::PositiveX;
            debug_assert!(self.get_link(x + 1, y, z) != LinkType::NegativeX);
        }
        if y > 0 && map.is_solid(x, y - 1, z) && self.get_link(x, y - 1, z) != LinkType::Invalid {
            link = LinkType::NegativeY;
            debug_assert!(self.get_link(x, y - 1, z) != LinkType::PositiveY);
        }
        if y < height - 1
            && map.is_solid(x, y + 1, z)
            && self.get_link(x, y + 1, z) != LinkType::Invalid
        {
            link = LinkType::PositiveY;
            debug_assert!(self.get_link(x, y + 1, z) != LinkType::NegativeY);
        }
        if z > 0 && map.is_solid(x, y, z - 1) && self.get_link(x, y, z - 1) != LinkType::Invalid {
            link = LinkType::NegativeZ;
            debug_assert!(self.get_link(x, y, z - 1) != LinkType::PositiveZ);
        }
        if z < depth - 1
            && map.is_solid(x, y, z + 1)
            && self.get_link(x, y, z + 1) != LinkType::Invalid
        {
            link = LinkType::PositiveZ;
            debug_assert!(self.get_link(x, y, z + 1) != LinkType::NegativeZ);
        }
        self.set_link(x, y, z, link);

        if link == LinkType::Invalid {
            return;
        }

        // If invalid blocks remain around this block, rebuild the tree.
        let mut queue: VecDeque<CellPos> = VecDeque::new();
        queue.push_back(CellPos::new(x, y, z));
        self.relink_from_queue(map, &mut queue);
    }

    /// Removes the specified blocks and returns the blocks that became
    /// floating. The returned blocks are **not** removed from the map; the
    /// caller decides what to do with them (the original world drops them).
    pub fn remove_blocks(&mut self, map: &mut crate::GameMap, cells: &[CellPos]) -> Vec<CellPos> {
        if cells.is_empty() {
            return Vec::new();
        }

        let width = self.width as i32;
        let height = self.height as i32;
        let depth = self.depth as i32;

        let mut unlinked_cells: Vec<CellPos> = Vec::new();
        let mut queue: VecDeque<CellPos> = VecDeque::new();

        // Unlink children.
        for &cell in cells {
            let (cx, cy, cz) = (cell.x as i32, cell.y as i32, cell.z as i32);
            map.set(cx, cy, cz, false, 0, false);

            if self.get_link(cx, cy, cz) == LinkType::Marked {
                continue;
            }
            debug_assert!(self.get_link(cx, cy, cz) != LinkType::Root);

            self.set_link(cx, cy, cz, LinkType::Invalid);
            queue.push_back(cell);

            while let Some(pos) = queue.pop_front() {
                let (x, y, z) = (pos.x as i32, pos.y as i32, pos.z as i32);

                if map.is_solid(x, y, z) {
                    unlinked_cells.push(pos);
                }

                if x > 0
                    && equal_two_cond(
                        self.get_link(x - 1, y, z),
                        LinkType::PositiveX,
                        LinkType::Invalid,
                        map.is_solid(x - 1, y, z),
                    )
                {
                    self.set_link(x - 1, y, z, LinkType::Marked);
                    queue.push_back(CellPos::new(x - 1, y, z));
                }
                if x < width - 1
                    && equal_two_cond(
                        self.get_link(x + 1, y, z),
                        LinkType::NegativeX,
                        LinkType::Invalid,
                        map.is_solid(x + 1, y, z),
                    )
                {
                    self.set_link(x + 1, y, z, LinkType::Marked);
                    queue.push_back(CellPos::new(x + 1, y, z));
                }
                if y > 0
                    && equal_two_cond(
                        self.get_link(x, y - 1, z),
                        LinkType::PositiveY,
                        LinkType::Invalid,
                        map.is_solid(x, y - 1, z),
                    )
                {
                    self.set_link(x, y - 1, z, LinkType::Marked);
                    queue.push_back(CellPos::new(x, y - 1, z));
                }
                if y < height - 1
                    && equal_two_cond(
                        self.get_link(x, y + 1, z),
                        LinkType::NegativeY,
                        LinkType::Invalid,
                        map.is_solid(x, y + 1, z),
                    )
                {
                    self.set_link(x, y + 1, z, LinkType::Marked);
                    queue.push_back(CellPos::new(x, y + 1, z));
                }
                if z > 0
                    && equal_two_cond(
                        self.get_link(x, y, z - 1),
                        LinkType::PositiveZ,
                        LinkType::Invalid,
                        map.is_solid(x, y, z - 1),
                    )
                {
                    self.set_link(x, y, z - 1, LinkType::Marked);
                    queue.push_back(CellPos::new(x, y, z - 1));
                }
                if z < depth - 1
                    && equal_two_cond(
                        self.get_link(x, y, z + 1),
                        LinkType::NegativeZ,
                        LinkType::Invalid,
                        map.is_solid(x, y, z + 1),
                    )
                {
                    self.set_link(x, y, z + 1, LinkType::Marked);
                    queue.push_back(CellPos::new(x, y, z + 1));
                }
            }
        }

        // Remove the "visited" mark.
        for &pos in &unlinked_cells {
            if self.get_link(pos.x as i32, pos.y as i32, pos.z as i32) == LinkType::Marked {
                self.set_link(pos.x as i32, pos.y as i32, pos.z as i32, LinkType::Invalid);
            }
        }

        // Start relinking.
        for &pos in &unlinked_cells {
            let (x, y, z) = (pos.x as i32, pos.y as i32, pos.z as i32);
            if !map.is_solid(x, y, z) {
                continue;
            }

            let mut new_link = LinkType::Invalid;
            if z < depth - 1 && self.get_link(x, y, z + 1) != LinkType::Invalid {
                new_link = LinkType::PositiveZ;
            } else if x > 0 && self.get_link(x - 1, y, z) != LinkType::Invalid {
                new_link = LinkType::NegativeX;
            } else if x < width - 1 && self.get_link(x + 1, y, z) != LinkType::Invalid {
                new_link = LinkType::PositiveX;
            } else if y > 0 && self.get_link(x, y - 1, z) != LinkType::Invalid {
                new_link = LinkType::NegativeY;
            } else if y < height - 1 && self.get_link(x, y + 1, z) != LinkType::Invalid {
                new_link = LinkType::PositiveY;
            } else if z > 0 && self.get_link(x, y, z - 1) != LinkType::Invalid {
                new_link = LinkType::NegativeZ;
            }

            if new_link != LinkType::Invalid {
                self.set_link(x, y, z, new_link);
                queue.push_back(pos);
            }
        }

        self.relink_from_queue(map, &mut queue);

        let mut floating_blocks = Vec::with_capacity(unlinked_cells.len());
        for &p in &unlinked_cells {
            if !map.is_solid(p.x as i32, p.y as i32, p.z as i32) {
                continue;
            }
            if self.get_link(p.x as i32, p.y as i32, p.z as i32) == LinkType::Invalid {
                floating_blocks.push(p);
            }
        }

        floating_blocks
    }

    /// Breadth-first relinking shared by [`Self::add_block`] and
    /// [`Self::remove_blocks`].
    fn relink_from_queue(&mut self, map: &crate::GameMap, queue: &mut VecDeque<CellPos>) {
        let width = self.width as i32;
        let height = self.height as i32;
        let depth = self.depth as i32;

        while let Some(p) = queue.pop_front() {
            let (x, y, z) = (p.x as i32, p.y as i32, p.z as i32);
            debug_assert!(map.is_solid(x, y, z));

            let this_link = self.get_link(x, y, z);

            if x > 0
                && map.is_solid(x - 1, y, z)
                && self.get_link(x - 1, y, z) == LinkType::Invalid
                && this_link != LinkType::NegativeX
            {
                self.set_link(x - 1, y, z, LinkType::PositiveX);
                queue.push_back(CellPos::new(x - 1, y, z));
            }
            if x < width - 1
                && map.is_solid(x + 1, y, z)
                && self.get_link(x + 1, y, z) == LinkType::Invalid
                && this_link != LinkType::PositiveX
            {
                self.set_link(x + 1, y, z, LinkType::NegativeX);
                queue.push_back(CellPos::new(x + 1, y, z));
            }
            if y > 0
                && map.is_solid(x, y - 1, z)
                && self.get_link(x, y - 1, z) == LinkType::Invalid
                && this_link != LinkType::NegativeY
            {
                self.set_link(x, y - 1, z, LinkType::PositiveY);
                queue.push_back(CellPos::new(x, y - 1, z));
            }
            if y < height - 1
                && map.is_solid(x, y + 1, z)
                && self.get_link(x, y + 1, z) == LinkType::Invalid
                && this_link != LinkType::PositiveY
            {
                self.set_link(x, y + 1, z, LinkType::NegativeY);
                queue.push_back(CellPos::new(x, y + 1, z));
            }
            if z > 0
                && map.is_solid(x, y, z - 1)
                && self.get_link(x, y, z - 1) == LinkType::Invalid
                && this_link != LinkType::NegativeZ
            {
                self.set_link(x, y, z - 1, LinkType::PositiveZ);
                queue.push_back(CellPos::new(x, y, z - 1));
            }
            if z < depth - 1
                && map.is_solid(x, y, z + 1)
                && self.get_link(x, y, z + 1) == LinkType::Invalid
                && this_link != LinkType::PositiveZ
            {
                self.set_link(x, y, z + 1, LinkType::NegativeZ);
                queue.push_back(CellPos::new(x, y, z + 1));
            }
        }
    }
}

/// `a == b || (cond && a == c)` from the original `RemoveBlocks`.
#[inline]
fn equal_two_cond<T: PartialEq>(a: T, b: T, c: T, cond: bool) -> bool {
    a == b || (cond && a == c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_support_makes_the_stack_fall() {
        let mut map = crate::GameMap::new();
        // A three-block column rooted at z = 62 (the ground level used by the
        // connectivity wrapper).
        for z in 60..=62 {
            map.set(10, 10, z, true, 0x64_00ff00, true);
        }

        let mut wrapper = GameMapWrapper::new(&map);
        wrapper.rebuild(&map);

        // Removing the middle block disconnects the block above it.
        let removed = wrapper.remove_blocks(&mut map, &[CellPos::new(10, 10, 61)]);
        assert!(!map.is_solid(10, 10, 61));
        assert_eq!(removed, vec![CellPos::new(10, 10, 60)]);
    }

    #[test]
    fn adding_a_block_links_it() {
        let mut map = crate::GameMap::new();
        for z in 61..=62 {
            map.set(20, 20, z, true, 0x64_00ff00, true);
        }
        let mut wrapper = GameMapWrapper::new(&map);
        wrapper.rebuild(&map);

        wrapper.add_block(&mut map, 20, 20, 60, 0x64_00ff00);
        assert!(map.is_solid(20, 20, 60));

        // Removing the newly added top block does not float anything.
        let removed = wrapper.remove_blocks(&mut map, &[CellPos::new(20, 20, 60)]);
        assert!(removed.is_empty());
        assert!(map.is_solid(20, 20, 61));

        // Removing its support does.
        wrapper.add_block(&mut map, 20, 20, 60, 0x64_00ff00);
        let removed = wrapper.remove_blocks(&mut map, &[CellPos::new(20, 20, 61)]);
        assert_eq!(removed, vec![CellPos::new(20, 20, 60)]);
    }
}
