//! The map and its tiles, as both painters receive them.

use bytemuck::{Pod, Zeroable};

/// The side of a tile, in texels.
pub const TILE: u32 = 32;
/// The number of terrains, and of layers in the tile atlas.
pub const TERRAINS: u32 = 18;
/// Mip levels of each tile: 32, 16, 8, 4, 2, 1.
pub const MIP_LEVELS: u32 = 6;

pub const TERRAIN_NAMES: [&str; TERRAINS as usize] = [
    "Unknown",
    "Water",
    "Open",
    "Field",
    "Rough",
    "Forest",
    "Heavy Forest",
    "Jungle",
    "Barren",
    "Desert",
    "Mountain",
    "Hill",
    "Marsh",
    "Swamp",
    "Road",
    "Village",
    "Town",
    "City",
];

/// A Kharnographer map: one terrain index (0–17) per cell, row by row.
pub struct Am1 {
    pub width: u32,
    pub height: u32,
    pub terrain: Vec<u8>,
}

impl Am1 {
    /// The terrain at a cell, if the cell is on the map.
    pub fn terrain_at(&self, x: f32, y: f32) -> Option<(u32, u32, u8)> {
        if x < 0.0 || y < 0.0 || x as u32 >= self.width || y as u32 >= self.height {
            return None;
        }
        let (x, y) = (x as u32, y as u32);
        Some((x, y, self.terrain[(y * self.width + x) as usize]))
    }
}

/// Reads the header and the terrain of each sector (Kharnographer's
/// docs/AM1_FORMAT.md): four header lines, then four lines per sector of which
/// the first is the terrain code, 1–18.
pub fn read_am1(path: &str) -> anyhow::Result<Am1> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.split("\r\n").collect();
    let width: u32 = lines[1].trim().parse()?;
    let height: u32 = lines[2].trim().parse()?;
    let mut terrain = Vec::with_capacity((width * height) as usize);
    for sector in 0..(width * height) as usize {
        let code: u8 = lines[4 + sector * 4].trim().parse()?;
        anyhow::ensure!(
            (1..=18).contains(&code),
            "terrain {code} at sector {sector}"
        );
        terrain.push(code - 1);
    }
    Ok(Am1 {
        width,
        height,
        terrain,
    })
}

/// Each terrain's tile, followed by its smaller mip levels.
pub type Tiles = Vec<Vec<image::RgbaImage>>;

/// One 32×32 RGBA tile per terrain from a QuestOR strip, with its mip chain.
///
/// The strip's slots follow Kharnographer's terrain order, except that slot 14
/// is empty: QuestOR draws roads as strokes over it, as Kharnographer does.
pub fn read_tiles(path: &str) -> anyhow::Result<Tiles> {
    let strip = image::open(path)?.to_rgba8();
    anyhow::ensure!(strip.width() >= TERRAINS * TILE && strip.height() >= TILE);
    Ok((0..TERRAINS)
        .map(|layer| {
            let base = image::imageops::crop_imm(&strip, layer * TILE, 0, TILE, TILE).to_image();
            let mut chain = vec![base];
            for level in 1..MIP_LEVELS {
                let side = TILE >> level;
                let next = image::imageops::resize(
                    &chain[0],
                    side,
                    side,
                    image::imageops::FilterType::Triangle,
                );
                chain.push(next);
            }
            chain
        })
        .collect())
}

/// The shaders' view of the map. Must match `View` in `map.wgsl` and `map.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ViewUniform {
    /// Map cell coordinates at the element's top-left pixel. Fractional.
    pub origin: [f32; 2],
    /// The element's top-left corner, in physical pixels.
    pub bounds_origin: [f32; 2],
    pub tiles_per_pixel: f32,
    /// The atlas mip level to sample: log2 of texels per pixel.
    pub atlas_lod: f32,
    pub map_size: [u32; 2],
}
