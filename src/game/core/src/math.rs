//! Port of `Sources/Core/Math.h` and `Sources/Core/Math.cpp`.
//!
//! Conventions are kept exactly as in the original:
//! * `Matrix4` is column-major (`m[0..3]` is the first column).
//! * `Matrix4::new` takes arguments in the same order as the C++ constructor
//!   (`m00, m10, m20, m30, m01, ...`).
//! * `Quaternion::v` is `(i, j, k, real)`.

use std::cell::Cell;
use std::hash::{Hash, Hasher};

// ---------------------------------------------------------------------------
// Random number generation
// ---------------------------------------------------------------------------

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

thread_local! {
    /// xorshift128+ state, mirroring the original's thread-local generator.
    static RNG: Cell<[u64; 2]> = Cell::new(seed_rng());
}

fn seed_rng() -> [u64; 2] {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678_9abc_def0);
    let stack = &seed as *const u64 as u64;
    seed ^= stack.rotate_left(17);
    let mut a = splitmix64(&mut seed);
    let mut b = splitmix64(&mut seed);
    if a == 0 {
        a = 0x9E37_79B9_7F4A_7C15;
    }
    if b == 0 {
        b = 0xD1B5_4A32_D192_ED03;
    }
    [a, b]
}

/// Generates a random `u64`. Thread-safe (per-thread state).
pub fn sample_random() -> u64 {
    RNG.with(|cell| {
        let mut s = cell.get();
        let x = s[0];
        let y = s[1];
        s[0] = y;
        let x = x ^ (x << 23);
        s[1] = x ^ y ^ (x >> 17) ^ (y >> 26);
        cell.set(s);
        s[1].wrapping_add(y)
    })
}

/// Generates a random `f32` in `[0, 1)`.
pub fn sample_random_float() -> f32 {
    // 24 significant bits, same resolution as float's mantissa.
    ((sample_random() >> 40) as f32) * (1.0 / ((1u32 << 24) as f32))
}

/// Generates a random `bool`.
pub fn sample_random_bool() -> bool {
    sample_random() & 1 != 0
}

/// Generates an integer in the inclusive range `[a, b]`.
///
/// Mirrors `std::uniform_int_distribution` semantics: if `a > b` the range is
/// swapped.
pub fn sample_random_int(a: i64, b: i64) -> i64 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    if lo == hi {
        return lo;
    }
    let span = (hi as i128 - lo as i128 + 1) as u128;
    // Lemire-style rejection to avoid modulo bias.
    let mut x = sample_random() as u128;
    let mut m = x * span;
    let mut l = m as u64 as u128;
    if l < span {
        let t = span.wrapping_neg() % span;
        while l < t {
            x = sample_random() as u128;
            m = x * span;
            l = m as u64 as u128;
        }
    }
    lo.wrapping_add((m >> 64) as i64)
}

/// `SampleRandomInt` with unsigned public API (same distribution).
pub fn sample_random_uint(a: u64, b: u64) -> u64 {
    sample_random_int(a as i64, b as i64) as u64
}

// ---------------------------------------------------------------------------
// Integer vector
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IntVector3 {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Hash for IntVector3 {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Same mixing as the original's `std::hash<IntVector3>` specialization.
        let mut result = (self.x as u32 as u64) | ((self.x as u32 as u64) << 32);
        result ^= result >> 8;
        let y = (self.y as u32 as u64) | ((self.y as u32 as u64) << 32);
        result = result.wrapping_add(y.wrapping_mul(114));
        result ^= result >> 10;
        let z = (self.z as u32 as u64) | ((self.z as u32 as u64) << 32);
        result = result.wrapping_add(z.wrapping_mul(514));
        state.write_u64(result);
    }
}

impl IntVector3 {
    pub const fn make(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub const fn dot(a: Self, b: Self) -> i32 {
        a.x * b.x + a.y * b.y + a.z * b.z
    }

    pub fn manhattan_length(self) -> i32 {
        self.x.abs() + self.y.abs() + self.z.abs()
    }

    pub fn chebyshev_length(self) -> i32 {
        self.x.abs().max(self.y.abs()).max(self.z.abs())
    }
}

impl std::ops::Add for IntVector3 {
    type Output = Self;
    fn add(self, v: Self) -> Self {
        Self::make(self.x + v.x, self.y + v.y, self.z + v.z)
    }
}
impl std::ops::Sub for IntVector3 {
    type Output = Self;
    fn sub(self, v: Self) -> Self {
        Self::make(self.x - v.x, self.y - v.y, self.z - v.z)
    }
}
impl std::ops::Mul for IntVector3 {
    type Output = Self;
    fn mul(self, v: Self) -> Self {
        Self::make(self.x * v.x, self.y * v.y, self.z * v.z)
    }
}
impl std::ops::Div for IntVector3 {
    type Output = Self;
    fn div(self, v: Self) -> Self {
        Self::make(self.x / v.x, self.y / v.y, self.z / v.z)
    }
}
impl std::ops::Add<i32> for IntVector3 {
    type Output = Self;
    fn add(self, v: i32) -> Self {
        Self::make(self.x + v, self.y + v, self.z + v)
    }
}
impl std::ops::Sub<i32> for IntVector3 {
    type Output = Self;
    fn sub(self, v: i32) -> Self {
        Self::make(self.x - v, self.y - v, self.z - v)
    }
}
impl std::ops::Mul<i32> for IntVector3 {
    type Output = Self;
    fn mul(self, v: i32) -> Self {
        Self::make(self.x * v, self.y * v, self.z * v)
    }
}
impl std::ops::Div<i32> for IntVector3 {
    type Output = Self;
    fn div(self, v: i32) -> Self {
        Self::make(self.x / v, self.y / v, self.z / v)
    }
}
impl std::ops::Neg for IntVector3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::make(-self.x, -self.y, -self.z)
    }
}
impl std::ops::AddAssign for IntVector3 {
    fn add_assign(&mut self, v: Self) {
        self.x += v.x;
        self.y += v.y;
        self.z += v.z;
    }
}
impl std::ops::SubAssign for IntVector3 {
    fn sub_assign(&mut self, v: Self) {
        self.x -= v.x;
        self.y -= v.y;
        self.z -= v.z;
    }
}
impl std::ops::MulAssign for IntVector3 {
    fn mul_assign(&mut self, v: Self) {
        self.x *= v.x;
        self.y *= v.y;
        self.z *= v.z;
    }
}
impl std::ops::DivAssign for IntVector3 {
    fn div_assign(&mut self, v: Self) {
        self.x /= v.x;
        self.y /= v.y;
        self.z /= v.z;
    }
}
impl std::ops::AddAssign<i32> for IntVector3 {
    fn add_assign(&mut self, v: i32) {
        self.x += v;
        self.y += v;
        self.z += v;
    }
}
impl std::ops::SubAssign<i32> for IntVector3 {
    fn sub_assign(&mut self, v: i32) {
        self.x -= v;
        self.y -= v;
        self.z -= v;
    }
}
impl std::ops::MulAssign<i32> for IntVector3 {
    fn mul_assign(&mut self, v: i32) {
        self.x *= v;
        self.y *= v;
        self.z *= v;
    }
}
impl std::ops::DivAssign<i32> for IntVector3 {
    fn div_assign(&mut self, v: i32) {
        self.x /= v;
        self.y /= v;
        self.z /= v;
    }
}

// ---------------------------------------------------------------------------
// Real vectors
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

