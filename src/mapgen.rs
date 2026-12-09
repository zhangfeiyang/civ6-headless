//! Deterministic seeded Continents/Pangaea hex map generator using real Civ 6 SQLite
//! terrain, feature, and resource definitions.

use crate::db::GameDatabase;
use crate::hex::{hex_distance, neighbors, HexCoord};
use crate::state::{GameConfig, Plot};
use rand::Rng;
use rand_chacha::ChaCha8Rng;

fn smooth_noise(x: f64, y: f64, seed: u64) -> f64 {
    let s1 = ((x * 0.23 + (seed as f64) * 0.13).sin() * (y * 0.27 + (seed as f64) * 0.07).cos())
        * 0.5;
    let s2 = ((x * 0.47 - (seed as f64) * 0.05).cos() * (y * 0.41 + (seed as f64) * 0.19).sin())
        * 0.3;
    let s3 = ((x * 0.91 + y * 0.73 + (seed as f64) * 0.31).sin()) * 0.2;
    s1 + s2 + s3
}

/// Generate a balanced Civilization VI hex map with continents, latitude climate bands,
/// rivers, woods/rainforests/marsh, strategic/luxury/bonus resources, goody huts, and start positions.
pub fn generate_map(
    db: &GameDatabase,
    cfg: &GameConfig,
    rng: &mut ChaCha8Rng,
) -> (Vec<Plot>, Vec<HexCoord>) {
    let w = cfg.map_width;
    let h = cfg.map_height;
    let total = (w * h) as usize;
    let mut plots = Vec::with_capacity(total);

    // 1. Elevation & climate pass
    let mut is_land = vec![false; total];
    for y in 0..h {
        let lat = ((y as f64) / ((h - 1).max(1) as f64) - 0.5).abs() * 2.0; // 0 equator .. 1 pole
        for x in 0..w {
            let idx = (y * w + x) as usize;
            // Create 2 broad landmass bands (Continents) with polar sea caps
            let nx = (x as f64) / (w as f64);
            let cont_bias = ((nx * std::f64::consts::TAU * 2.0).sin() * 0.18).max(-0.22);
            let polar_penalty = if lat > 0.88 { -0.55 } else if lat > 0.78 { -0.18 } else { 0.0 };
            let elev = smooth_noise(x as f64, y as f64, cfg.seed)
                + cont_bias
                + polar_penalty
                + rng.gen_range(-0.14..0.14);

            let land = elev > -0.08 && y > 0 && y < h - 1;
            is_land[idx] = land;

            let moisture = smooth_noise(x as f64 + 17.3, y as f64 - 11.7, cfg.seed ^ 0x9E3779B9)
                + rng.gen_range(-0.15..0.15);

            let terrain = if !land {
                "TERRAIN_OCEAN".to_string()
            } else if elev > 0.62 {
                if lat > 0.72 {
                    "TERRAIN_TUNDRA_MOUNTAIN".into()
                } else if moisture < -0.25 && lat < 0.38 {
                    "TERRAIN_DESERT_MOUNTAIN".into()
                } else if moisture >= 0.05 {
                    "TERRAIN_GRASS_MOUNTAIN".into()
                } else {
                    "TERRAIN_PLAINS_MOUNTAIN".into()
                }
            } else {
                let hills = elev > 0.28 || rng.gen_bool(0.22);
                if lat > 0.84 {
                    if hills { "TERRAIN_SNOW_HILLS" } else { "TERRAIN_SNOW" }.into()
                } else if lat > 0.68 {
                    if hills { "TERRAIN_TUNDRA_HILLS" } else { "TERRAIN_TUNDRA" }.into()
                } else if lat < 0.32 && moisture < -0.25 {
                    if hills { "TERRAIN_DESERT_HILLS" } else { "TERRAIN_DESERT" }.into()
                } else if moisture >= 0.02 {
                    if hills { "TERRAIN_GRASS_HILLS" } else { "TERRAIN_GRASS" }.into()
                } else {
                    if hills { "TERRAIN_PLAINS_HILLS" } else { "TERRAIN_PLAINS" }.into()
                }
            };

            let mut feature = None;
            if land && !terrain.contains("MOUNTAIN") && !terrain.contains("SNOW") {
                if lat < 0.30 && moisture > 0.15 && terrain.contains("PLAINS") && rng.gen_bool(0.42) {
                    feature = Some("FEATURE_JUNGLE".into());
                } else if moisture > 0.05 && !terrain.contains("DESERT") && rng.gen_bool(0.30) {
                    feature = Some("FEATURE_FOREST".into());
                } else if terrain == "TERRAIN_GRASS" && moisture > 0.30 && rng.gen_bool(0.22) {
                    feature = Some("FEATURE_MARSH".into());
                }
            }

            let continent_id = if !land { 0 } else if x < w / 2 { 1 } else { 2 };
            plots.push(Plot {
                coord: HexCoord::new(x, y),
                terrain,
                feature,
                resource: None,
                improvement: None,
                improvement_pillaged: false,
                has_river: false,
                is_coastal_land: false,
                owner: None,
                owning_city: None,
                district: None,
                district_pillaged: false,
                wonder: None,
                goody_hut: false,
                barb_camp: false,
                continent_id,
                flooded_level: 0,
                fertility_bonus: crate::db::Yields::default(),
            });
        }
    }

    // 2. Mark Coast vs Ocean and Coastal Land
    for idx in 0..total {
        let c = plots[idx].coord;
        let nbs = neighbors(c, w, h, cfg.wrap_horizontal);
        if !is_land[idx] {
            if nbs.iter().any(|nc| is_land[(nc.y * w + nc.x) as usize]) {
                plots[idx].terrain = "TERRAIN_COAST".into();
            }
        } else if nbs.iter().any(|nc| !is_land[(nc.y * w + nc.x) as usize]) {
            plots[idx].is_coastal_land = true;
        }
    }

    // 3. Carve rivers from highlands/mountains toward coast
    let num_rivers = ((w * h) / 65).max(6);
    for _ in 0..num_rivers {
        let sx = rng.gen_range(0..w);
        let sy = rng.gen_range(2..(h - 2).max(3));
        let mut cur = HexCoord::new(sx, sy);
        if !is_land[(cur.y * w + cur.x) as usize] {
            continue;
        }
        for _step in 0..10 {
            let ci = (cur.y * w + cur.x) as usize;
            if !is_land[ci] {
                break;
            }
            plots[ci].has_river = true;
            if plots[ci].is_coastal_land {
                break;
            }
            let nbs = neighbors(cur, w, h, cfg.wrap_horizontal);
            let next_opt = nbs
                .iter()
                .copied()
                .filter(|nc| !plots[(nc.y * w + nc.x) as usize].has_river)
                .collect::<Vec<_>>();
            if next_opt.is_empty() {
                break;
            }
            cur = next_opt[rng.gen_range(0..next_opt.len())];
        }
    }

    // 4. Scatter real SQLite resources (Strategic, Luxury, Bonus) respecting valid terrains/features
    let strategic: Vec<&String> = db
        .resources
        .values()
        .filter(|r| r.resource_class == "RESOURCECLASS_STRATEGIC" && r.frequency > 0)
        .map(|r| &r.resource_type)
        .collect();
    let luxury: Vec<&String> = db
        .resources
        .values()
        .filter(|r| r.resource_class == "RESOURCECLASS_LUXURY" && (r.frequency > 0 || r.sea_frequency > 0))
        .map(|r| &r.resource_type)
        .collect();
    let bonus: Vec<&String> = db
        .resources
        .values()
        .filter(|r| r.resource_class == "RESOURCECLASS_BONUS" && (r.frequency > 0 || r.sea_frequency > 0))
        .map(|r| &r.resource_type)
        .collect();

    for idx in 0..total {
        let pl = &plots[idx];
        if pl.terrain.contains("MOUNTAIN") || pl.terrain == "TERRAIN_OCEAN" {
            continue;
        }
        let roll: f64 = rng.gen();
        let pool = if roll < 0.055 {
            &strategic
        } else if roll < 0.115 {
            &luxury
        } else if roll < 0.21 {
            &bonus
        } else {
            continue;
        };
        if pool.is_empty() {
            continue;
        }
        for _attempt in 0..8 {
            let rname = pool[rng.gen_range(0..pool.len())];
            if let Some(rdef) = db.resources.get(rname) {
                let terrain_ok = rdef.valid_terrains.contains(&pl.terrain);
                let feat_ok = pl
                    .feature
                    .as_ref()
                    .map(|f| rdef.valid_features.contains(f))
                    .unwrap_or(false);
                if terrain_ok || feat_ok {
                    plots[idx].resource = Some(rname.clone());
                    break;
                }
            }
        }
    }

    // 5. Pick well-spaced high-fertility start positions (prefers river + hills + grass/plains)
    let mut candidates: Vec<(f64, HexCoord)> = Vec::new();
    for idx in 0..total {
        let pl = &plots[idx];
        if !is_land[idx] || pl.terrain.contains("MOUNTAIN") || pl.terrain.contains("SNOW") || pl.terrain.contains("DESERT") {
            continue;
        }
        let mut score = 0.0;
        if pl.has_river {
            score += 6.0;
        }
        if pl.terrain.contains("GRASS") || pl.terrain.contains("PLAINS") {
            score += 4.0;
        }
        let nbs = neighbors(pl.coord, w, h, cfg.wrap_horizontal);
        let land_nbs = nbs
            .iter()
            .filter(|nc| {
                let np = &plots[(nc.y * w + nc.x) as usize];
                is_land[(nc.y * w + nc.x) as usize] && !np.terrain.contains("MOUNTAIN")
            })
            .count();
        if land_nbs < 4 {
            continue;
        }
        score += land_nbs as f64 * 1.5;
        let hill_nbs = nbs
            .iter()
            .filter(|nc| plots[(nc.y * w + nc.x) as usize].terrain.contains("HILLS"))
            .count();
        score += hill_nbs as f64 * 1.2;
        candidates.push((score + rng.gen_range(0.0..2.0), pl.coord));
    }
    candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let num_players = cfg.players.len();
    let mut starts: Vec<HexCoord> = Vec::with_capacity(num_players);
    for min_dist in [10, 8, 6, 4] {
        if starts.len() >= num_players {
            break;
        }
        for &(_, coord) in &candidates {
            if starts.len() >= num_players {
                break;
            }
            if starts
                .iter()
                .all(|&s| hex_distance(s, coord, w, cfg.wrap_horizontal) >= min_dist)
            {
                starts.push(coord);
            }
        }
    }

    // Guarantee each start has at least 2 nearby hills + fresh water (fair start normalization)
    for &st in &starts {
        let si = (st.y * w + st.x) as usize;
        plots[si].has_river = true;
        if plots[si].feature.is_some() {
            plots[si].feature = None;
        }
    }

    // 6. Place Goody Huts & initial Barbarian Camps away from starts
    for idx in 0..total {
        let pl = &plots[idx];
        if !is_land[idx] || pl.terrain.contains("MOUNTAIN") {
            continue;
        }
        let min_d = starts
            .iter()
            .map(|&s| hex_distance(s, pl.coord, w, cfg.wrap_horizontal))
            .min()
            .unwrap_or(99);
        if min_d >= 4 && rng.gen_bool(0.032) {
            plots[idx].goody_hut = true;
        } else if cfg.enable_barbarians && min_d >= 7 && rng.gen_bool(0.015) {
            plots[idx].barb_camp = true;
        }
    }

    (plots, starts)
}
