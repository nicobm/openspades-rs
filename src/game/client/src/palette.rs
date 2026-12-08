//! The block color palette from OpenSpades' `PaletteView.cpp`.
//!
//! Eight base hues, each expanded into four dark and four light shades, for
//! 64 colors. The values use the same 0..=255 component range as the wire's
//! `IntVector3` color.

use osp_core::math::IntVector3;

/// The default palette entry (the neutral gray in `PaletteView`).
pub const DEFAULT_BLOCK_COLOR_INDEX: usize = 3;

/// The eight base colors used by OpenSpades.
const BASE_COLORS: [IntVector3; 8] = [
    IntVector3::make(128, 128, 128),
    IntVector3::make(256, 0, 0),
    IntVector3::make(256, 128, 0),
    IntVector3::make(256, 256, 0),
    IntVector3::make(0, 256, 0),
    IntVector3::make(0, 256, 256),
    IntVector3::make(0, 0, 256),
    IntVector3::make(256, 0, 256),
];

fn component(value: i32) -> i32 {
    value.clamp(0, 255)
}

fn color(x: i32, y: i32, z: i32) -> IntVector3 {
    IntVector3::make(component(x), component(y), component(z))
}

/// Builds the 64-entry palette in the same order as `PaletteView.cpp`.
pub fn block_palette() -> Vec<IntVector3> {
    let mut colors = Vec::with_capacity(64);
    for base in BASE_COLORS {
        let b = [base.x, base.y, base.z];
        for scale in [1, 3, 5, 7] {
            colors.push(color(
                b[0] * scale / 8 - 1,
                b[1] * scale / 8 - 1,
                b[2] * scale / 8 - 1,
            ));
        }
        let rem = [256 - b[0], 256 - b[1], 256 - b[2]];
        for scale in [1, 3, 5, 7] {
            colors.push(color(
                b[0] + rem[0] * scale / 8 - 1,
                b[1] + rem[1] * scale / 8 - 1,
                b[2] + rem[2] * scale / 8 - 1,
            ));
        }
    }
    colors
}

/// The palette index for `color`, or the default for a color that is not one
/// of the palette entries (for example a server-provided custom color).
pub fn block_palette_index(color: IntVector3) -> usize {
    block_palette()
        .iter()
        .position(|entry| *entry == color)
        .unwrap_or(DEFAULT_BLOCK_COLOR_INDEX)
}

/// Moves the selected index by a palette step, wrapping around. Left/right
/// use ±1 and up/down use ±8, matching `PaletteView::KeyInput`.
pub fn step_block_palette(index: usize, step: i32) -> usize {
    ((index as i32 + step).rem_euclid(64)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_has_64_distinct_colors() {
        let palette = block_palette();
        assert_eq!(palette.len(), 64);
        let unique: std::collections::HashSet<_> =
            palette.iter().map(|c| (c.x, c.y, c.z)).collect();
        assert_eq!(unique.len(), 64);
        assert_eq!(
            palette[DEFAULT_BLOCK_COLOR_INDEX],
            IntVector3::make(111, 111, 111)
        );
    }

    #[test]
    fn stepping_wraps_in_both_directions() {
        assert_eq!(step_block_palette(0, -1), 63);
        assert_eq!(step_block_palette(63, 1), 0);
        assert_eq!(step_block_palette(2, -8), 58);
        assert_eq!(step_block_palette(58, 8), 2);
    }

    #[test]
    fn index_round_trips_and_unknown_colors_fall_back() {
        let palette = block_palette();
        for (index, color) in palette.iter().enumerate() {
            assert_eq!(block_palette_index(*color), index);
        }
        assert_eq!(
            block_palette_index(IntVector3::make(1, 2, 3)),
            DEFAULT_BLOCK_COLOR_INDEX
        );
    }
}