impl Vector2 {
    pub const fn make(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub const fn dot(a: Self, b: Self) -> f32 {
        a.x * b.x + a.y * b.y
    }
    pub fn powered_length(self) -> f32 {
        self.x * self.x + self.y * self.y
    }
    pub fn length(self) -> f32 {
        self.powered_length().sqrt()
    }
    pub fn manhattan_length(self) -> f32 {
        self.x.abs() + self.y.abs()
    }
    pub fn chebyshev_length(self) -> f32 {
        self.x.abs().max(self.y.abs())
    }
    pub fn normalize(self) -> Self {
        let scale = 1.0 / self.length();
        Self::make(self.x * scale, self.y * scale)
    }
    pub fn floor(self) -> Self {
        Self::make(self.x.floor(), self.y.floor())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector3 {
    pub const fn make(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub const fn zero() -> Self {
        Self::make(0.0, 0.0, 0.0)
    }
    pub const fn dot(a: Self, b: Self) -> f32 {
        a.x * b.x + a.y * b.y + a.z * b.z
    }
    pub const fn cross(a: Self, b: Self) -> Self {
        Self::make(
            a.y * b.z - a.z * b.y,
            a.z * b.x - a.x * b.z,
            a.x * b.y - a.y * b.x,
        )
    }
    pub fn normal(a: Self, b: Self, c: Self) -> Self {
        Self::cross(c - a, c - b).normalize()
    }
    pub fn powered_length(self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }
    pub fn length(self) -> f32 {
        self.powered_length().sqrt()
    }
    pub fn manhattan_length(self) -> f32 {
        self.x.abs() + self.y.abs() + self.z.abs()
    }
    pub fn chebyshev_length(self) -> f32 {
        self.x.abs().max(self.y.abs()).max(self.z.abs())
    }
    pub fn normalize(self) -> Self {
        let mut scale = self.length();
        if scale != 0.0 {
            scale = 1.0 / scale;
        }
        Self::make(self.x * scale, self.y * scale, self.z * scale)
    }
    pub fn floor(self) -> IntVector3 {
        IntVector3::make(
            self.x.floor() as i32,
            self.y.floor() as i32,
            self.z.floor() as i32,
        )
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Vector4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Vector4 {
    pub const fn make(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }
    pub const fn dot(a: Self, b: Self) -> f32 {
        a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
    }
    pub fn powered_length(self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w
    }
    pub fn length(self) -> f32 {
        self.powered_length().sqrt()
    }
    pub fn manhattan_length(self) -> f32 {
        self.x.abs() + self.y.abs() + self.z.abs() + self.w.abs()
    }
    pub fn chebyshev_length(self) -> f32 {
        self.x
            .abs()
            .max(self.y.abs())
            .max(self.z.abs())
            .max(self.w.abs())
    }
    pub fn normalize(self) -> Self {
        let scale = 1.0 / self.length();
        Self::make(
            self.x * scale,
            self.y * scale,
            self.z * scale,
            self.w * scale,
        )
    }
    pub fn xyz(self) -> Vector3 {
        Vector3::make(self.x, self.y, self.z)
    }
}

macro_rules! impl_vec_ops2 {
    ($t:ty, $n:expr) => {
        impl std::ops::Add for $t {
            type Output = Self;
            fn add(self, v: Self) -> Self {
                Self {
                    x: self.x + v.x,
                    y: self.y + v.y,
                }
            }
        }
        impl std::ops::Sub for $t {
            type Output = Self;
            fn sub(self, v: Self) -> Self {
                Self {
                    x: self.x - v.x,
                    y: self.y - v.y,
                }
            }
        }
        impl std::ops::Mul for $t {
            type Output = Self;
            fn mul(self, v: Self) -> Self {
                Self {
                    x: self.x * v.x,
                    y: self.y * v.y,
                }
            }
        }
        impl std::ops::Div for $t {
            type Output = Self;
            fn div(self, v: Self) -> Self {
                Self {
                    x: self.x / v.x,
                    y: self.y / v.y,
                }
            }
        }
        impl std::ops::Add<f32> for $t {
            type Output = Self;
            fn add(self, v: f32) -> Self {
                Self {
                    x: self.x + v,
                    y: self.y + v,
                }
            }
        }
        impl std::ops::Sub<f32> for $t {
            type Output = Self;
            fn sub(self, v: f32) -> Self {
                Self {
                    x: self.x - v,
                    y: self.y - v,
                }
            }
        }
        impl std::ops::Mul<f32> for $t {
            type Output = Self;
            fn mul(self, v: f32) -> Self {
                Self {
                    x: self.x * v,
                    y: self.y * v,
                }
            }
        }
        impl std::ops::Div<f32> for $t {
            type Output = Self;
            fn div(self, v: f32) -> Self {
                Self {
                    x: self.x / v,
                    y: self.y / v,
                }
            }
        }
        impl std::ops::Neg for $t {
            type Output = Self;
            fn neg(self) -> Self {
                Self {
                    x: -self.x,
                    y: -self.y,
                }
            }
        }
        impl std::ops::AddAssign for $t {
            fn add_assign(&mut self, v: Self) {
                self.x += v.x;
                self.y += v.y;
            }
        }
        impl std::ops::SubAssign for $t {
            fn sub_assign(&mut self, v: Self) {
                self.x -= v.x;
                self.y -= v.y;
            }
        }
        impl std::ops::MulAssign for $t {
            fn mul_assign(&mut self, v: Self) {
                self.x *= v.x;
                self.y *= v.y;
            }
        }
        impl std::ops::DivAssign for $t {
            fn div_assign(&mut self, v: Self) {
                self.x /= v.x;
                self.y /= v.y;
            }
        }
        impl std::ops::AddAssign<f32> for $t {
            fn add_assign(&mut self, v: f32) {
                self.x += v;
                self.y += v;
            }
        }
        impl std::ops::SubAssign<f32> for $t {
            fn sub_assign(&mut self, v: f32) {
                self.x -= v;
                self.y -= v;
            }
        }
        impl std::ops::MulAssign<f32> for $t {
            fn mul_assign(&mut self, v: f32) {
                self.x *= v;
                self.y *= v;
            }
        }
        impl std::ops::DivAssign<f32> for $t {
            fn div_assign(&mut self, v: f32) {
                self.x /= v;
                self.y /= v;
            }
        }
        impl std::ops::Index<usize> for $t {
            type Output = f32;
            fn index(&self, i: usize) -> &f32 {
                match i {
                    0 => &self.x,
                    1 => &self.y,
                    _ => panic!("index out of bounds: {} for {}", i, $n),
                }
            }
        }
        impl std::ops::IndexMut<usize> for $t {
            fn index_mut(&mut self, i: usize) -> &mut f32 {
                match i {
                    0 => &mut self.x,
                    1 => &mut self.y,
                    _ => panic!("index out of bounds: {} for {}", i, $n),
                }
            }
        }
    };
}

impl_vec_ops2!(Vector2, "Vector2");

macro_rules! impl_vec_ops3 {
    ($t:ty, $n:expr) => {
        impl std::ops::Add for $t {
            type Output = Self;
            fn add(self, v: Self) -> Self {
                Self {
                    x: self.x + v.x,
                    y: self.y + v.y,
                    z: self.z + v.z,
                }
            }
        }
        impl std::ops::Sub for $t {
            type Output = Self;
            fn sub(self, v: Self) -> Self {
                Self {
                    x: self.x - v.x,
                    y: self.y - v.y,
                    z: self.z - v.z,
                }
            }
        }
        impl std::ops::Mul for $t {
            type Output = Self;
            fn mul(self, v: Self) -> Self {
                Self {
                    x: self.x * v.x,
                    y: self.y * v.y,
                    z: self.z * v.z,
                }
            }
        }
        impl std::ops::Div for $t {
            type Output = Self;
            fn div(self, v: Self) -> Self {
                Self {
                    x: self.x / v.x,
                    y: self.y / v.y,
                    z: self.z / v.z,
                }
            }
        }
        impl std::ops::Add<f32> for $t {
            type Output = Self;
            fn add(self, v: f32) -> Self {
                Self {
                    x: self.x + v,
                    y: self.y + v,
                    z: self.z + v,
                }
            }
        }
        impl std::ops::Sub<f32> for $t {
            type Output = Self;
            fn sub(self, v: f32) -> Self {
                Self {
                    x: self.x - v,
                    y: self.y - v,
                    z: self.z - v,
                }
            }
        }
        impl std::ops::Mul<f32> for $t {
            type Output = Self;
            fn mul(self, v: f32) -> Self {
                Self {
                    x: self.x * v,
                    y: self.y * v,
                    z: self.z * v,
                }
            }
        }
        impl std::ops::Div<f32> for $t {
            type Output = Self;
            fn div(self, v: f32) -> Self {
                Self {
                    x: self.x / v,
                    y: self.y / v,
                    z: self.z / v,
                }
            }
        }
        impl std::ops::Neg for $t {
            type Output = Self;
            fn neg(self) -> Self {
                Self {
                    x: -self.x,
                    y: -self.y,
                    z: -self.z,
                }
            }
        }
        impl std::ops::AddAssign for $t {
            fn add_assign(&mut self, v: Self) {
                self.x += v.x;
                self.y += v.y;
                self.z += v.z;
            }
        }
        impl std::ops::SubAssign for $t {
            fn sub_assign(&mut self, v: Self) {
                self.x -= v.x;
                self.y -= v.y;
                self.z -= v.z;
            }
        }
        impl std::ops::MulAssign for $t {
            fn mul_assign(&mut self, v: Self) {
                self.x *= v.x;
                self.y *= v.y;
                self.z *= v.z;
            }
        }
        impl std::ops::DivAssign for $t {
            fn div_assign(&mut self, v: Self) {
                self.x /= v.x;
                self.y /= v.y;
                self.z /= v.z;
            }
        }
        impl std::ops::AddAssign<f32> for $t {
            fn add_assign(&mut self, v: f32) {
                self.x += v;
                self.y += v;
                self.z += v;
            }
        }
        impl std::ops::SubAssign<f32> for $t {
            fn sub_assign(&mut self, v: f32) {
                self.x -= v;
                self.y -= v;
                self.z -= v;
            }
        }
        impl std::ops::MulAssign<f32> for $t {
            fn mul_assign(&mut self, v: f32) {
                self.x *= v;
                self.y *= v;
                self.z *= v;
            }
        }
        impl std::ops::DivAssign<f32> for $t {
            fn div_assign(&mut self, v: f32) {
                self.x /= v;
                self.y /= v;
                self.z /= v;
            }
        }
        impl std::ops::Index<usize> for $t {
            type Output = f32;
            fn index(&self, i: usize) -> &f32 {
                match i {
                    0 => &self.x,
                    1 => &self.y,
                    2 => &self.z,
                    _ => panic!("index out of bounds: {} for {}", i, $n),
                }
            }
        }
        impl std::ops::IndexMut<usize> for $t {
            fn index_mut(&mut self, i: usize) -> &mut f32 {
                match i {
                    0 => &mut self.x,
                    1 => &mut self.y,
                    2 => &mut self.z,
                    _ => panic!("index out of bounds: {} for {}", i, $n),
                }
            }
        }
    };
}

impl_vec_ops3!(Vector3, "Vector3");

macro_rules! impl_vec_ops4 {
    ($t:ty) => {
        impl std::ops::Add for $t {
            type Output = Self;
            fn add(self, v: Self) -> Self {
                Self {
                    x: self.x + v.x,
                    y: self.y + v.y,
                    z: self.z + v.z,
                    w: self.w + v.w,
                }
            }
        }
        impl std::ops::Sub for $t {
            type Output = Self;
            fn sub(self, v: Self) -> Self {
                Self {
                    x: self.x - v.x,
                    y: self.y - v.y,
                    z: self.z - v.z,
                    w: self.w - v.w,
                }
            }
        }
        impl std::ops::Mul for $t {
            type Output = Self;
            fn mul(self, v: Self) -> Self {
                Self {
                    x: self.x * v.x,
                    y: self.y * v.y,
                    z: self.z * v.z,
                    w: self.w * v.w,
                }
            }
        }
        impl std::ops::Div for $t {
            type Output = Self;
            fn div(self, v: Self) -> Self {
                Self {
                    x: self.x / v.x,
                    y: self.y / v.y,
                    z: self.z / v.z,
                    w: self.w / v.w,
                }
            }
        }
        impl std::ops::Add<f32> for $t {
            type Output = Self;
            fn add(self, v: f32) -> Self {
                Self {
                    x: self.x + v,
                    y: self.y + v,
                    z: self.z + v,
                    w: self.w + v,
                }
            }
        }
        impl std::ops::Sub<f32> for $t {
            type Output = Self;
            fn sub(self, v: f32) -> Self {
                Self {
                    x: self.x - v,
                    y: self.y - v,
                    z: self.z - v,
                    w: self.w - v,
                }
            }
        }
        impl std::ops::Mul<f32> for $t {
            type Output = Self;
            fn mul(self, v: f32) -> Self {
                Self {
                    x: self.x * v,
                    y: self.y * v,
                    z: self.z * v,
                    w: self.w * v,
                }
            }
        }
        impl std::ops::Div<f32> for $t {
            type Output = Self;
            fn div(self, v: f32) -> Self {
                Self {
                    x: self.x / v,
                    y: self.y / v,
                    z: self.z / v,
                    w: self.w / v,
                }
            }
        }
        impl std::ops::Neg for $t {
            type Output = Self;
            fn neg(self) -> Self {
                Self {
                    x: -self.x,
                    y: -self.y,
                    z: -self.z,
                    w: -self.w,
                }
            }
        }
        impl std::ops::AddAssign for $t {
            fn add_assign(&mut self, v: Self) {
                self.x += v.x;
                self.y += v.y;
                self.z += v.z;
                self.w += v.w;
            }
        }
        impl std::ops::SubAssign for $t {
            fn sub_assign(&mut self, v: Self) {
                self.x -= v.x;
                self.y -= v.y;
                self.z -= v.z;
                self.w -= v.w;
            }
        }
        impl std::ops::MulAssign for $t {
            fn mul_assign(&mut self, v: Self) {
                self.x *= v.x;
                self.y *= v.y;
                self.z *= v.z;
                self.w *= v.w;
            }
        }
        impl std::ops::DivAssign for $t {
            fn div_assign(&mut self, v: Self) {
                self.x /= v.x;
                self.y /= v.y;
                self.z /= v.z;
                self.w /= v.w;
            }
        }
        impl std::ops::AddAssign<f32> for $t {
            fn add_assign(&mut self, v: f32) {
                self.x += v;
                self.y += v;
                self.z += v;
                self.w += v;
            }
        }
        impl std::ops::SubAssign<f32> for $t {
            fn sub_assign(&mut self, v: f32) {
                self.x -= v;
                self.y -= v;
                self.z -= v;
                self.w -= v;
            }
        }
        impl std::ops::MulAssign<f32> for $t {
            fn mul_assign(&mut self, v: f32) {
                self.x *= v;
                self.y *= v;
                self.z *= v;
                self.w *= v;
            }
        }
        impl std::ops::DivAssign<f32> for $t {
            fn div_assign(&mut self, v: f32) {
                self.x /= v;
                self.y /= v;
                self.z /= v;
                self.w /= v;
            }
        }
        impl std::ops::Index<usize> for $t {
            type Output = f32;
            fn index(&self, i: usize) -> &f32 {
                match i {
                    0 => &self.x,
                    1 => &self.y,
                    2 => &self.z,
                    3 => &self.w,
                    _ => panic!("index out of bounds: {} for {}", i, "Vector4"),
                }
            }
        }
        impl std::ops::IndexMut<usize> for $t {
            fn index_mut(&mut self, i: usize) -> &mut f32 {
                match i {
                    0 => &mut self.x,
                    1 => &mut self.y,
                    2 => &mut self.z,
                    3 => &mut self.w,
                    _ => panic!("index out of bounds: {} for {}", i, "Vector4"),
                }
            }
        }
    };
}

impl_vec_ops4!(Vector4);

pub const fn make_vector2(x: f32, y: f32) -> Vector2 {
    Vector2::make(x, y)
}
pub const fn make_vector3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::make(x, y, z)
}
pub const fn make_vector3_from_int(v: IntVector3) -> Vector3 {
    Vector3::make(v.x as f32, v.y as f32, v.z as f32)
}
pub const fn make_vector4(x: f32, y: f32, z: f32, w: f32) -> Vector4 {
    Vector4::make(x, y, z, w)
}

// ---------------------------------------------------------------------------
// Line
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct Line3 {
    pub v1: Vector3,
    pub v2: Vector3,
    /// True if the line is bounded at `v1`.
    pub end1: bool,
    /// True if the line is bounded at `v2`.
    pub end2: bool,
}

impl Line3 {
    pub fn new(v1: Vector3, v2: Vector3, end1: bool, end2: bool) -> Self {
        Self { v1, v2, end1, end2 }
    }
    pub fn line_segment(a: Vector3, b: Vector3) -> Self {
        Self::new(a, b, true, true)
    }
    pub fn infinite(a: Vector3, b: Vector3) -> Self {
        Self::new(a, b, false, false)
    }

    pub fn project(&self, v: Vector3, suppose_unbounded: bool) -> Vector3 {
        let delta = self.v2 - self.v1;
        let direction = delta.normalize();
        let length = delta.length();
        let mut position_on_line = Vector3::dot(v - self.v1, direction);
        if self.end1 && !suppose_unbounded && position_on_line < 0.0 {
            position_on_line = 0.0;
        }
        if self.end2 && !suppose_unbounded && position_on_line > length {
            position_on_line = length;
        }
        self.v1 + direction * position_on_line
    }

    pub fn get_distance_to(&self, v: Vector3, suppose_unbounded: bool) -> f32 {
        (v - self.project(v, suppose_unbounded)).length()
    }
}

// ---------------------------------------------------------------------------
// Planes
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct Plane3 {
    pub n: Vector3,
    pub w: f32,
}

impl Plane3 {
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self {
            n: Vector3::make(x, y, z),
            w,
        }
    }
    pub fn from_points(v1: Vector3, v2: Vector3, v3: Vector3) -> Self {
        let n = Vector3::normal(v1, v2, v3);
        Self {
            n,
            w: -Vector3::dot(n, v1),
        }
    }
    pub fn with_point_on_plane(point: Vector3, normal: Vector3) -> Self {
        Self::new(normal.x, normal.y, normal.z, -Vector3::dot(point, normal))
    }
    pub fn flipped(self) -> Self {
        Self::new(-self.n.x, -self.n.y, -self.n.z, -self.w)
    }
    pub fn get_distance_to(self, v: Vector3) -> f32 {
        Vector3::dot(self.n, v) + self.w
    }
    pub fn project(self, v: Vector3) -> Vector3 {
        v - self.n * self.get_distance_to(v)
    }
    pub fn toward_to(self, v: Vector3) -> Self {
        if self.get_distance_to(v) < 0.0 {
            -self
        } else {
            self
        }
    }
}

impl std::ops::Neg for Plane3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.n.x, -self.n.y, -self.n.z, self.w)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Plane2 {
    pub n: Vector2,
    pub w: f32,
}

impl Plane2 {
    pub const fn new(x: f32, y: f32, w: f32) -> Self {
        Self {
            n: Vector2::make(x, y),
            w,
        }
    }
    pub fn from_points(v1: Vector2, v2: Vector2) -> Self {
        let mut n = v2 - v1;
        n = Vector2::make(n.y, -n.x);
        Self {
            n,
            w: -Vector2::dot(n, v1),
        }
    }
    pub fn get_distance_to(self, v: Vector2) -> f32 {
        Vector2::dot(self.n, v) + self.w
    }
    pub fn project(self, v: Vector2) -> Vector2 {
        v - self.n * self.get_distance_to(v)
    }
    pub fn toward_to(self, v: Vector2) -> Self {
        if self.get_distance_to(v) < 0.0 {
            -self
        } else {
            self
        }
    }
}

impl std::ops::Neg for Plane2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.n.x, -self.n.y, self.w)
    }
}

