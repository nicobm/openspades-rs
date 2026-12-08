//! Port of `Sources/Client/World.h` / `World.cpp`.
//!
//! The world owns the map, its connectivity wrapper, every player slot, the
//! grenades and the pending block actions. It is not self-referential: player
//! and weapon methods receive `&mut World` when they need the world.
//!
//! The game-mode factory and the hit-test debugger are separate units. A game
//! mode can be installed as a boxed [`GameMode`]; the debugger is not ported
//! (it saves debug images) and is reported as deferred.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};

use crate::game_map::GameMap;
use crate::game_map_wrapper::{CellPos, GameMapWrapper};
use crate::game_mode::GameMode;
use crate::game_properties::GameProperties;
use crate::grenade::Grenade;
use crate::listener::WorldListener;
use crate::physics::{BlockActionType, HitTag, HitType, HurtType, KillType};
use crate::player::Player;

/// Number of player slots, matching `World::NumPlayerSlots`.
pub const NUM_PLAYER_SLOTS: usize = 128;

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn no_map() -> CoreError {
    raise("no game map is set")
}

#[derive(Debug, Default, Clone)]
pub struct Team {
    pub color: IntVector3,
    pub name: String,
}

#[derive(Debug, Default, Clone)]
pub struct PlayerPersistent {
    pub name: String,
    pub kills: i32,
}

/// Result of the weapon ray cast against players and the map.
#[derive(Debug, Default, Clone, Copy)]
pub struct WeaponRayCastResult {
    pub hit: bool,
    pub start_solid: bool,
    pub player_id: Option<i32>,
    pub block_pos: IntVector3,
    pub hit_pos: Vector3,
    pub hit_flag: HitTag,
}

pub struct World {
    listener: Option<Box<dyn WorldListener>>,
    mode: Option<Box<dyn GameMode>>,

    map: Option<GameMap>,
    map_wrapper: Option<GameMapWrapper>,
    time: f32,
    fog_color: IntVector3,
    teams: [Team; 3],

    game_properties: GameProperties,

    players: Vec<Option<Player>>,
    player_persistents: Vec<PlayerPersistent>,
    local_player_index: Option<usize>,

    grenades: Vec<Grenade>,

    created_blocks: HashMap<CellPos, IntVector3>,
    destroyed_blocks: HashSet<CellPos>,

    /// Chunks whose mesh must be rebuilt. Mesh generation itself lives in the
    /// renderer; this set only tells it which chunks are stale.
    dirty_chunks: HashSet<(i32, i32, i32)>,

    // `std::multimap<float, IntVector3>` keeps equal keys in insertion order.
    // Positive finite f32 values compare like their bit patterns, so the key
    // packs the time bits with a monotonic sequence number.
    block_regeneration_queue: BTreeMap<(u32, u64), IntVector3>,
    block_regeneration_queue_map: HashMap<IntVector3, (u32, u64)>,
    regeneration_sequence: u64,
}

impl World {
    pub fn new(game_properties: GameProperties) -> Self {
        Self {
            listener: None,
            mode: None,
            map: None,
            map_wrapper: None,
            time: 0.0,
            fog_color: IntVector3::default(),
            teams: [Team::default(), Team::default(), Team::default()],
            game_properties,
            players: (0..NUM_PLAYER_SLOTS).map(|_| None).collect(),
            player_persistents: (0..NUM_PLAYER_SLOTS)
                .map(|_| PlayerPersistent::default())
                .collect(),
            local_player_index: None,
            grenades: Vec::new(),
            created_blocks: HashMap::new(),
            destroyed_blocks: HashSet::new(),
            dirty_chunks: HashSet::new(),
            block_regeneration_queue: BTreeMap::new(),
            block_regeneration_queue_map: HashMap::new(),
            regeneration_sequence: 0,
        }
    }

    pub fn game_properties(&self) -> &GameProperties {
        &self.game_properties
    }

    pub fn map(&self) -> Option<&GameMap> {
        self.map.as_ref()
    }

    pub fn map_mut(&mut self) -> Option<&mut GameMap> {
        self.map.as_mut()
    }

    pub fn take_map(&mut self) -> Option<GameMap> {
        self.map.take()
    }

    pub fn restore_map(&mut self, map: GameMap) {
        self.map = Some(map);
    }

    pub fn map_wrapper(&self) -> Option<&GameMapWrapper> {
        self.map_wrapper.as_ref()
    }

    pub fn map_wrapper_mut(&mut self) -> Option<&mut GameMapWrapper> {
        self.map_wrapper.as_mut()
    }

    pub fn get_time(&self) -> f32 {
        self.time
    }

    pub fn get_fog_color(&self) -> IntVector3 {
        self.fog_color
    }

    pub fn set_fog_color(&mut self, color: IntVector3) {
        self.fog_color = color;
    }

