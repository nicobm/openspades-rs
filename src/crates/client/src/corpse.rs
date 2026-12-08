//! Port of `Sources/Client/Corpse.h` / `Corpse.cpp`.
//!
//! The corpse is a nine-node ragdoll driven by distance springs, angle springs
//! and per-node voxel collisions. The original renders the nodes as player
//! models and uses the map ray cast for the extra line collision pass. This
//! port keeps the simulation, exposes the node positions, an orientation
//! frame and hit boxes for the renderer/hit detection, and leaves the model
//! rendering out. The line-collision pass is omitted because [`MapClip`] only
//! exposes solidity; box collisions still keep the nodes out of the terrain.

use osp_core::math::{AABB3, Matrix4, Vector3, sample_random_float};
use std::f32::consts::PI;

use crate::local_entity::MapClip;

pub const NODE_COUNT: usize = 9;
pub const CORPSE_GRAVITY: f32 = 32.0;
/// Above this height nodes float in the water layer instead of falling.
pub const CORPSE_WATER_LEVEL: f32 = 63.0;
/// The original corpse lives until the scene is torn down.
pub const DEFAULT_LIFETIME: f32 = f32::INFINITY;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum NodeType {
    /// Torso corner in clockwise order seen from the front.
    Torso1 = 0,
    Torso2 = 1,
    Torso3 = 2,
    Torso4 = 3,
    Arm1 = 4,
    Arm2 = 5,
    Leg1 = 6,
    Leg2 = 7,
    Head = 8,
}