// ---------------------------------------------------------------------------
// Matrix4
// ---------------------------------------------------------------------------

/// Multiplies two column-major matrices: `out = a * b`.
pub fn matrix4_multiply(a: &[f32; 16], b: &[f32; 16], out: &mut [f32; 16]) {
    out[0] = b[0] * a[0] + b[1] * a[4] + b[2] * a[8] + b[3] * a[12];
    out[1] = b[0] * a[1] + b[1] * a[5] + b[2] * a[9] + b[3] * a[13];
    out[2] = b[0] * a[2] + b[1] * a[6] + b[2] * a[10] + b[3] * a[14];
    out[3] = b[0] * a[3] + b[1] * a[7] + b[2] * a[11] + b[3] * a[15];
    out[4] = b[4] * a[0] + b[5] * a[4] + b[6] * a[8] + b[7] * a[12];
    out[5] = b[4] * a[1] + b[5] * a[5] + b[6] * a[9] + b[7] * a[13];
    out[6] = b[4] * a[2] + b[5] * a[6] + b[6] * a[10] + b[7] * a[14];
    out[7] = b[4] * a[3] + b[5] * a[7] + b[6] * a[11] + b[7] * a[15];
    out[8] = b[8] * a[0] + b[9] * a[4] + b[10] * a[8] + b[11] * a[12];
    out[9] = b[8] * a[1] + b[9] * a[5] + b[10] * a[9] + b[11] * a[13];
    out[10] = b[8] * a[2] + b[9] * a[6] + b[10] * a[10] + b[11] * a[14];
    out[11] = b[8] * a[3] + b[9] * a[7] + b[10] * a[11] + b[11] * a[15];
    out[12] = b[12] * a[0] + b[13] * a[4] + b[14] * a[8] + b[15] * a[12];
    out[13] = b[12] * a[1] + b[13] * a[5] + b[14] * a[9] + b[15] * a[13];
    out[14] = b[12] * a[2] + b[13] * a[6] + b[14] * a[10] + b[15] * a[14];
    out[15] = b[12] * a[3] + b[13] * a[7] + b[14] * a[11] + b[15] * a[15];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix4 {
    /// Column-major elements.
    pub m: [f32; 16],
}

impl Default for Matrix4 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Matrix4 {
    pub const fn from_array(m: [f32; 16]) -> Self {
        Self { m }
    }

    /// Same argument order as the C++ constructor
    /// `Matrix4(m00, m10, m20, m30, m01, m11, ...)`.
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        m00: f32,
        m10: f32,
        m20: f32,
        m30: f32,
        m01: f32,
        m11: f32,
        m21: f32,
        m31: f32,
        m02: f32,
        m12: f32,
        m22: f32,
        m32: f32,
        m03: f32,
        m13: f32,
        m23: f32,
        m33: f32,
    ) -> Self {
        Self {
            m: [
                m00, m10, m20, m30, m01, m11, m21, m31, m02, m12, m22, m32, m03, m13, m23, m33,
            ],
        }
    }

    pub const fn identity() -> Self {
        Self::new(
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        )
    }

    pub const fn translate(v: Vector3) -> Self {
        Self::translate_xyz(v.x, v.y, v.z)
    }

    pub const fn translate_xyz(x: f32, y: f32, z: f32) -> Self {
        Self::new(
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
        )
    }

    pub fn rotate(axis: Vector3, theta: f32) -> Self {
        let axis = axis.normalize();
        let c = theta.cos();
        let s = theta.sin();
        let ic = 1.0 - c;
        let Vector3 { x, y, z } = axis;
        Self::new(
            x * x * ic + c,
            x * y * ic + z * s,
            x * z * ic - y * s,
            0.0,
            x * y * ic - z * s,
            y * y * ic + c,
            y * z * ic + x * s,
            0.0,
            x * z * ic + y * s,
            y * z * ic - x * s,
            z * z * ic + c,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        )
    }

    pub const fn scale(f: f32) -> Self {
        Self::scale_xyz(f, f, f)
    }
    pub const fn scale_vector(v: Vector3) -> Self {
        Self::scale_xyz(v.x, v.y, v.z)
    }
    pub const fn scale_xyz(x: f32, y: f32, z: f32) -> Self {
        Self::new(
            x, 0.0, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0, 0.0, 1.0,
        )
    }

    pub fn transposed(self) -> Self {
        Self::new(
            self.m[0], self.m[4], self.m[8], self.m[12], self.m[1], self.m[5], self.m[9],
            self.m[13], self.m[2], self.m[6], self.m[10], self.m[14], self.m[3], self.m[7],
            self.m[11], self.m[15],
        )
    }

    pub fn inversed(self) -> Self {
        let mut m = self.m;
        inverse_matrix4(&mut m);
        Self::from_array(m)
    }

    /// Inverses a perpendicular matrix (affine transform with non-uniform scale).
    pub fn inversed_fast(self) -> Self {
        let axis1 = self.get_axis(0);
        let axis2 = self.get_axis(1);
        let axis3 = self.get_axis(2);
        let norm1 = axis1 / axis1.powered_length();
        let norm2 = axis2 / axis2.powered_length();
        let norm3 = axis3 / axis3.powered_length();

        let mut out = Self::identity();
        out.m[0] = norm1.x;
        out.m[1] = norm2.x;
        out.m[2] = norm3.x;
        out.m[4] = norm1.y;
        out.m[5] = norm2.y;
        out.m[6] = norm3.y;
        out.m[8] = norm1.z;
        out.m[9] = norm2.z;
        out.m[10] = norm3.z;

        let s = (out * self.get_origin()).xyz();
        out.m[12] = -s.x;
        out.m[13] = -s.y;
        out.m[14] = -s.z;
        out
    }

    pub fn get_axis(self, axis: i32) -> Vector3 {
        match axis {
            0 => Vector3::make(self.m[0], self.m[1], self.m[2]),
            1 => Vector3::make(self.m[4], self.m[5], self.m[6]),
            2 => Vector3::make(self.m[8], self.m[9], self.m[10]),
            _ => panic!("invalid matrix axis: {axis}"),
        }
    }

    pub fn get_origin(self) -> Vector3 {
        Vector3::make(self.m[12], self.m[13], self.m[14])
    }

    pub fn from_axis(a1: Vector3, a2: Vector3, a3: Vector3, origin: Vector3) -> Self {
        Self::new(
            a1.x, a1.y, a1.z, 0.0, a2.x, a2.y, a2.z, 0.0, a3.x, a3.y, a3.z, 0.0, origin.x,
            origin.y, origin.z, 1.0,
        )
    }
}