    /// Replaces the map and rebuilds the connectivity wrapper.
    ///
    /// The C++ version returns early when the same map object is passed. The
    /// Rust version always rebuilds; callers that need identity checks can
    /// avoid calling this with an unchanged map.
    pub fn set_map(&mut self, map: Option<GameMap>) {
        if self.map.is_none() && map.is_none() {
            return;
        }

        if self.map.is_some() {
            self.map_wrapper = None;
        }

        self.map = map;
        if let Some(ref map) = self.map {
            let mut wrapper = GameMapWrapper::new(map);
            wrapper.rebuild(map);
            self.map_wrapper = Some(wrapper);
        }
    }

    pub fn get_team(&self, team_id: i32) -> &Team {
        if !(0..2).contains(&team_id) {
            &self.teams[2]
        } else {
            &self.teams[team_id as usize]
        }
    }

    pub fn get_team_mut(&mut self, team_id: i32) -> &mut Team {
        if !(0..2).contains(&team_id) {
            &mut self.teams[2]
        } else {
            &mut self.teams[team_id as usize]
        }
    }

    pub fn set_team(&mut self, team_id: i32, team: Team) {
        *self.get_team_mut(team_id) = team;
    }

    pub fn get_mode(&self) -> Option<&dyn GameMode> {
        self.mode.as_deref()
    }

    pub fn get_mode_mut(&mut self) -> Option<&mut (dyn GameMode + '_)> {
        match self.mode.as_mut() {
            Some(mode) => Some(&mut **mode),
            None => None,
        }
    }

    pub fn set_mode(&mut self, mode: Option<Box<dyn GameMode>>) {
        self.mode = mode;
    }

    pub fn set_listener(&mut self, listener: Option<Box<dyn WorldListener>>) {
        self.listener = listener;
    }

    pub fn has_listener(&self) -> bool {
        self.listener.is_some()
    }

    pub fn num_player_slots(&self) -> usize {
        self.players.len()
    }

    pub fn num_players(&self) -> usize {
        self.players.iter().filter(|p| p.is_some()).count()
    }

    pub fn get_player(&self, index: usize) -> Option<&Player> {
        self.players.get(index).and_then(|p| p.as_ref())
    }

    pub fn get_player_mut(&mut self, index: usize) -> Option<&mut Player> {
        self.players.get_mut(index).and_then(|p| p.as_mut())
    }

    /// `World::SetPlayer`. Out-of-range indices are an error (`std::array::at`
    /// throws in the original).
    /// Runs `f` with a player temporarily taken out of the world, so `f` can
    /// borrow both the player and the world mutably. This replaces the C++
    /// pattern of a `Player` holding a `World&`.
    pub fn with_player_mut<R>(
        &mut self,
        index: usize,
        f: impl FnOnce(&mut Player, &mut World) -> R,
    ) -> Option<R> {
        let mut player = self.players.get_mut(index)?.take()?;
        let result = f(&mut player, self);
        self.players[index] = Some(player);
        Some(result)
    }

    /// Convenience wrapper around [`Self::with_player_mut`] for the local player.
    pub fn with_local_player_mut<R>(
        &mut self,
        f: impl FnOnce(&mut Player, &mut World) -> R,
    ) -> Option<R> {
        let index = self.local_player_index?;
        self.with_player_mut(index, f)
    }

    pub fn set_player(&mut self, index: usize, player: Option<Player>) -> CoreResult<()> {
        let slot = self
            .players
            .get_mut(index)
            .ok_or_else(|| raise("invalid player index"))?;
        *slot = player;
        self.emit_player_object_set(index as i32);
        Ok(())
    }

    pub fn local_player_index(&self) -> Option<usize> {
        self.local_player_index
    }

    pub fn set_local_player_index(&mut self, index: Option<usize>) {
        self.local_player_index = index;
    }

    pub fn get_local_player(&self) -> Option<&Player> {
        self.local_player_index.and_then(|i| self.get_player(i))
    }

    pub fn get_local_player_mut(&mut self) -> Option<&mut Player> {
        match self.local_player_index {
            Some(i) => self.get_player_mut(i),
            None => None,
        }
    }

    pub fn player_persistent(&self, index: usize) -> Option<&PlayerPersistent> {
        self.player_persistents.get(index)
    }

    pub fn player_persistent_mut(&mut self, index: usize) -> Option<&mut PlayerPersistent> {
        self.player_persistents.get_mut(index)
    }

    pub fn grenades(&self) -> &[Grenade] {
        &self.grenades
    }

    pub fn add_grenade(&mut self, grenade: Grenade) {
        self.grenades.push(grenade);
    }