impl NodeType {
    pub const ALL: [NodeType; NODE_COUNT] = [
        NodeType::Torso1,
        NodeType::Torso2,
        NodeType::Torso3,
        NodeType::Torso4,
        NodeType::Arm1,
        NodeType::Arm2,
        NodeType::Leg1,
        NodeType::Leg2,
        NodeType::Head,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub position: Vector3,
    pub velocity: Vector3,
    pub last_position: Vector3,
    pub last_force: Vector3,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            position: Vector3::zero(),
            velocity: Vector3::zero(),
            last_position: Vector3::zero(),
            last_force: Vector3::zero(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Edge {
    node1: Option<NodeType>,
    node2: Option<NodeType>,
    last_vel_diff: Vector3,
    vel_diff: Vector3,
}

#[derive(Debug, Clone)]
pub struct Corpse {
    color: Vector3,
    player_id: i32,
    nodes: [Node; NODE_COUNT],
    edges: [Edge; 8],
    lifetime: f32,
    age: f32,
}

impl Corpse {
    /// Builds the ragdoll from a player state. `origin` is the player's
    /// position, `front` the facing direction and `crouch` the crouch input;
    /// the node layout mirrors the original constructor.
    pub fn new(
        player_id: i32,
        color: Vector3,
        origin: Vector3,
        front: Vector3,
        crouch: bool,
    ) -> Self {
        let mut corpse = Self {
            color,
            player_id,
            nodes: [Node::default(); NODE_COUNT],
            edges: [Edge::default(); 8],
            lifetime: DEFAULT_LIFETIME,
            age: 0.0,
        };

        let yaw = front.y.atan2(front.x) + PI * 0.5;
        let lower = Matrix4::translate(origin) * Matrix4::rotate(Vector3::make(0.0, 0.0, 1.0), yaw);

        if crouch {
            let lower = lower * Matrix4::translate_xyz(0.0, 0.0, -0.4);
            let torso = lower * Matrix4::translate_xyz(0.0, 0.0, -0.3);

            corpse.set_node(NodeType::Torso1, point(torso, 0.4, -0.15, 0.1));
            corpse.set_node(NodeType::Torso2, point(torso, -0.4, -0.15, 0.1));
            corpse.set_node(NodeType::Torso3, point(torso, -0.4, 0.8, 0.7));
            corpse.set_node(NodeType::Torso4, point(torso, 0.4, 0.8, 0.7));

            corpse.set_node(NodeType::Leg1, point(lower, -0.4, 0.1, 1.0));
            corpse.set_node(NodeType::Leg2, point(lower, 0.4, 0.1, 1.0));

            corpse.set_node(NodeType::Arm1, point(torso, 0.2, -0.4, 0.2));
            corpse.set_node(NodeType::Arm2, point(torso, -0.2, -0.4, 0.2));
        } else {
            let torso = lower * Matrix4::translate_xyz(0.0, 0.0, -1.1);

            corpse.set_node(NodeType::Torso1, point(torso, 0.4, 0.0, 0.1));
            corpse.set_node(NodeType::Torso2, point(torso, -0.4, 0.0, 0.1));
            corpse.set_node(NodeType::Torso3, point(torso, -0.4, 0.0, 1.0));
            corpse.set_node(NodeType::Torso4, point(torso, 0.4, 0.0, 1.0));

            corpse.set_node(NodeType::Leg1, point(lower, -0.4, 0.0, 1.0));
            corpse.set_node(NodeType::Leg2, point(lower, 0.4, 0.0, 1.0));

            corpse.set_node(NodeType::Arm1, point(torso, 0.2, -0.4, 0.2));
            corpse.set_node(NodeType::Arm2, point(torso, -0.2, -0.4, 0.2));
        }

        let head = (corpse.nodes[NodeType::Torso1.index()].position
            + corpse.nodes[NodeType::Torso2.index()].position)
            * 0.5
            + Vector3::make(0.0, 0.0, -0.6);
        corpse.set_node(NodeType::Head, head);

        corpse
    }

    fn set_node(&mut self, node: NodeType, position: Vector3) {
        // The original injects a small random sideways velocity so the body
        // flops instead of collapsing perfectly straight.
        let vx = (sample_random_float() - sample_random_float()) * 2.0;
        let vy = (sample_random_float() - sample_random_float()) * 2.0;
        self.nodes[node.index()] = Node {
            position,
            velocity: Vector3::make(vx, vy, 0.0),
            last_position: position,
            last_force: Vector3::zero(),
        };
    }

    pub fn player_id(&self) -> i32 {
        self.player_id
    }

    pub fn color(&self) -> Vector3 {
        self.color
    }

    pub fn node(&self, node: NodeType) -> Vector3 {
        self.nodes[node.index()].position
    }

    pub fn node_velocity(&self, node: NodeType) -> Vector3 {
        self.nodes[node.index()].velocity
    }

    /// Average of all nodes, as `Corpse::GetCenter`.
    pub fn center(&self) -> Vector3 {
        let mut sum = Vector3::zero();
        for node in &self.nodes {
            sum += node.position;
        }
        sum * (1.0 / NODE_COUNT as f32)
    }

    /// World-space position of the corpse.
    pub fn position(&self) -> Vector3 {
        self.center()
    }

    /// Torso orientation frame, derived from the four torso nodes the same way
    /// the renderer derived the torso matrix.
    pub fn orientation(&self) -> Matrix4 {
        let t1 = self.nodes[NodeType::Torso1.index()].position;
        let t2 = self.nodes[NodeType::Torso2.index()].position;
        let t3 = self.nodes[NodeType::Torso3.index()].position;
        let t4 = self.nodes[NodeType::Torso4.index()].position;

        let x = (((t1 - t2) + (t4 - t3)) * 0.5).normalize();
        let y = (((t4 + t3) - (t1 + t2)) * 0.5).normalize();
        let z = Vector3::cross(x, y).normalize();
        let y = Vector3::cross(z, x).normalize();
        Matrix4::from_axis(x, y, z, self.center())
    }

    /// Axis-aligned boxes around every ragdoll node, for hit detection.
    pub fn hit_boxes(&self) -> [AABB3; NODE_COUNT] {
        NodeType::ALL.map(|node| {
            let center = self.nodes[node.index()].position;
            let radius = match node {
                NodeType::Head => 0.3,
                NodeType::Torso1 | NodeType::Torso2 | NodeType::Torso3 | NodeType::Torso4 => 0.35,
                NodeType::Arm1 | NodeType::Arm2 | NodeType::Leg1 | NodeType::Leg2 => 0.2,
            };
            let extent = Vector3::make(radius, radius, radius);
            AABB3::new(center - extent, center + extent)
        })
    }

    pub fn lifetime(&self) -> f32 {
        self.lifetime
    }

    /// Sets the lifetime. The default is infinite, matching the original
    /// corpse that lives as long as the scene.
    pub fn set_lifetime(&mut self, lifetime: f32) {
        self.lifetime = lifetime;
    }

    pub fn age(&self) -> f32 {
        self.age
    }

    pub fn add_impulse(&mut self, impulse: Vector3) {
        for node in &mut self.nodes {
            node.velocity += impulse;
        }
    }

    /// Advances the ragdoll and returns `false` once its lifetime elapsed.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        self.age += dt;
        if self.age > self.lifetime {
            return false;
        }

        let (damp, damp2) = if dt > 0.0 {
            (0.9f32.powf(dt), 0.371f32.powf(dt))
        } else {
            (1.0, 1.0)
        };

        for i in 0..NODE_COUNT {
            let mut node = self.nodes[i];
            let old_pos = node.last_position;
            node.position += node.velocity * dt;

            if node.position.z > CORPSE_WATER_LEVEL {
                // Buoyancy in the water layer.
                node.velocity.z -= dt * 6.0;
                node.velocity *= damp;
            } else {
                node.velocity.z += dt * CORPSE_GRAVITY;
                node.velocity.z *= damp2;
            }

            if !map.clip_box_point(old_pos) {
                if map.clip_box_point(Vector3::make(node.position.x, old_pos.y, old_pos.z)) {
                    node.velocity.x = -node.velocity.x * 0.2;
                    if node.velocity.x.abs() < 0.3 {
                        node.velocity.x = 0.0;
                    }
                    node.position.x = old_pos.x;

                    node.velocity.y *= 0.5;
                    node.velocity.z *= 0.5;
                }

                if map.clip_box_point(Vector3::make(node.position.x, node.position.y, old_pos.z)) {
                    node.velocity.y = -node.velocity.y * 0.2;
                    if node.velocity.y.abs() < 0.3 {
                        node.velocity.y = 0.0;
                    }
                    node.position.y = old_pos.y;

                    node.velocity.x *= 0.5;
                    node.velocity.z *= 0.5;
                }

                if map.clip_box_point(node.position) {
                    node.velocity.z = -node.velocity.z * 0.2;
                    if node.velocity.z.abs() < 0.3 {
                        node.velocity.z = 0.0;
                    }
                    node.position.z = old_pos.z;

                    node.velocity.x *= 0.5;
                    node.velocity.y *= 0.5;
                }
            }

            node.last_position = node.position;
            node.last_force = node.velocity;
            self.nodes[i] = node;
        }

        self.apply_constraint(dt);

        for node in &mut self.nodes {
            node.last_force = node.velocity - node.last_force;
        }

        true
    }

    fn apply_constraint(&mut self, dt: f32) {
        self.angular_momentum(0, NodeType::Torso1, NodeType::Torso2);
        self.angular_momentum(1, NodeType::Torso2, NodeType::Torso3);
        self.angular_momentum(2, NodeType::Torso3, NodeType::Torso4);
        self.angular_momentum(3, NodeType::Torso4, NodeType::Torso1);
        self.angular_momentum(4, NodeType::Torso1, NodeType::Arm1);
        self.angular_momentum(5, NodeType::Torso2, NodeType::Arm2);
        self.angular_momentum(6, NodeType::Torso3, NodeType::Leg1);
        self.angular_momentum(7, NodeType::Torso4, NodeType::Leg2);

        self.spring(NodeType::Torso1, NodeType::Torso2, 0.8, dt);
        self.spring(NodeType::Torso3, NodeType::Torso4, 0.8, dt);

        self.spring(NodeType::Torso1, NodeType::Torso4, 0.9, dt);
        self.spring(NodeType::Torso2, NodeType::Torso3, 0.9, dt);

        self.spring(NodeType::Torso1, NodeType::Torso3, 1.204, dt);
        self.spring(NodeType::Torso2, NodeType::Torso4, 1.204, dt);

        self.spring(NodeType::Arm1, NodeType::Torso1, 1.0, dt);
        self.spring(NodeType::Arm2, NodeType::Torso2, 1.0, dt);
        self.spring(NodeType::Leg1, NodeType::Torso3, 1.0, dt);
        self.spring(NodeType::Leg2, NodeType::Torso4, 1.0, dt);

        self.angle_spring(
            NodeType::Torso1,
            NodeType::Arm1,
            NodeType::Torso3,
            -1.0,
            0.6,
            dt,
        );
        self.angle_spring(
            NodeType::Torso2,
            NodeType::Arm2,
            NodeType::Torso4,
            -1.0,
            0.6,
            dt,
        );

        self.angle_spring(
            NodeType::Torso3,
            NodeType::Leg1,
            NodeType::Torso2,
            -1.0,
            -0.2,
            dt,
        );
        self.angle_spring(
            NodeType::Torso4,
            NodeType::Leg2,
            NodeType::Torso1,
            -1.0,
            -0.2,
            dt,
        );

        self.spring3(NodeType::Torso1, NodeType::Torso2, NodeType::Head, 0.6, dt);
    }

    fn spring(&mut self, n1: NodeType, n2: NodeType, distance: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let a = self.nodes[n1.index()];
        let b = self.nodes[n2.index()];

        let diff = b.position - a.position;
        let dist = diff.length();
        let force = diff.normalize() * (distance - dist) * (dt * 50.0);

        let mut a_vel = a.velocity - force;
        let mut b_vel = b.velocity + force;

        let correction = force / (dt * 50.0) * 0.5;
        let a_pos = a.position - correction;
        let b_pos = b.position + correction;

        let vel_mid = (a_vel + b_vel) * 0.5;
        let dump = 1.0 - 0.1f32.powf(dt);
        a_vel += (vel_mid - a_vel) * dump;
        b_vel += (vel_mid - b_vel) * dump;

        self.nodes[n1.index()] = Node {
            position: a_pos,
            velocity: a_vel,
            ..a
        };
        self.nodes[n2.index()] = Node {
            position: b_pos,
            velocity: b_vel,
            ..b
        };
    }

    fn spring3(&mut self, n1a: NodeType, n1b: NodeType, n2: NodeType, distance: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let x = self.nodes[n1a.index()];
        let y = self.nodes[n1b.index()];
        let b = self.nodes[n2.index()];

        let diff = b.position - (x.position + y.position) * 0.5;
        let dist = diff.length();
        let force = diff.normalize() * (distance - dist) * (dt * 50.0);

        let mut b_vel = b.velocity + force;
        let half = force * 0.5;
        let mut x_vel = x.velocity - half;
        let mut y_vel = y.velocity - half;

        let vel_mid = (x_vel + y_vel) * 0.25 + b_vel * 0.5;
        let dump = 1.0 - 0.05f32.powf(dt);
        x_vel += (vel_mid - x_vel) * dump;
        y_vel += (vel_mid - y_vel) * dump;
        b_vel += (vel_mid - b_vel) * dump;

        self.nodes[n1a.index()] = Node {
            velocity: x_vel,
            ..x
        };
        self.nodes[n1b.index()] = Node {
            velocity: y_vel,
            ..y
        };
        self.nodes[n2.index()] = Node {
            velocity: b_vel,
            ..b
        };
    }

    fn angle_spring(
        &mut self,
        base: NodeType,
        n1: NodeType,
        n2: NodeType,
        min_dot: f32,
        max_dot: f32,
        dt: f32,
    ) {
        let base_node = self.nodes[base.index()];
        let n1_node = self.nodes[n1.index()];
        let n2_node = self.nodes[n2.index()];

        let d1 = n1_node.position - base_node.position;
        let d2 = n2_node.position - base_node.position;
        let ln1 = d1.length();
        let ln2 = d2.length();
        let dot = Vector3::dot(d1, d2) / (ln1 * ln2 + 0.000_000_1);

        if dot >= min_dot && dot <= max_dot {
            return;
        }

        let diff = n2_node.position - n1_node.position;
        let mut strength = 0.0;

        let mut a1 = Vector3::cross(d1, diff);
        a1 = Vector3::cross(d1, a1).normalize();
        let mut a2 = Vector3::cross(d2, diff);
        a2 = Vector3::cross(d2, a2).normalize();
        a2 = -a2;

        if dot > max_dot {
            strength = my_acos(dot) - my_acos(max_dot);
        } else if dot < min_dot {
            strength = my_acos(dot) - my_acos(min_dot);
        }

        strength *= 20.0;
        strength *= dt;

        a1 *= strength;
        a2 *= strength;
        a2 *= 0.0;

        self.nodes[n2.index()].velocity += a1;
        self.nodes[n1.index()].velocity += a2;
        self.nodes[base.index()].velocity -= a1 + a2;
    }

    fn angular_momentum(&mut self, edge_id: usize, a: NodeType, b: NodeType) {
        let mut edge = self.edges[edge_id];
        edge.vel_diff = self.nodes[b.index()].velocity - self.nodes[a.index()].velocity;

        if edge.node1 != Some(a) || edge.node2 != Some(b) {
            edge.last_vel_diff = edge.vel_diff;
            edge.node1 = Some(a);
            edge.node2 = Some(b);
            self.edges[edge_id] = edge;
            return;
        }

        let force = (edge.last_vel_diff - edge.vel_diff) * 0.5;
        self.nodes[b.index()].velocity += force;
        self.nodes[a.index()].velocity -= force;

        edge.last_vel_diff = edge.vel_diff;
        self.edges[edge_id] = edge;
    }
}

fn point(matrix: Matrix4, x: f32, y: f32, z: f32) -> Vector3 {
    (matrix * Vector3::make(x, y, z)).xyz()
}

fn my_acos(v: f32) -> f32 {
    if v.is_nan() {
        return 0.0;
    }
    if v >= 1.0 {
        0.0
    } else if v <= -1.0 {
        PI
    } else {
        v.acos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    #[test]
    fn corpse_exposes_identity_nodes_and_hit_boxes() {
        let color = Vector3::make(0.2, 0.4, 0.8);
        let corpse = Corpse::new(
            7,
            color,
            Vector3::make(100.0, 100.0, -5.0),
            Vector3::make(1.0, 0.0, 0.0),
            false,
        );

        assert_eq!(corpse.player_id(), 7);
        assert_eq!(corpse.color(), color);
        assert!(corpse.center().z.is_finite());
        assert!(corpse.orientation().get_origin().z.is_finite());

        let boxes = corpse.hit_boxes();
        assert_eq!(boxes.len(), NODE_COUNT);
        for (node, hit_box) in NodeType::ALL.iter().zip(boxes.iter()) {
            assert!(hit_box.contains_point(corpse.node(*node)));
        }
    }

    #[test]
    fn corpse_lifetime_expires() {
        let mut corpse = Corpse::new(
            1,
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::make(10.0, 10.0, -10.0),
            Vector3::make(0.0, 1.0, 0.0),
            true,
        );
        assert_eq!(corpse.lifetime(), DEFAULT_LIFETIME);
        corpse.set_lifetime(0.5);

        assert!(corpse.update(0.4, &open));
        assert!((corpse.age() - 0.4).abs() < 1e-6);
        assert!(!corpse.update(0.2, &open));
    }

    #[test]
    fn corpse_nodes_fall_under_gravity() {
        let mut corpse = Corpse::new(
            1,
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::make(10.0, 10.0, -10.0),
            Vector3::make(0.0, 1.0, 0.0),
            false,
        );
        // Cancel the random initial sideways velocities.
        let initial = corpse.node_velocity(NodeType::Torso1);
        corpse.add_impulse(-initial);
        let start = corpse.node(NodeType::Torso1).z;
        for _ in 0..10 {
            assert!(corpse.update(1.0 / 60.0, &open));
        }
        assert!(corpse.node(NodeType::Torso1).z > start);
    }
}