fn inverse_matrix4(matrix: &mut [f32; 16]) {
    // Port of the original `inverseMatrix4`, itself based on three.js.
    let n11 = matrix[0];
    let n12 = matrix[4];
    let n13 = matrix[8];
    let n14 = matrix[12];
    let n21 = matrix[1];
    let n22 = matrix[5];
    let n23 = matrix[9];
    let n24 = matrix[13];
    let n31 = matrix[2];
    let n32 = matrix[6];
    let n33 = matrix[10];
    let n34 = matrix[14];
    let n41 = matrix[3];
    let n42 = matrix[7];
    let n43 = matrix[11];
    let n44 = matrix[15];

    matrix[0] =
        n23 * n34 * n42 - n24 * n33 * n42 + n24 * n32 * n43 - n22 * n34 * n43 - n23 * n32 * n44
            + n22 * n33 * n44;
    matrix[4] =
        n14 * n33 * n42 - n13 * n34 * n42 - n14 * n32 * n43 + n12 * n34 * n43 + n13 * n32 * n44
            - n12 * n33 * n44;
    matrix[8] =
        n13 * n24 * n42 - n14 * n23 * n42 + n14 * n22 * n43 - n12 * n24 * n43 - n13 * n22 * n44
            + n12 * n23 * n44;
    matrix[12] =
        n14 * n23 * n32 - n13 * n24 * n32 - n14 * n22 * n33 + n12 * n24 * n33 + n13 * n22 * n34
            - n12 * n23 * n34;
    matrix[1] =
        n24 * n33 * n41 - n23 * n34 * n41 - n24 * n31 * n43 + n21 * n34 * n43 + n23 * n31 * n44
            - n21 * n33 * n44;
    matrix[5] =
        n13 * n34 * n41 - n14 * n33 * n41 + n14 * n31 * n43 - n11 * n34 * n43 - n13 * n31 * n44
            + n11 * n33 * n44;
    matrix[9] =
        n14 * n23 * n41 - n13 * n24 * n41 - n14 * n21 * n43 + n11 * n24 * n43 + n13 * n21 * n44
            - n11 * n23 * n44;
    matrix[13] =
        n13 * n24 * n31 - n14 * n23 * n31 + n14 * n21 * n33 - n11 * n24 * n33 - n13 * n21 * n34
            + n11 * n23 * n34;
    matrix[2] =
        n22 * n34 * n41 - n24 * n32 * n41 + n24 * n31 * n42 - n21 * n34 * n42 - n22 * n31 * n44
            + n21 * n32 * n44;
    matrix[6] =
        n14 * n32 * n41 - n12 * n34 * n41 - n14 * n31 * n42 + n11 * n34 * n42 + n12 * n31 * n44
            - n11 * n32 * n44;
    matrix[10] =
        n12 * n24 * n41 - n14 * n22 * n41 + n14 * n21 * n42 - n11 * n24 * n42 - n12 * n21 * n44
            + n11 * n22 * n44;
    matrix[14] =
        n14 * n22 * n31 - n12 * n24 * n31 - n14 * n21 * n32 + n11 * n24 * n32 + n12 * n21 * n34
            - n11 * n22 * n34;
    matrix[3] =
        n23 * n32 * n41 - n22 * n33 * n41 - n23 * n31 * n42 + n21 * n33 * n42 + n22 * n31 * n43
            - n21 * n32 * n43;
    matrix[7] =
        n12 * n33 * n41 - n13 * n32 * n41 + n13 * n31 * n42 - n11 * n33 * n42 - n12 * n31 * n43
            + n11 * n32 * n43;
    matrix[11] =
        n13 * n22 * n41 - n12 * n23 * n41 - n13 * n21 * n42 + n11 * n23 * n42 + n12 * n21 * n43
            - n11 * n22 * n43;
    matrix[15] =
        n12 * n23 * n31 - n13 * n22 * n31 + n13 * n21 * n32 - n11 * n23 * n32 - n12 * n21 * n33
            + n11 * n22 * n33;

    let det = n11 * matrix[0] + n21 * matrix[4] + n31 * matrix[8] + n41 * matrix[12];
    let idet = 1.0 / det;
    for elm in matrix.iter_mut() {
        *elm *= idet;
    }
}