    /// Schedules a block for regeneration in ten seconds.
    pub fn mark_block_for_regeneration(&mut self, block: IntVector3) {
        self.unmark_block_for_regeneration(block);

        let key = ((self.time + 10.0).to_bits(), self.regeneration_sequence);
        self.regeneration_sequence = self.regeneration_sequence.wrapping_add(1);

        self.block_regeneration_queue.insert(key, block);
        self.block_regeneration_queue_map.insert(block, key);
    }

    pub fn unmark_block_for_regeneration(&mut self, block: IntVector3) {
        if let Some(key) = self.block_regeneration_queue_map.remove(&block) {
            self.block_regeneration_queue.remove(&key);
        }
    }

    /// Size of a renderer chunk in blocks along each axis.
    pub const CHUNK_SIZE: i32 = 16;

    /// Marks the chunk containing `block` as needing a mesh rebuild.
    ///
    /// The renderer can call [`Self::take_dirty_chunks`] once per frame.
    pub fn mark_block_dirty(&mut self, block: IntVector3) {
        self.dirty_chunks.insert((
            block.x.div_euclid(Self::CHUNK_SIZE),
            block.y.div_euclid(Self::CHUNK_SIZE),
            block.z.div_euclid(Self::CHUNK_SIZE),
        ));
    }

    /// Drains the dirty chunk set in a deterministic order.
    pub fn take_dirty_chunks(&mut self) -> Vec<(i32, i32, i32)> {
        let mut chunks: Vec<(i32, i32, i32)> = self.dirty_chunks.drain().collect();
        chunks.sort_unstable();
        chunks
    }

    pub fn dirty_chunk_count(&self) -> usize {
        self.dirty_chunks.len()
    }

    /// Advances the whole simulation by one step.
    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        self.apply_block_actions()?;

        for index in 0..self.players.len() {
            if let Some(mut player) = self.players[index].take() {
                let result = player.update(self, dt);
                self.players[index] = Some(player);
                result?;
            }
        }

        loop {
            let Some((&key, &block)) = self.block_regeneration_queue.iter().next() else {
                break;
            };
            let when = f32::from_bits(key.0);
            if when > self.time {
                break;
            }

            let mut regenerated = false;
            if let Some(map) = self.map.as_mut() {
                if block.x >= 0
                    && block.y >= 0
                    && block.z >= 0
                    && block.x < map.width() as i32
                    && block.y < map.height() as i32
                    && block.z < map.depth() as i32
                    && map.is_solid(block.x, block.y, block.z)
                {
                    let color = map.get_color(block.x, block.y, block.z);
                    let health = 100u32;
                    let color = (color & 0x00ff_ffff) | (health << 24);
                    map.set(block.x, block.y, block.z, true, color, false);
                    regenerated = true;
                }
            }
            if regenerated {
                self.mark_block_dirty(block);
            }

            self.block_regeneration_queue.remove(&key);
            self.block_regeneration_queue_map.remove(&block);
        }

        let grenades = std::mem::take(&mut self.grenades);
        let mut survivors = Vec::with_capacity(grenades.len());
        let mut result = Ok(());
        for mut grenade in grenades {
            match grenade.update(self, dt) {
                Ok(true) => {}
                Ok(false) => survivors.push(grenade),
                Err(e) => {
                    survivors.push(grenade);
                    result = Err(e);
                    break;
                }
            }
        }
        self.grenades = survivors;
        result?;