impl std::ops::Mul for Matrix4 {
    type Output = Matrix4;
    fn mul(self, other: Self) -> Self {
        let mut out = [0.0f32; 16];
        matrix4_multiply(&self.m, &other.m, &mut out);
        Self::from_array(out)
    }
}

impl std::ops::MulAssign for Matrix4 {
    fn mul_assign(&mut self, other: Self) {
        *self = *self * other;
    }
}

impl std::ops::Mul<Vector4> for Matrix4 {
    type Output = Vector4;
    fn mul(self, v: Vector4) -> Vector4 {
        let mut x = self.m[0] * v.x;
        let mut y = self.m[1] * v.x;
        let mut z = self.m[2] * v.x;
        let mut w = self.m[3] * v.x;
        x += self.m[4] * v.y;
        y += self.m[5] * v.y;
        z += self.m[6] * v.y;
        w += self.m[7] * v.y;
        x += self.m[8] * v.z;
        y += self.m[9] * v.z;
        z += self.m[10] * v.z;
        w += self.m[11] * v.z;
        x += self.m[12] * v.w;
        y += self.m[13] * v.w;
        z += self.m[14] * v.w;
        w += self.m[15] * v.w;
        Vector4::make(x, y, z, w)
    }
}

impl std::ops::Mul<Vector3> for Matrix4 {
    type Output = Vector4;
    fn mul(self, v: Vector3) -> Vector4 {
        self * Vector4::make(v.x, v.y, v.z, 1.0)
    }
}

// ---------------------------------------------------------------------------
// Axis-aligned bounding boxes
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct AABB2 {
    pub min: Vector2,
    pub max: Vector2,
}

impl AABB2 {
    pub fn new(min: Vector2, max: Vector2) -> Self {
        Self { min, max }
    }
    pub fn from_xywh(min_x: f32, min_y: f32, width: f32, height: f32) -> Self {
        Self {
            min: Vector2::make(min_x, min_y),
            max: Vector2::make(min_x + width, min_y + height),
        }
    }
    pub fn inflate(self, amount: f32) -> Self {
        Self::new(
            self.min - Vector2::make(amount, amount),
            self.max + Vector2::make(amount, amount),
        )
    }
    pub fn translated(self, v: Vector2) -> Self {
        Self::new(self.min + v, self.max + v)
    }
    pub fn min_x(self) -> f32 {
        self.min.x
    }
    pub fn max_x(self) -> f32 {
        self.max.x
    }
    pub fn min_y(self) -> f32 {
        self.min.y
    }
    pub fn max_y(self) -> f32 {
        self.max.y
    }
    pub fn width(self) -> f32 {
        self.max_x() - self.min_x()
    }
    pub fn height(self) -> f32 {
        self.max_y() - self.min_y()
    }
    pub fn contains_point(self, v: Vector2) -> bool {
        v.x >= self.min.x && v.y >= self.min.y && v.x < self.max.x && v.y < self.max.y
    }
    pub fn intersects(self, o: AABB2) -> bool {
        self.min.x < o.max.x && self.min.y < o.max.y && self.max.x > o.min.x && self.max.y > o.min.y
    }
    pub fn include_point(&mut self, v: Vector2) {
        if v.x < self.min.x {
            self.min.x = v.x;
        }
        if v.y < self.min.y {
            self.min.y = v.y;
        }
        if v.x > self.max.x {
            self.max.x = v.x;
        }
        if v.y > self.max.y {
            self.max.y = v.y;
        }
    }
    pub fn include_box(&mut self, b: AABB2) {
        if b.min.x < self.min.x {
            self.min.x = b.min.x;
        }
        if b.min.y < self.min.y {
            self.min.y = b.min.y;
        }
        if b.max.x > self.max.x {
            self.max.x = b.max.x;
        }
        if b.max.y > self.max.y {
            self.max.y = b.max.y;
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AABB3 {
    pub min: Vector3,
    pub max: Vector3,
}

impl AABB3 {
    pub fn new(min: Vector3, max: Vector3) -> Self {
        Self { min, max }
    }
    pub fn from_xyzwhd(min_x: f32, min_y: f32, min_z: f32, w: f32, h: f32, d: f32) -> Self {
        Self {
            min: Vector3::make(min_x, min_y, min_z),
            max: Vector3::make(min_x + w, min_y + h, min_z + d),
        }
    }
    pub fn inflate(self, amount: f32) -> Self {
        Self::new(
            self.min - Vector3::make(amount, amount, amount),
            self.max + Vector3::make(amount, amount, amount),
        )
    }
    pub fn min_x(self) -> f32 {
        self.min.x
    }
    pub fn max_x(self) -> f32 {
        self.max.x
    }
    pub fn min_y(self) -> f32 {
        self.min.y
    }
    pub fn max_y(self) -> f32 {
        self.max.y
    }
    pub fn min_z(self) -> f32 {
        self.min.z
    }
    pub fn max_z(self) -> f32 {
        self.max.z
    }
    pub fn width(self) -> f32 {
        self.max_x() - self.min_x()
    }
    pub fn height(self) -> f32 {
        self.max_y() - self.min_y()
    }
    pub fn depth(self) -> f32 {
        self.max_z() - self.min_z()
    }
    pub fn contains_point(self, v: Vector3) -> bool {
        v.x >= self.min.x
            && v.y >= self.min.y
            && v.z >= self.min.z
            && v.x < self.max.x
            && v.y < self.max.y
            && v.z < self.max.z
    }
    pub fn intersects(self, o: AABB3) -> bool {
        self.min.x < o.max.x
            && self.min.y < o.max.y
            && self.min.z < o.max.z
            && self.max.x > o.min.x
            && self.max.y > o.min.y
            && self.max.z > o.min.z
    }
    pub fn contains_box(self, v: AABB3) -> bool {
        v.min.x >= self.min.x
            && v.min.y >= self.min.y
            && v.min.z >= self.min.z
            && v.max.x <= self.max.x
            && v.max.y <= self.max.y
            && v.max.z <= self.max.z
    }
    pub fn include_point(&mut self, v: Vector3) {
        if v.x < self.min.x {
            self.min.x = v.x;
        }
        if v.y < self.min.y {
            self.min.y = v.y;
        }
        if v.z < self.min.z {
            self.min.z = v.z;
        }
        if v.x > self.max.x {
            self.max.x = v.x;
        }
        if v.y > self.max.y {
            self.max.y = v.y;
        }
        if v.z > self.max.z {
            self.max.z = v.z;
        }
    }
    pub fn include_box(&mut self, b: AABB3) {
        if b.min.x < self.min.x {
            self.min.x = b.min.x;
        }
        if b.min.y < self.min.y {
            self.min.y = b.min.y;
        }
        if b.min.z < self.min.z {
            self.min.z = b.min.z;
        }
        if b.max.x > self.max.x {
            self.max.x = b.max.x;
        }
        if b.max.y > self.max.y {
            self.max.y = b.max.y;
        }
        if b.max.z > self.max.z {
            self.max.z = b.max.z;
        }
    }
}

impl From<AABB3> for OBB3 {
    fn from(a: AABB3) -> Self {
        let siz = a.max - a.min;
        OBB3::new(Matrix4::new(
            siz.x, 0.0, 0.0, 0.0, 0.0, siz.y, 0.0, 0.0, 0.0, 0.0, siz.z, 0.0, a.min.x, a.min.y,
            a.min.z, 1.0,
        ))
    }
}

// ---------------------------------------------------------------------------
// Oriented bounding box
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct OBB3 {
    /// Matrix `M` where `M * [x, y, z]` gives box coordinates in `[0, 1]`.
    pub m: Matrix4,
}

impl Default for OBB3 {
    fn default() -> Self {
        Self {
            m: Matrix4::identity(),
        }
    }
}

impl OBB3 {
    pub fn new(m: Matrix4) -> Self {
        Self { m }
    }

    pub fn contains_point(&self, v: Vector3) -> bool {
        let rmat = self.m.inversed_fast();
        let r = (rmat * v).xyz();
        r.x >= 0.0 && r.y >= 0.0 && r.z >= 0.0 && r.x < 1.0 && r.y < 1.0 && r.z < 1.0
    }

    /// Note: the original returns the *squared* distance (it accumulates into
    /// `len` without taking the square root). Kept faithfully.
    pub fn get_distance_to(&self, v: Vector3) -> f32 {
        if self.contains_point(v) {
            return 0.0;
        }

        let rmat = self.m.inversed_fast();
        let mut r = (rmat * v).xyz();
        let mut pt = r;

        r.x = r.x.max(0.0);
        r.y = r.y.max(0.0);
        r.z = r.z.max(0.0);
        r.x = r.x.min(1.0);
        r.y = r.y.min(1.0);
        r.z = r.z.min(1.0);

        pt -= r;

        let mut len = pt.x * pt.x * self.m.get_axis(0).powered_length();
        len += pt.y * pt.y * self.m.get_axis(1).powered_length();
        len += pt.z * pt.z * self.m.get_axis(2).powered_length();
        len
    }

    pub fn ray_cast(&self, start: Vector3, dir: Vector3) -> Option<Vector3> {
        if self.contains_point(start) {
            return Some(start);
        }

        let norm_x = Vector3::make(self.m.m[0], self.m.m[1], self.m.m[2]);
        let norm_y = Vector3::make(self.m.m[4], self.m.m[5], self.m.m[6]);
        let norm_z = Vector3::make(self.m.m[8], self.m.m[9], self.m.m[10]);

        let origin = Vector3::make(self.m.m[12], self.m.m[13], self.m.m[14]);
        let start = start - origin;
        let end = start + dir;

        let dot_x = Vector3::dot(dir, norm_x);
        let dot_y = Vector3::dot(dir, norm_y);
        let dot_z = Vector3::dot(dir, norm_z);

        if dot_x != 0.0 {
            if let Some(hit_pos) = plane_hit(start, dir, end, norm_x, norm_y, norm_z) {
                return Some(hit_pos + origin);
            }
        }
        if dot_y != 0.0 {
            if let Some(hit_pos) = plane_hit(start, dir, end, norm_y, norm_x, norm_z) {
                return Some(hit_pos + origin);
            }
        }
        if dot_z != 0.0 {
            if let Some(hit_pos) = plane_hit(start, dir, end, norm_z, norm_x, norm_y) {
                return Some(hit_pos + origin);
            }
        }

        None
    }

    pub fn get_bounding_aabb(&self) -> AABB3 {
        let orig = self.m.get_origin();
        let a1 = self.m.get_axis(0);
        let a2 = self.m.get_axis(1);
        let a3 = self.m.get_axis(2);
        let mut ab = AABB3::from_xyzwhd(orig.x, orig.y, orig.z, 0.0, 0.0, 0.0);
        ab.include_point(orig + a1);
        ab.include_point(orig + a2);
        ab.include_point(orig + a1 + a2);
        ab.include_point(orig + a3);
        ab.include_point(orig + a3 + a1);
        ab.include_point(orig + a3 + a2);
        ab.include_point(orig + a3 + a1 + a2);
        ab
    }
}

fn plane_hit(
    start: Vector3,
    dir: Vector3,
    end: Vector3,
    norm: Vector3,
    other1: Vector3,
    other2: Vector3,
) -> Option<Vector3> {
    let startp = Vector3::dot(start, norm);
    let endp = Vector3::dot(end, norm);
    let boxp = Vector3::dot(norm, norm);
    let hit = if startp < endp {
        startp / (startp - endp)
    } else {
        (boxp - startp) / (endp - startp)
    };
    if hit >= 0.0 {
        let hit_pos = start + dir * hit;
        let d1 = Vector3::dot(hit_pos, other1);
        let d2 = Vector3::dot(hit_pos, other2);
        if d1 >= 0.0 && d2 >= 0.0 && d1 <= other1.powered_length() && d2 <= other2.powered_length()
        {
            return Some(hit_pos);
        }
    }
    None
}

impl std::ops::Mul<Matrix4> for OBB3 {
    type Output = OBB3;
    fn mul(self, mm: Matrix4) -> OBB3 {
        OBB3::new(self.m * mm)
    }
}

impl std::ops::Mul<OBB3> for Matrix4 {
    type Output = OBB3;
    fn mul(self, b: OBB3) -> OBB3 {
        OBB3::new(self * b.m)
    }
}

// ---------------------------------------------------------------------------
// Quaternion
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Quaternion {
    /// `(i, j, k, real)`
    pub v: Vector4,
}

impl Quaternion {
    pub const fn new(i: f32, j: f32, k: f32, real: f32) -> Self {
        Self {
            v: Vector4::make(i, j, k, real),
        }
    }
    pub const fn from_vector(v: Vector4) -> Self {
        Self { v }
    }
    pub fn conjugate(self) -> Self {
        Self::new(-self.v.x, -self.v.y, -self.v.z, self.v.w)
    }
    pub fn normalize(self) -> Self {
        Self::from_vector(self.v.normalize())
    }

    /// Real power of a unit quaternion.
    pub fn powf(self, r: f32) -> Self {
        let theta = self.v.w.acos() * r;
        let mut vv = self.v;
        vv.w = 1.0e-30;
        vv = vv.normalize();
        let new_cos = theta.cos();
        let new_sin = theta.sin();
        vv *= new_sin;
        vv.w = new_cos;
        Self::from_vector(vv)
    }

    pub fn apply(self, v: Vector3) -> Vector3 {
        let q = self * Quaternion::new(v.x, v.y, v.z, 0.0) * self.conjugate();
        Vector3::make(q.v.x, q.v.y, q.v.z)
    }

    pub fn encode_rotation(self) -> Vector3 {
        if self.v.w > 0.0 {
            Vector3::make(self.v.x, self.v.y, self.v.z)
        } else {
            -Vector3::make(self.v.x, self.v.y, self.v.z)
        }
    }

    pub fn decode_rotation(v: Vector3) -> Self {
        let s = v.x * v.x + v.y * v.y + v.z * v.z;
        Quaternion::new(v.x, v.y, v.z, (1.0 - s).sqrt())
    }

    /// Creates a quaternion from a rotation axis vector whose length is radians.
    pub fn make_rotation(axis: Vector3) -> Self {
        let ln = axis.length();
        let mut norm = axis.normalize();
        let c = (ln * 0.5).cos();
        let s = -(ln * 0.5).sin();
        norm *= s;
        Quaternion::new(norm.x, norm.y, norm.z, c)
    }

    pub fn to_rotation_matrix(self) -> Matrix4 {
        let a = self.v.w;
        let b = self.v.x;
        let c = self.v.y;
        let d = self.v.z;
        let aa = a * a;
        let bb = b * b;
        let cc = c * c;
        let dd = d * d;
        Matrix4::new(
            aa + bb - cc - dd,
            2.0 * (b * c + a * d),
            2.0 * (b * d - a * c),
            0.0,
            2.0 * (b * c - a * d),
            aa - bb + cc - dd,
            2.0 * (c * d + a * b),
            0.0,
            2.0 * (b * d + a * c),
            2.0 * (c * d - a * b),
            aa - bb - cc + dd,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        )
    }

    pub fn from_rotation_matrix(m: &Matrix4, normalize: bool) -> Self {
        let mut axis1 = m.get_axis(0);
        let mut axis2 = m.get_axis(1);
        let mut axis3 = m.get_axis(2);
        if normalize {
            axis1 = axis1.normalize();
            axis2 = axis2.normalize();
            axis3 = axis3.normalize();
        }

        let trace = axis1.x + axis2.y + axis3.z + 1.0;
        let trace2 = axis1.x - axis2.y - axis3.z + 1.0;
        if trace > trace2 {
            let w = 0.5 * trace.sqrt();
            let s = 0.25 / w;
            Quaternion::new(
                s * (axis2.z - axis3.y),
                s * (axis3.x - axis1.z),
                s * (axis1.y - axis2.x),
                w,
            )
        } else {
            let w = 0.5 * trace2.sqrt();
            let s = 0.25 / w;
            Quaternion::new(
                w,
                s * (axis1.y + axis2.x),
                s * (axis3.x + axis1.z),
                s * (axis2.z - axis3.y),
            )
        }
    }
}

impl std::ops::Mul for Quaternion {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        let a = self.v;
        let b = o.v;
        Quaternion::new(
            a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
            a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        )
    }
}

impl std::ops::MulAssign for Quaternion {
    fn mul_assign(&mut self, o: Self) {
        *self = *self * o;
    }
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

/// Removes `index` by replacing it with the last element (order is not kept).
pub fn fast_erase<T>(vec: &mut Vec<T>, index: usize) {
    assert!(index < vec.len());
    let last = vec.len() - 1;
    if index < last {
        vec.swap(index, last);
    }
    vec.pop();
}

pub fn mix_f32(a: f32, b: f32, frac: f32) -> f32 {
    a + (b - a) * frac
}
pub fn mix_vector2(a: Vector2, b: Vector2, frac: f32) -> Vector2 {
    a + (b - a) * frac
}
pub fn mix_vector3(a: Vector3, b: Vector3, frac: f32) -> Vector3 {
    a + (b - a) * frac
}

/// Returns true if any portion of the box is on the positive side of the plane.
pub fn plane_cull_test(plane: &Plane3, b: &AABB3) -> bool {
    let test_vertex = if plane.n.x >= 0.0 {
        if plane.n.y >= 0.0 {
            if plane.n.z >= 0.0 {
                b.max
            } else {
                Vector3::make(b.max.x, b.max.y, b.min.z)
            }
        } else if plane.n.z >= 0.0 {
            Vector3::make(b.max.x, b.min.y, b.max.z)
        } else {
            Vector3::make(b.max.x, b.min.y, b.min.z)
        }
    } else if plane.n.y >= 0.0 {
        if plane.n.z >= 0.0 {
            Vector3::make(b.min.x, b.max.y, b.max.z)
        } else {
            Vector3::make(b.min.x, b.max.y, b.min.z)
        }
    } else if plane.n.z >= 0.0 {
        Vector3::make(b.min.x, b.min.y, b.max.z)
    } else {
        b.min
    };
    plane.get_distance_to(test_vertex) >= 0.0
}

pub fn smooth_step(v: f32) -> f32 {
    v * v * (3.0 - 2.0 * v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "{a} != {b}");
    }

    #[test]
    fn vector_basics() {
        let a = Vector3::make(1.0, 2.0, 3.0);
        let b = Vector3::make(4.0, 5.0, 6.0);
        assert_eq!(a + b, Vector3::make(5.0, 7.0, 9.0));
        assert_eq!(Vector3::dot(a, b), 32.0);
        assert_eq!(Vector3::cross(a, b), Vector3::make(-3.0, 6.0, -3.0));
        assert_eq!(a.manhattan_length(), 6.0);
        assert_eq!(a.chebyshev_length(), 3.0);
        assert_close(Vector3::make(3.0, 4.0, 0.0).length(), 5.0);
    }

    #[test]
    fn matrix_identity_and_translation() {
        let t = Matrix4::translate_xyz(2.0, 3.0, 4.0);
        let p = (t * Vector3::make(1.0, 1.0, 1.0)).xyz();
        assert_eq!(p, Vector3::make(3.0, 4.0, 5.0));
        assert_eq!(
            Matrix4::identity() * Matrix4::identity(),
            Matrix4::identity()
        );
    }

    #[test]
    fn matrix_inverse_roundtrip() {
        let m = Matrix4::translate_xyz(2.0, -3.0, 5.0)
            * Matrix4::rotate(Vector3::make(1.0, 2.0, 0.5), 0.7)
            * Matrix4::scale_xyz(2.0, 0.5, 3.0);
        let inv = m.inversed();
        let p = Vector3::make(1.5, -2.0, 0.25);
        let back = (inv * (m * p)).xyz();
        assert_close(back.x, p.x);
        assert_close(back.y, p.y);
        assert_close(back.z, p.z);
    }

    #[test]
    fn quaternion_rotation() {
        let q = Quaternion::make_rotation(Vector3::make(0.0, 0.0, std::f32::consts::FRAC_PI_2));
        let v = q.apply(Vector3::make(1.0, 0.0, 0.0));
        assert_close(v.x, 0.0);
        assert_close(v.y, -1.0);
        assert_close(v.z, 0.0);
        let m = q.to_rotation_matrix();
        let q2 = Quaternion::from_rotation_matrix(&m, true);
        let v2 = q2.apply(Vector3::make(1.0, 0.0, 0.0));
        assert_close(v2.x, v.x);
        assert_close(v2.y, v.y);
    }

    #[test]
    fn plane_cull() {
        let plane = Plane3::new(0.0, 1.0, 0.0, 0.0);
        let inside = AABB3::from_xyzwhd(-1.0, 1.0, -1.0, 2.0, 2.0, 2.0);
        let outside = AABB3::from_xyzwhd(-1.0, -3.0, -1.0, 2.0, 2.0, 2.0);
        assert!(plane_cull_test(&plane, &inside));
        assert!(!plane_cull_test(&plane, &outside));
    }
}