        self.time += dt;
        Ok(())
    }

    /// `World::CreateBlock`: records (or replaces) a block creation.
    pub fn create_block(&mut self, pos: IntVector3, color: IntVector3) {
        let cell = CellPos::from(pos);
        self.destroyed_blocks.remove(&cell);
        self.created_blocks.insert(cell, color);
    }

    /// `World::DestroyBlock`: records block destruction.
    ///
    /// A single-cell destruction is allowed to remove the land at the water
    /// level; a multi-cell destruction (weapon, grenade) is not.
    pub fn destroy_block(&mut self, pos: &[IntVector3]) -> CoreResult<()> {
        let map = self.map.as_ref().ok_or_else(no_map)?;
        let allow_to_destroy_land = pos.len() == 1;
        let limit = if allow_to_destroy_land { 63 } else { 62 };

        for &p in pos {
            if p.z >= limit
                || p.z < 0
                || p.x < 0
                || p.y < 0
                || p.x >= map.width() as i32
                || p.y >= map.height() as i32
            {
                continue;
            }

            let cell = CellPos::from(p);
            self.created_blocks.remove(&cell);
            self.destroyed_blocks.insert(cell);
        }
        Ok(())
    }

    /// `World::ApplyBlockActions`: materializes pending block changes and lets
    /// disconnected blocks fall.
    pub fn apply_block_actions(&mut self) -> CoreResult<()> {
        if self.map.is_none() {
            if self.created_blocks.is_empty() && self.destroyed_blocks.is_empty() {
                return Ok(());
            }
            return Err(no_map());
        }

        let mut map = self.map.take().ok_or_else(no_map)?;

        let creations: Vec<(CellPos, IntVector3)> = self.created_blocks.drain().collect();
        let (width, height, depth) = (map.width() as i32, map.height() as i32, map.depth() as i32);
        for (cell, color) in creations {
            let (x, y, z) = (cell.x as i32, cell.y as i32, cell.z as i32);
            // The original asserts on out-of-range coordinates. Reject them
            // here instead of indexing out of bounds.
            if x < 0 || y < 0 || z < 0 || x >= width || y >= height || z >= depth {
                continue;
            }
            self.mark_block_dirty(IntVector3::make(x, y, z));
            let color = color_from_int_vector(color);
            if map.is_solid(x, y, z) {
                map.set(x, y, z, true, color, false);
                continue;
            }
            if let Some(wrapper) = self.map_wrapper.as_mut() {
                wrapper.add_block(&mut map, x, y, z, color);
            } else {
                map.set(x, y, z, true, color, false);
            }
        }

        let mut cells: Vec<CellPos> = self
            .destroyed_blocks
            .drain()
            .filter(|cell| map.is_solid(cell.x as i32, cell.y as i32, cell.z as i32))
            .collect();

        for cell in &cells {
            self.mark_block_dirty(IntVector3::from(*cell));
        }

        if !cells.is_empty() {
            let floating = if let Some(wrapper) = self.map_wrapper.as_mut() {
                wrapper.remove_blocks(&mut map, &cells)
            } else {
                Vec::new()
            };

            cells = floating;

            for cluster in clusterize_blocks(&cells) {
                let mut cells2 = Vec::with_capacity(cluster.len());
                for p in cluster {
                    map.set(p.x as i32, p.y as i32, p.z as i32, false, 0, false);
                    self.mark_block_dirty(IntVector3::from(p));
                    cells2.push(IntVector3::from(p));
                }
                self.emit_blocks_fell(cells2);
            }
        }

        self.map = Some(map);
        Ok(())
    }

    /// `World::CubeLine`: the list of cells in the 3D line from `v1` to `v2`.
    pub fn cube_line(
        &self,
        v1: IntVector3,
        v2: IntVector3,
        max_length: i32,
    ) -> CoreResult<Vec<IntVector3>> {
        let map = self.map.as_ref().ok_or_else(no_map)?;

        let mut c = v1;
        let d = v2 - v1;
        let (ixi, iyi, izi): (i64, i64, i64);
        let (mut dx, mut dy, mut dz): (i64, i64, i64);
        let (dxi, dyi, dzi): (i64, i64, i64);
        let mut ret = Vec::new();

        let vsid = map.width() as i64;
        debug_assert_eq!(map.width(), map.height());
        let max_z_dim = map.depth() as i64;

        ixi = if d.x < 0 { -1 } else { 1 };
        iyi = if d.y < 0 { -1 } else { 1 };
        izi = if d.z < 0 { -1 } else { 1 };

        if d.x.abs() >= d.y.abs() && d.x.abs() >= d.z.abs() {
            dxi = 1024;
            dx = 512;
            dyi = if d.y == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.x as i64 * 1024 / d.y as i64).abs()
            };
            dy = dyi / 2;
            dzi = if d.z == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.x as i64 * 1024 / d.z as i64).abs()
            };
            dz = dzi / 2;
        } else if d.y.abs() >= d.z.abs() {
            dyi = 1024;
            dy = 512;
            dxi = if d.x == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.y as i64 * 1024 / d.x as i64).abs()
            };
            dx = dxi / 2;
            dzi = if d.z == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.y as i64 * 1024 / d.z as i64).abs()
            };
            dz = dzi / 2;
        } else {
            dzi = 1024;
            dz = 512;
            dxi = if d.x == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.z as i64 * 1024 / d.x as i64).abs()
            };
            dx = dxi / 2;
            dyi = if d.y == 0 {
                0x3fff_ffff / vsid
            } else {
                (d.z as i64 * 1024 / d.y as i64).abs()
            };
            dy = dyi / 2;
        }
        if ixi >= 0 {
            dx = dxi - dx;
        }
        if iyi >= 0 {
            dy = dyi - dy;
        }
        if izi >= 0 {
            dz = dzi - dz;
        }

        loop {
            ret.push(c);

            if ret.len() == max_length as usize {
                break;
            }

            if c.x == v2.x && c.y == v2.y && c.z == v2.z {
                break;
            }

            if dz <= dx && dz <= dy {
                c.z += izi as i32;
                if c.z < 0 || c.z >= max_z_dim as i32 {
                    break;
                }
                dz += dzi;
            } else if dx < dy {
                c.x += ixi as i32;
                if (c.x as i64 as u64) >= vsid as u64 {
                    break;
                }
                dx += dxi;
            } else {
                c.y += iyi as i32;
                if (c.y as i64 as u64) >= vsid as u64 {
                    break;
                }
                dy += dyi;
            }
        }

        Ok(ret)
    }

    /// `World::WeaponRayCast`: casts against every alive, non-spectator player
    /// and the map.
    pub fn weapon_ray_cast(
        &self,
        start_pos: Vector3,
        dir: Vector3,
        exclude_player_id: Option<i32>,
    ) -> CoreResult<WeaponRayCastResult> {
        let map = self.map.as_ref().ok_or_else(no_map)?;

        let mut result = WeaponRayCastResult::default();
        let mut hit_player: Option<usize> = None;
        let mut hit_player_distance = 0.0f32;
        let mut hit_flag = HitTag::NONE;

        for i in 0..self.players.len() {
            let Some(p) = self.players[i].as_ref() else {
                continue;
            };
            if exclude_player_id == Some(i as i32) {
                continue;
            }
            if p.team_id() >= 2 || !p.is_alive() {
                continue;
            }
            if !p.ray_cast_approx(start_pos, dir) {
                continue;
            }

            let hb = p.get_hit_boxes();

            if let Some(hit_pos) = hb.head.ray_cast(start_pos, dir) {
                let dist = (hit_pos - start_pos).length();
                if hit_player.is_none() || dist < hit_player_distance {
                    if hit_player != Some(i) {
                        hit_player = Some(i);
                        hit_flag = HitTag::NONE;
                    }
                    hit_player_distance = dist;
                    hit_flag |= HitTag::HEAD;
                }
            }
            if let Some(hit_pos) = hb.torso.ray_cast(start_pos, dir) {
                let dist = (hit_pos - start_pos).length();
                if hit_player.is_none() || dist < hit_player_distance {
                    if hit_player != Some(i) {
                        hit_player = Some(i);
                        hit_flag = HitTag::NONE;
                    }
                    hit_player_distance = dist;
                    hit_flag |= HitTag::TORSO;
                }
            }
            for j in 0..3 {
                if let Some(hit_pos) = hb.limbs[j].ray_cast(start_pos, dir) {
                    let dist = (hit_pos - start_pos).length();
                    if hit_player.is_none() || dist < hit_player_distance {
                        if hit_player != Some(i) {
                            hit_player = Some(i);
                            hit_flag = HitTag::NONE;
                        }
                        hit_player_distance = dist;
                        if j == 2 {
                            hit_flag |= HitTag::ARMS;
                        } else {
                            hit_flag |= HitTag::LEGS;
                        }
                    }
                }
            }
        }

        let res2 = map.cast_ray2(start_pos, dir, 256);

        if res2.hit
            && (hit_player.is_none() || (res2.hit_pos - start_pos).length() < hit_player_distance)
        {
            result.hit = true;
            result.start_solid = res2.start_solid;
            result.hit_flag = HitTag::NONE;
            result.block_pos = res2.hit_block;
            result.hit_pos = res2.hit_pos;
        } else if let Some(index) = hit_player {
            result.hit = true;
            result.start_solid = false;
            result.player_id = Some(index as i32);
            result.hit_pos = start_pos + dir * hit_player_distance;
            result.hit_flag = hit_flag;
        } else {
            result.hit = false;
        }

        Ok(result)
    }

    // -----------------------------------------------------------------
    // Listener events
    // -----------------------------------------------------------------

    pub(crate) fn emit_player_object_set(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_object_set(player_id);
        }
    }
    pub(crate) fn emit_player_made_footstep(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_made_footstep(player_id);
        }
    }
    pub(crate) fn emit_player_jumped(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_jumped(player_id);
        }
    }
    pub(crate) fn emit_player_landed(&mut self, player_id: i32, hurt: bool) {
        if let Some(l) = self.listener.as_mut() {
            l.player_landed(player_id, hurt);
        }
    }
    pub(crate) fn emit_player_fired_weapon(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_fired_weapon(player_id);
        }
    }
    pub(crate) fn emit_player_dry_fired_weapon(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_dry_fired_weapon(player_id);
        }
    }
    pub(crate) fn emit_player_reloading_weapon(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_reloading_weapon(player_id);
        }
    }
    pub(crate) fn emit_player_reloaded_weapon(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_reloaded_weapon(player_id);
        }
    }
    pub(crate) fn emit_player_changed_tool(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_changed_tool(player_id);
        }
    }
    pub(crate) fn emit_player_threw_grenade(&mut self, player_id: i32, grenade: Option<&Grenade>) {
        if let Some(l) = self.listener.as_mut() {
            l.player_threw_grenade(player_id, grenade);
        }
    }
    pub(crate) fn emit_player_missed_spade(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_missed_spade(player_id);
        }
    }
    pub(crate) fn emit_player_hit_block_with_spade(
        &mut self,
        player_id: i32,
        hit_pos: Vector3,
        block_pos: IntVector3,
        normal: IntVector3,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.player_hit_block_with_spade(player_id, hit_pos, block_pos, normal);
        }
    }
    pub(crate) fn emit_player_killed_player(
        &mut self,
        killer_id: i32,
        victim_id: i32,
        kill_type: KillType,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.player_killed_player(killer_id, victim_id, kill_type);
        }
    }
    pub(crate) fn emit_player_restocked(&mut self, player_id: i32) {
        if let Some(l) = self.listener.as_mut() {
            l.player_restocked(player_id);
        }
    }
    pub(crate) fn emit_bullet_hit_player(
        &mut self,
        hurt_player_id: i32,
        hit_type: HitType,
        hit_pos: Vector3,
        by_player_id: i32,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.bullet_hit_player(hurt_player_id, hit_type, hit_pos, by_player_id);
        }
    }
    pub(crate) fn emit_bullet_hit_block(
        &mut self,
        hit_pos: Vector3,
        block_pos: IntVector3,
        normal: IntVector3,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.bullet_hit_block(hit_pos, block_pos, normal);
        }
    }
    pub(crate) fn emit_add_bullet_tracer(
        &mut self,
        player_id: i32,
        muzzle_pos: Vector3,
        hit_pos: Vector3,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.add_bullet_tracer(player_id, muzzle_pos, hit_pos);
        }
    }
    pub(crate) fn emit_grenade_exploded(&mut self, grenade: &Grenade) {
        if let Some(l) = self.listener.as_mut() {
            l.grenade_exploded(grenade);
        }
    }
    pub(crate) fn emit_grenade_bounced(&mut self, grenade: &Grenade) {
        if let Some(l) = self.listener.as_mut() {
            l.grenade_bounced(grenade);
        }
    }
    pub(crate) fn emit_grenade_dropped_into_water(&mut self, grenade: &Grenade) {
        if let Some(l) = self.listener.as_mut() {
            l.grenade_dropped_into_water(grenade);
        }
    }
    pub(crate) fn emit_blocks_fell(&mut self, blocks: Vec<IntVector3>) {
        if let Some(l) = self.listener.as_mut() {
            l.blocks_fell(blocks);
        }
    }
    pub(crate) fn emit_local_player_pulled_grenade_pin(&mut self) {
        if let Some(l) = self.listener.as_mut() {
            l.local_player_pulled_grenade_pin();
        }
    }
    pub(crate) fn emit_local_player_block_action(
        &mut self,
        position: IntVector3,
        action: BlockActionType,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.local_player_block_action(position, action);
        }
    }
    pub(crate) fn emit_local_player_created_line_block(
        &mut self,
        start: IntVector3,
        end: IntVector3,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.local_player_created_line_block(start, end);
        }
    }
    pub(crate) fn emit_local_player_hurt(
        &mut self,
        hurt_type: HurtType,
        source_given: bool,
        source: Vector3,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.local_player_hurt(hurt_type, source_given, source);
        }
    }
    pub(crate) fn emit_local_player_build_error(
        &mut self,
        reason: crate::listener::BuildFailureReason,
    ) {
        if let Some(l) = self.listener.as_mut() {
            l.local_player_build_error(reason);
        }
    }
}

fn color_from_int_vector(color: IntVector3) -> u32 {
    (color.x | (color.y << 8) | (color.z << 16)) as u32 | (100u32 << 24)
}

/// `World.cpp::ClusterizeBlocks`.
fn clusterize_blocks(blocks: &[CellPos]) -> Vec<Vec<CellPos>> {
    let mut block_map: HashMap<CellPos, bool> = blocks.iter().map(|&block| (block, true)).collect();
    let mut ret: Vec<Vec<CellPos>> = Vec::with_capacity(64);
    let mut queue: VecDeque<CellPos> = VecDeque::new();

    let keys: Vec<CellPos> = block_map.keys().copied().collect();
    for key in keys {
        if !block_map.get(&key).copied().unwrap_or(false) {
            continue;
        }

        queue.push_back(key);
        let mut out_blocks: Vec<CellPos> = Vec::new();

        while let Some(pos) = queue.pop_front() {
            let active = match block_map.get_mut(&pos) {
                Some(active) => {
                    if *active {
                        *active = false;
                        true
                    } else {
                        false
                    }
                }
                None => false,
            };
            if !active {
                continue;
            }

            out_blocks.push(pos);

            let neighbors = [
                CellPos::new(pos.x as i32 - 1, pos.y as i32, pos.z as i32),
                CellPos::new(pos.x as i32 + 1, pos.y as i32, pos.z as i32),
                CellPos::new(pos.x as i32, pos.y as i32 - 1, pos.z as i32),
                CellPos::new(pos.x as i32, pos.y as i32 + 1, pos.z as i32),
                CellPos::new(pos.x as i32, pos.y as i32, pos.z as i32 - 1),
                CellPos::new(pos.x as i32, pos.y as i32, pos.z as i32 + 1),
            ];
            for neighbor in neighbors {
                if block_map.get(&neighbor).copied().unwrap_or(false) {
                    queue.push_back(neighbor);
                }
            }
        }

        debug_assert!(!out_blocks.is_empty());
        ret.push(out_blocks);
    }

    ret
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::WeaponType;
    use crate::player::{Player, ToolType};

    fn world_with_map() -> World {
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(GameMap::new()));
        world
    }

    fn add_column(map: &mut GameMap) {
        // A column rooted at the z = 62 layer, which the connectivity wrapper
        // treats as attached to the bottom of the map.
        for z in 58..=62 {
            map.set(100, 100, z, true, 0x64_00ff00, true);
        }
    }

    #[test]
    fn advance_updates_players_and_time() {
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(GameMap::new()));
        let player = Player::new(
            &world,
            0,
            WeaponType::Rifle,
            0,
            Vector3::make(10.5, 10.5, -3.0),
            IntVector3::default(),
        )
        .unwrap();
        world.set_player(0, Some(player)).unwrap();

        world.advance(0.1).unwrap();
        assert!((world.get_time() - 0.1).abs() < 1.0e-6);
        // The player slots are taken out while updating; they must be put back.
        let player = world.get_player(0).unwrap();
        assert!(player.position().z > -3.0);
    }

    #[test]
    fn create_and_destroy_blocks() {
        let mut map = GameMap::new();
        add_column(&mut map);
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(map));

        // Creating a block on top of the column.
        world.create_block(
            IntVector3::make(100, 100, 57),
            IntVector3::make(200, 100, 50),
        );
        world.advance(0.0).unwrap();
        assert!(world.map().unwrap().is_solid(100, 100, 57));
        assert_eq!(world.map().unwrap().get_color(100, 100, 57) >> 24, 100);
        assert!(!world.take_dirty_chunks().is_empty());

        // Destroying the supporting block makes the two blocks above fall.
        world
            .destroy_block(&[IntVector3::make(100, 100, 58)])
            .unwrap();
        world.advance(0.0).unwrap();
        assert!(!world.map().unwrap().is_solid(100, 100, 58));
        assert!(!world.map().unwrap().is_solid(100, 100, 57));
        assert!(world.map().unwrap().is_solid(100, 100, 59));
        assert!(!world.take_dirty_chunks().is_empty());
    }

    #[test]
    fn destroy_block_respects_water_level() {
        let mut world = world_with_map();
        {
            let map = world.map_mut().unwrap();
            map.set(1, 1, 62, true, 0x64_00ff00, true);
            map.set(2, 2, 62, true, 0x64_00ff00, true);
            map.set(3, 3, 62, true, 0x64_00ff00, true);
        }

        // A single cell may be removed at z = 62.
        world.destroy_block(&[IntVector3::make(1, 1, 62)]).unwrap();
        world.advance(0.0).unwrap();
        assert!(!world.map().unwrap().is_solid(1, 1, 62));

        // Multi-cell destruction is limited to z < 62.
        world
            .destroy_block(&[IntVector3::make(2, 2, 62), IntVector3::make(3, 3, 62)])
            .unwrap();
        world.advance(0.0).unwrap();
        assert!(world.map().unwrap().is_solid(2, 2, 62));
        assert!(world.map().unwrap().is_solid(3, 3, 62));
    }

    #[test]
    fn blocks_regenerate_after_ten_seconds() {
        let mut world = world_with_map();
        let block = IntVector3::make(10, 10, 0);
        let map = world.map_mut().unwrap();
        let color = map.get_color(10, 10, 0);
        map.set(
            10,
            10,
            0,
            true,
            (color & 0x00ff_ffff) | (10u32 << 24),
            false,
        );

        world.mark_block_for_regeneration(block);
        world.advance(5.0).unwrap();
        assert_eq!(world.map().unwrap().get_color(10, 10, 0) >> 24, 10);
        world.advance(5.0).unwrap();
        world.advance(0.0).unwrap();
        assert_eq!(world.map().unwrap().get_color(10, 10, 0) >> 24, 100);
    }

    #[test]
    fn mark_for_regeneration_handles_duplicates() {
        let mut world = world_with_map();
        let block = IntVector3::make(11, 11, 0);
        world.mark_block_for_regeneration(block);
        world.mark_block_for_regeneration(block);
        assert_eq!(world.block_regeneration_queue.len(), 1);
        world.unmark_block_for_regeneration(block);
        assert!(world.block_regeneration_queue.is_empty());
    }

    #[test]
    fn cube_line_is_inclusive_and_respects_the_limit() {
        let world = world_with_map();
        let line = world
            .cube_line(IntVector3::make(0, 0, 10), IntVector3::make(10, 0, 10), 256)
            .unwrap();
        assert_eq!(line.len(), 11);
        assert_eq!(line.first(), Some(&IntVector3::make(0, 0, 10)));
        assert_eq!(line.last(), Some(&IntVector3::make(10, 0, 10)));

        let limited = world
            .cube_line(IntVector3::make(0, 0, 10), IntVector3::make(10, 0, 10), 5)
            .unwrap();
        assert_eq!(limited.len(), 5);
        assert_eq!(limited[4], IntVector3::make(4, 0, 10));

        let diagonal = world
            .cube_line(IntVector3::make(0, 0, 10), IntVector3::make(3, 3, 10), 256)
            .unwrap();
        // With two equal major axes the original algorithm steps y first and
        // then x, so the line is an L rather than a four-cell diagonal.
        assert_eq!(diagonal.len(), 7);
        assert_eq!(diagonal.last(), Some(&IntVector3::make(3, 3, 10)));
    }

    #[test]
    fn weapon_ray_cast_hits_the_map() {
        let world = world_with_map();
        let result = world
            .weapon_ray_cast(
                Vector3::make(30.5, 30.5, -5.0),
                Vector3::make(0.0, 0.0, 1.0),
                None,
            )
            .unwrap();
        assert!(result.hit);
        assert!(result.player_id.is_none());
        assert_eq!(result.block_pos, IntVector3::make(30, 30, 0));
        assert_eq!(result.hit_flag, HitTag::NONE);
    }

    #[test]
    fn weapon_ray_cast_hits_a_player_torso() {
        let mut world = world_with_map();
        let mut player = Player::new(
            &world,
            0,
            WeaponType::Rifle,
            0,
            Vector3::make(40.5, 40.5, -2.25),
            IntVector3::make(255, 255, 255),
        )
        .unwrap();
        player.set_position(Vector3::make(40.5, 40.5, -2.25));
        let hb = player.get_hit_boxes();
        let torso_center = hb.torso.get_bounding_aabb();
        let center = (torso_center.min + torso_center.max) * 0.5;

        world.set_player(0, Some(player)).unwrap();

        let start = Vector3::make(center.x - 5.0, center.y, center.z);
        let result = world
            .weapon_ray_cast(start, Vector3::make(1.0, 0.0, 0.0), Some(0))
            .unwrap();
        // Excluding the shooter must skip the player entirely.
        assert!(result.player_id.is_none());

        let result = world
            .weapon_ray_cast(start, Vector3::make(1.0, 0.0, 0.0), None)
            .unwrap();
        assert!(result.hit);
        assert_eq!(result.player_id, Some(0));
        assert!(result.hit_flag.0 & HitTag::TORSO.0 != 0);
    }

    #[test]
    fn out_of_range_block_creation_is_ignored() {
        let mut world = world_with_map();
        world.create_block(IntVector3::make(-1, 0, 0), IntVector3::make(1, 1, 1));
        world.create_block(IntVector3::make(9999, 0, 0), IntVector3::make(1, 1, 1));
        world.create_block(IntVector3::make(0, 0, 200), IntVector3::make(1, 1, 1));
        world.advance(0.0).unwrap();
        assert!(world.take_dirty_chunks().is_empty());
    }

    #[test]
    fn set_player_rejects_out_of_range_indices() {
        let mut world = world_with_map();
        assert!(world.set_player(NUM_PLAYER_SLOTS, None).is_err());
        assert!(world.set_player(0, None).is_ok());
    }

    #[test]
    fn spectator_team_color_is_the_third_team() {
        let mut world = world_with_map();
        world.get_team_mut(0).color = IntVector3::make(1, 2, 3);
        world.get_team_mut(1).color = IntVector3::make(4, 5, 6);
        world.get_team_mut(2).color = IntVector3::make(7, 8, 9);
        assert_eq!(world.get_team(0).color, IntVector3::make(1, 2, 3));
        assert_eq!(world.get_team(1).color, IntVector3::make(4, 5, 6));
        assert_eq!(world.get_team(2).color, IntVector3::make(7, 8, 9));
        assert_eq!(world.get_team(-1).color, IntVector3::make(7, 8, 9));
        assert_eq!(world.get_team(42).color, IntVector3::make(7, 8, 9));
    }

    #[test]
    fn player_tool_defaults_to_weapon() {
        let world = world_with_map();
        let player = Player::new(
            &world,
            0,
            WeaponType::Rifle,
            0,
            Vector3::zero(),
            IntVector3::default(),
        )
        .unwrap();
        assert_eq!(player.tool(), ToolType::Weapon);
    }
}
