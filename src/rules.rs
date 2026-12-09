//! Core headless Civilization VI simulation rules engine (Phase 1).
//!
//! 100% data-driven from `GameDatabase` (`DebugGameplay.sqlite`) and `modifiers.rs`.
//! Supports deterministic seeded replay, strict Fog-of-War observations, Babylon 100% Eurekas,
//! Deity AI bonuses, district adjacency & cost locking, combat, trade, barbarians, and 4 victory types.

use crate::actions::{Action, ActionResult};
use crate::db::{GameDatabase, Yields};
use crate::hex::{hex_distance, hex_spiral, neighbors, HexCoord};
use crate::mapgen::generate_map;
use crate::modifiers::{
    collect_player_modifiers, evaluate_city_modifiers_full, evaluate_combat_modifiers,
    evaluate_unit_prod_modifier, has_hammurabi_free_building, tech_boost_percent,
};
use crate::phase2::build_initial_gp_pool;
use crate::state::{
    AgeType, BarbarianClan, City, CityId, CityStateRuntime, ClimateState, DiploRelation,
    GameConfig, GameState, GovernorState, PlacedDistrict, Player, PlayerId, PlayerTurnMetrics,
    ProductionItem, SpyMission, TradeRoute, TurnRecord, Unit, UnitId, VictoryResult,
    WorldCongressState, ZombieState,
};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerObservation {
    pub turn: i32,
    pub max_turns: i32,
    pub player_id: PlayerId,
    pub civ_type: String,
    pub leader_type: String,
    pub alive: bool,
    pub victory: Option<VictoryResult>,
    pub gold: f64,
    pub gpt: f64,
    pub faith: f64,
    pub science: f64,
    pub culture: f64,
    pub production: f64,
    pub military_strength: i32,
    pub score: i32,
    pub current_tech: Option<String>,
    pub current_civic: Option<String>,
    pub techs_unlocked: Vec<String>,
    pub civics_unlocked: Vec<String>,
    pub available_techs: Vec<String>,
    pub available_civics: Vec<String>,
    pub government: String,
    pub slotted_policies: Vec<String>,
    pub strategic_stockpile: HashMap<String, i32>,
    pub cities: Vec<City>,
    pub units: Vec<Unit>,
    pub visible_enemy_units: Vec<VisibleUnitInfo>,
    pub visible_enemy_cities: Vec<VisibleCityInfo>,
    pub visible_barb_camps: Vec<HexCoord>,
    pub visible_goody_huts: Vec<HexCoord>,
    pub revealed_count: usize,
    pub total_plots: usize,
    pub diplomacy: HashMap<PlayerId, DiploRelation>,
    pub recent_events: Vec<String>,
    // Phase 2 Observations
    pub global_era: i32,
    pub era_score: i32,
    pub age: AgeType,
    pub commemoration: Option<String>,
    pub available_governor_titles: i32,
    pub governors: HashMap<String, GovernorState>,
    pub pantheon: Option<String>,
    pub founded_religion: Option<u8>,
    pub gp_points: HashMap<String, f64>,
    pub recruited_gp: Vec<String>,
    pub tourism_per_turn: f64,
    pub visiting_tourists: i32,
    pub domestic_tourists: i32,
    pub diplomatic_favor: f64,
    pub diplo_vp: i32,
    pub spy_cap: i32,
    pub spy_missions: Vec<SpyMission>,
    pub climate_phase: i32,
    pub total_co2: f64,
    pub wc_next_session: i32,
    pub wc_sessions: i32,
    // Phase 3 Observations
    pub envoys: i32,
    pub suzerain_count: usize,
    pub city_states: Vec<CityStateRuntime>,
    pub barbarian_clans: Vec<BarbarianClan>,
    pub industries_built: Vec<String>,
    pub corporations_built: Vec<String>,
    pub monopolies_held: Vec<String>,
    pub zombie_deaths: i32,
    pub zombie_cs_vs_human: i32,
    pub zombies_killed: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisibleUnitInfo {
    pub id: UnitId,
    pub owner: PlayerId,
    pub unit_type: String,
    pub coord: HexCoord,
    pub hp: i32,
    pub max_hp: i32,
    pub is_barbarian: bool,
    pub at_war: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisibleCityInfo {
    pub id: CityId,
    pub owner: PlayerId,
    pub name: String,
    pub coord: HexCoord,
    pub hp: i32,
    pub wall_hp: i32,
    pub population: i32,
    pub is_original_capital: bool,
    pub at_war: bool,
}

pub struct GameEngine {
    pub db: Arc<GameDatabase>,
    pub state: GameState,
    pub rng: ChaCha8Rng,
    pub speed_mult: f64,
    pub diff_index: i32,
    pub max_turns: i32,
}

impl GameEngine {
    pub fn new(db: Arc<GameDatabase>, config: GameConfig) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(config.seed);
        let speed_def = db
            .game_speeds
            .get(&config.game_speed)
            .cloned()
            .unwrap_or(crate::db::GameSpeedDef {
                speed_type: "GAMESPEED_STANDARD".into(),
                cost_multiplier: 100,
                max_turns: 500,
            });
        let speed_mult = (speed_def.cost_multiplier as f64) / 100.0;
        let max_turns = if config.max_turns > 0 {
            config.max_turns
        } else {
            speed_def.max_turns
        };
        let diff_index = db.difficulty_index(&config.difficulty);

        let (plots, starts) = generate_map(&db, &config, &mut rng);

        let mut players: Vec<Player> = Vec::new();
        for (idx, ps) in config.players.iter().enumerate() {
            let pid = idx as PlayerId;
            let traits = db.collect_traits(&ps.civ_type, &ps.leader_type);
            players.push(Player {
                id: pid,
                civ_type: ps.civ_type.clone(),
                leader_type: ps.leader_type.clone(),
                is_human: ps.is_human,
                is_barbarian: false,
                is_free_city_faction: false,
                alive: true,
                traits,
                active_modifiers: Vec::new(),
                gold: if !ps.is_human && diff_index > 3 {
                    ((diff_index - 3) * 30) as f64
                } else {
                    0.0
                },
                faith: 0.0,
                last_yields: Yields::default(),
                net_gpt: 0.0,
                envoys: 0,
                techs_unlocked: HashSet::new(),
                tech_boosts: HashSet::new(),
                tech_progress: HashMap::new(),
                current_tech: None,
                civics_unlocked: HashSet::new(),
                civic_boosts: HashSet::new(),
                civic_progress: HashMap::new(),
                current_civic: Some("CIVIC_CODE_OF_LAWS".into()),
                government: "GOVERNMENT_CHIEFDOM".into(),
                slotted_policies: Vec::new(),
                strategic_stockpile: HashMap::new(),
                strategic_shortage: HashSet::new(),
                luxury_owned: HashSet::new(),
                revealed_plots: HashSet::new(),
                visible_plots: HashSet::new(),
                diplo: HashMap::new(),
                barbs_killed: 0,
                units_killed: 0,
                units_lost: 0,
                improvements_built: HashMap::new(),
                districts_built_first_time: HashSet::new(),
                wonders_built: 0,
                space_projects_done: 0,
                science_victory_points: 0.0,
                science_vp_per_turn: 1.0,
                military_strength: 0,
                score: 0,
                era_index: 0,
                governor_titles_earned: 0,
                governor_titles_spent: 0,
                governors: HashMap::new(),
                era_score: 0,
                age: AgeType::Normal,
                commemoration: None,
                moments_earned: HashSet::new(),
                pantheon: None,
                founded_religion: None,
                gp_points: HashMap::new(),
                recruited_gp: Vec::new(),
                lifetime_culture: 0.0,
                tourism_per_turn: 0.0,
                lifetime_tourism_by_target: HashMap::new(),
                domestic_tourists: 0,
                visiting_tourists: 0,
                diplomatic_favor: 0.0,
                diplo_vp: 0,
                spy_cap: 0,
                spy_missions: Vec::new(),
                co2_emitted: 0.0,
                influence_points: 0.0,
                suzerain_count: 0,
                industries_built: Vec::new(),
                corporations_built: Vec::new(),
                monopolies_held: Vec::new(),
                products_owned: 0,
                zombies_killed: 0,
            });
        }

        // Free Cities faction
        let free_pid = players.len() as PlayerId;
        players.push(Player {
            id: free_pid,
            civ_type: "CIVILIZATION_FREE_CITIES".into(),
            leader_type: "LEADER_FREE_CITIES".into(),
            is_human: false,
            is_barbarian: false,
            is_free_city_faction: true,
            alive: true,
            traits: Vec::new(),
            active_modifiers: Vec::new(),
            gold: 0.0,
            faith: 0.0,
            last_yields: Yields::default(),
            net_gpt: 0.0,
            envoys: 0,
            techs_unlocked: HashSet::new(),
            tech_boosts: HashSet::new(),
            tech_progress: HashMap::new(),
            current_tech: None,
            civics_unlocked: HashSet::new(),
            civic_boosts: HashSet::new(),
            civic_progress: HashMap::new(),
            current_civic: None,
            government: "GOVERNMENT_CHIEFDOM".into(),
            slotted_policies: Vec::new(),
            strategic_stockpile: HashMap::new(),
            strategic_shortage: HashSet::new(),
            luxury_owned: HashSet::new(),
            revealed_plots: HashSet::new(),
            visible_plots: HashSet::new(),
            diplo: HashMap::new(),
            barbs_killed: 0,
            units_killed: 0,
            units_lost: 0,
            improvements_built: HashMap::new(),
            districts_built_first_time: HashSet::new(),
            wonders_built: 0,
            space_projects_done: 0,
            science_victory_points: 0.0,
            science_vp_per_turn: 1.0,
            military_strength: 0,
            score: 0,
            era_index: 0,
            governor_titles_earned: 0,
            governor_titles_spent: 0,
            governors: HashMap::new(),
            era_score: 0,
            age: AgeType::Normal,
            commemoration: None,
            moments_earned: HashSet::new(),
            pantheon: None,
            founded_religion: None,
            gp_points: HashMap::new(),
            recruited_gp: Vec::new(),
            lifetime_culture: 0.0,
            tourism_per_turn: 0.0,
            lifetime_tourism_by_target: HashMap::new(),
            domestic_tourists: 0,
            visiting_tourists: 0,
            diplomatic_favor: 0.0,
            diplo_vp: 0,
            spy_cap: 0,
            spy_missions: Vec::new(),
            co2_emitted: 0.0,
            influence_points: 0.0,
            suzerain_count: 0,
            industries_built: Vec::new(),
            corporations_built: Vec::new(),
            monopolies_held: Vec::new(),
            products_owned: 0,
            zombies_killed: 0,
        });

        // Barbarian player at last slot
        let barb_pid = players.len() as PlayerId;
        players.push(Player {
            id: barb_pid,
            civ_type: "CIVILIZATION_BARBARIAN".into(),
            leader_type: "LEADER_BARBARIAN".into(),
            is_human: false,
            is_barbarian: true,
            is_free_city_faction: false,
            alive: config.enable_barbarians,
            traits: Vec::new(),
            active_modifiers: Vec::new(),
            gold: 0.0,
            faith: 0.0,
            last_yields: Yields::default(),
            net_gpt: 0.0,
            envoys: 0,
            techs_unlocked: HashSet::new(),
            tech_boosts: HashSet::new(),
            tech_progress: HashMap::new(),
            current_tech: None,
            civics_unlocked: HashSet::new(),
            civic_boosts: HashSet::new(),
            civic_progress: HashMap::new(),
            current_civic: None,
            government: "GOVERNMENT_CHIEFDOM".into(),
            slotted_policies: Vec::new(),
            strategic_stockpile: HashMap::new(),
            strategic_shortage: HashSet::new(),
            luxury_owned: HashSet::new(),
            revealed_plots: HashSet::new(),
            visible_plots: HashSet::new(),
            diplo: HashMap::new(),
            barbs_killed: 0,
            units_killed: 0,
            units_lost: 0,
            improvements_built: HashMap::new(),
            districts_built_first_time: HashSet::new(),
            wonders_built: 0,
            space_projects_done: 0,
            science_victory_points: 0.0,
            science_vp_per_turn: 1.0,
            military_strength: 0,
            score: 0,
            era_index: 0,
            governor_titles_earned: 0,
            governor_titles_spent: 0,
            governors: HashMap::new(),
            era_score: 0,
            age: AgeType::Normal,
            commemoration: None,
            moments_earned: HashSet::new(),
            pantheon: None,
            founded_religion: None,
            gp_points: HashMap::new(),
            recruited_gp: Vec::new(),
            lifetime_culture: 0.0,
            tourism_per_turn: 0.0,
            lifetime_tourism_by_target: HashMap::new(),
            domestic_tourists: 0,
            visiting_tourists: 0,
            diplomatic_favor: 0.0,
            diplo_vp: 0,
            spy_cap: 0,
            spy_missions: Vec::new(),
            co2_emitted: 0.0,
            influence_points: 0.0,
            suzerain_count: 0,
            industries_built: Vec::new(),
            corporations_built: Vec::new(),
            monopolies_held: Vec::new(),
            products_owned: 0,
            zombies_killed: 0,
        });

        let gp_pool = build_initial_gp_pool(&db);
        let state = GameState {
            map_width: config.map_width,
            map_height: config.map_height,
            config,
            turn: 1,
            active_player: 0,
            plots,
            players,
            cities: HashMap::new(),
            units: HashMap::new(),
            trade_routes: Vec::new(),
            next_city_id: 1,
            next_unit_id: 1,
            next_spy_id: 1,
            wonders_claimed: HashSet::new(),
            victory: None,
            history: Vec::new(),
            event_log: Vec::new(),
            global_era: 0,
            next_era_turn: ((40.0 * speed_mult).round() as i32).max(20),
            religions: Vec::new(),
            gp_pool,
            gp_claimed: HashSet::new(),
            climate: ClimateState::default(),
            world_congress: WorldCongressState {
                next_session_turn: ((60.0 * speed_mult).round() as i32).max(30),
                ..Default::default()
            },
            city_states: Vec::new(),
            barbarian_clans: Vec::new(),
            next_clan_id: 1,
            products: Vec::new(),
            zombies: ZombieState::default(),
        };

        let mut engine = Self {
            db,
            state,
            rng,
            speed_mult,
            diff_index,
            max_turns,
        };

        // Spawn starting units per SQLite MajorStartingUnits (exact Deity extra Settlers/Warriors/Builders!)
        let major_count = engine.major_player_count();
        for pid in 0..major_count {
            let Some(&start) = starts.get(pid as usize) else {
                continue;
            };
            let is_ai = !engine.state.players[pid as usize].is_human;
            let mut to_spawn: Vec<String> = Vec::new();
            for su in &engine.db.starting_units {
                if su.era != "ERA_ANCIENT" {
                    continue;
                }
                if su.ai_only && !is_ai {
                    continue;
                }
                let count = if let Some(ref min_d) = su.min_difficulty {
                    let min_idx = engine.db.difficulty_index(min_d);
                    if engine.diff_index < min_idx {
                        0
                    } else {
                        su.quantity
                            + (((engine.diff_index - min_idx) as f64) * su.difficulty_delta).floor()
                                as i32
                    }
                } else {
                    su.quantity
                };
                for _ in 0..count.max(0) {
                    to_spawn.push(su.unit_type.clone());
                }
            }
            if to_spawn.is_empty() {
                to_spawn.push("UNIT_SETTLER".into());
                to_spawn.push("UNIT_WARRIOR".into());
            }

            let ring = hex_spiral(
                start,
                2,
                engine.state.map_width,
                engine.state.map_height,
                engine.state.config.wrap_horizontal,
            );
            for (i, utype) in to_spawn.into_iter().enumerate() {
                let spot = if i == 0 {
                    start
                } else {
                    ring.iter()
                        .copied()
                        .find(|&c| engine.is_passable_land(c) && !engine.has_same_class_unit(c, &utype))
                        .unwrap_or(start)
                };
                engine.spawn_unit(pid, &utype, spot);
            }
            // Auto-select starting tech if none chosen
            engine.state.players[pid as usize].current_tech = Some("TECH_MINING".into());
        }

        // Spawn initial Barbarian guardians on camps
        if engine.state.config.enable_barbarians {
            let camp_coords: Vec<HexCoord> = engine
                .state
                .plots
                .iter()
                .filter(|pl| pl.barb_camp)
                .map(|pl| pl.coord)
                .collect();
            for c in camp_coords {
                engine.spawn_unit(barb_pid, "UNIT_WARRIOR", c);
            }
        }

        engine.init_phase3_world();
        engine.recompute_all_visibility();
        engine.recompute_all_yields_and_scores();
        engine.record_turn_telemetry();
        engine
    }

    pub fn major_player_count(&self) -> PlayerId {
        self.state
            .players
            .iter()
            .filter(|p| !p.is_barbarian && !p.is_free_city_faction)
            .count() as PlayerId
    }

    pub fn barb_player_id(&self) -> PlayerId {
        (self.state.players.len() - 1) as PlayerId
    }

    pub fn is_passable_land(&self, c: HexCoord) -> bool {
        let pl = self.state.plot(c);
        if let Some(t) = self.db.terrains.get(&pl.terrain) {
            if t.water || t.impassable || t.mountain {
                return false;
            }
        }
        if let Some(ref f) = pl.feature {
            if let Some(fd) = self.db.features.get(f) {
                if fd.impassable {
                    return false;
                }
            }
        }
        true
    }

    pub fn is_water(&self, c: HexCoord) -> bool {
        self.db
            .terrains
            .get(&self.state.plot(c).terrain)
            .map(|t| t.water)
            .unwrap_or(false)
    }

    fn has_same_class_unit(&self, c: HexCoord, unit_type: &str) -> bool {
        let fc = self
            .db
            .units
            .get(unit_type)
            .map(|u| u.formation_class.as_str())
            .unwrap_or("FORMATION_CLASS_LAND_COMBAT");
        self.state.units.values().any(|u| {
            u.coord == c
                && self
                    .db
                    .units
                    .get(&u.unit_type)
                    .map(|d| d.formation_class.as_str())
                    .unwrap_or("")
                    == fc
        })
    }

    pub fn spawn_unit(&mut self, owner: PlayerId, unit_type: &str, coord: HexCoord) -> UnitId {
        let ud = self.db.units.get(unit_type);
        let max_moves = ud.map(|u| u.base_moves as f64).unwrap_or(2.0);
        let charges = ud.map(|u| u.build_charges).unwrap_or(0);
        let spread = ud.map(|u| u.spread_charges).unwrap_or(0);
        let rel_id = self.state.players[owner as usize].founded_religion;
        let id = self.state.next_unit_id;
        self.state.next_unit_id += 1;
        self.state.units.insert(
            id,
            Unit {
                id,
                owner,
                unit_type: unit_type.to_string(),
                coord,
                hp: 100,
                max_hp: 100,
                moves: max_moves,
                max_moves,
                build_charges: charges,
                spread_charges: spread,
                religion_id: rel_id,
                xp: 0,
                level: 1,
                promotions: Vec::new(),
                fortify_turns: 0,
                has_attacked: false,
                acted_this_turn: false,
            },
        );
        id
    }

    /// Recompute Fog-of-War visibility for all players and detect first-contact meetings.
    pub fn recompute_all_visibility(&mut self) {
        let w = self.state.map_width;
        let h = self.state.map_height;
        let wrap = self.state.config.wrap_horizontal;

        for p in &mut self.state.players {
            p.visible_plots.clear();
        }

        // Cities reveal radius 2 + owned plots + adjacent to owned plots
        let city_anchors: Vec<(PlayerId, HexCoord)> = self
            .state
            .cities
            .values()
            .map(|c| (c.owner, c.coord))
            .collect();
        for (pid, coord) in city_anchors {
            for c in hex_spiral(coord, 2, w, h, wrap) {
                let idx = self.state.plot_index(c);
                let p = &mut self.state.players[pid as usize];
                p.visible_plots.insert(idx);
                p.revealed_plots.insert(idx);
            }
        }
        for (idx, pl) in self.state.plots.iter().enumerate() {
            if let Some(pid) = pl.owner {
                let p = &mut self.state.players[pid as usize];
                p.visible_plots.insert(idx);
                p.revealed_plots.insert(idx);
                for nb in neighbors(pl.coord, w, h, wrap) {
                    let nidx = (nb.y * w + nb.x) as usize;
                    p.visible_plots.insert(nidx);
                    p.revealed_plots.insert(nidx);
                }
            }
        }

        // Units reveal up to BaseSightRange (+1 on hills)
        let unit_anchors: Vec<(PlayerId, HexCoord, i32)> = self
            .state
            .units
            .values()
            .map(|u| {
                let base_sight = self
                    .db
                    .units
                    .get(&u.unit_type)
                    .map(|d| d.base_sight)
                    .unwrap_or(2);
                let hill_bonus = self
                    .db
                    .terrains
                    .get(&self.state.plot(u.coord).terrain)
                    .map(|t| if t.hills { 1 } else { 0 })
                    .unwrap_or(0);
                (u.owner, u.coord, (base_sight + hill_bonus).min(5))
            })
            .collect();

        for (pid, coord, sight) in unit_anchors {
            for c in hex_spiral(coord, sight, w, h, wrap) {
                let idx = self.state.plot_index(c);
                let p = &mut self.state.players[pid as usize];
                p.visible_plots.insert(idx);
                p.revealed_plots.insert(idx);
            }
        }

        // Detect first contact between major players
        let majors = self.major_player_count();
        let mut new_contacts: Vec<(PlayerId, PlayerId)> = Vec::new();
        for a in 0..majors {
            if !self.state.players[a as usize].alive {
                continue;
            }
            for b in (a + 1)..majors {
                if !self.state.players[b as usize].alive {
                    continue;
                }
                if self.state.players[a as usize]
                    .diplo
                    .get(&b)
                    .map(|d| d.met)
                    .unwrap_or(false)
                {
                    continue;
                }
                let sees_b = self.state.units.values().any(|u| {
                    u.owner == b
                        && self.state.players[a as usize]
                            .visible_plots
                            .contains(&self.state.plot_index(u.coord))
                }) || self.state.cities.values().any(|c| {
                    c.owner == b
                        && self.state.players[a as usize]
                            .visible_plots
                            .contains(&self.state.plot_index(c.coord))
                });
                if sees_b {
                    new_contacts.push((a, b));
                }
            }
        }

        for (a, b) in new_contacts {
            self.state.players[a as usize]
                .diplo
                .entry(b)
                .or_default()
                .met = true;
            self.state.players[b as usize]
                .diplo
                .entry(a)
                .or_default()
                .met = true;
            self.trigger_boost_by_class(a, "BOOST_TRIGGER_MEET_CIV");
            self.trigger_boost_by_class(b, "BOOST_TRIGGER_MEET_CIV");
            self.award_era_score(a, &format!("CONTACT_{b}"), 1);
            self.award_era_score(b, &format!("CONTACT_{a}"), 1);
            self.log_event(format!(
                "T{} CONTACT: P{}({}) met P{}({})",
                self.state.turn,
                a,
                self.state.players[a as usize].civ_type,
                b,
                self.state.players[b as usize].civ_type
            ));
        }
    }

    pub fn is_resource_visible_to(&self, pid: PlayerId, res: &str) -> bool {
        let Some(rdef) = self.db.resources.get(res) else {
            return false;
        };
        if let Some(ref pt) = rdef.prereq_tech {
            if !self.state.players[pid as usize].techs_unlocked.contains(pt) {
                return false;
            }
        }
        if let Some(ref pc) = rdef.prereq_civic {
            if !self.state.players[pid as usize].civics_unlocked.contains(pc) {
                return false;
            }
        }
        true
    }

    pub fn compute_plot_yields(&self, coord: HexCoord, viewer: PlayerId) -> Yields {
        let pl = self.state.plot(coord);
        if pl.flooded_level >= 2 {
            return Yields::default();
        }
        let mut y = Yields::default();
        if let Some(t) = self.db.terrains.get(&pl.terrain) {
            y.add(&t.base_yields);
        }
        y.add(&pl.fertility_bonus);
        if let Some(ref f) = pl.feature {
            if let Some(fd) = self.db.features.get(f) {
                y.add(&fd.base_yields);
            }
        }
        if let Some(ref r) = pl.resource {
            if self.is_resource_visible_to(viewer, r) {
                if let Some(rd) = self.db.resources.get(r) {
                    y.add(&rd.base_yields);
                }
            }
        }
        if let Some(ref imp) = pl.improvement {
            if !pl.improvement_pillaged {
                if let Some(id) = self.db.improvements.get(imp) {
                    y.add(&id.base_yields);
                }
                // Key tech scaling for Farms/Mines/Lumber Mills
                let p = &self.state.players[viewer as usize];
                if imp == "IMPROVEMENT_MINE" {
                    if p.techs_unlocked.contains("TECH_APPRENTICESHIP") {
                        y.production += 1.0;
                    }
                    if p.techs_unlocked.contains("TECH_INDUSTRIALIZATION") {
                        y.production += 1.0;
                    }
                } else if imp == "IMPROVEMENT_LUMBER_MILL"
                    && p.techs_unlocked.contains("TECH_STEEL")
                {
                    y.production += 1.0;
                }
            }
        }
        // City center guarantees at least 2 Food, 1 Production
        if pl.district.as_deref() == Some("DISTRICT_CITY_CENTER") {
            if y.food < 2.0 {
                y.food = 2.0;
            }
            if y.production < 1.0 {
                y.production = 1.0;
            }
        }
        y
    }

    /// Compute district adjacency yields directly from SQLite `District_Adjacencies` & `Adjacency_YieldChanges`.
    pub fn compute_district_adjacency(&self, dtype: &str, coord: HexCoord, owner: PlayerId) -> Yields {
        let mut y = Yields::default();
        let Some(dd) = self.db.districts.get(dtype) else {
            return y;
        };
        let nbs = neighbors(
            coord,
            self.state.map_width,
            self.state.map_height,
            self.state.config.wrap_horizontal,
        );
        let pl_here = self.state.plot(coord);

        for adj_id in &dd.adjacencies {
            let Some(adj) = self.db.adjacencies.get(adj_id) else {
                continue;
            };
            if adj.adjacent_river {
                if pl_here.has_river {
                    y.add_yield(&adj.yield_type, adj.yield_change as f64);
                }
                continue;
            }
            let mut matches = 0i32;
            for &nc in &nbs {
                let np = self.state.plot(nc);
                if adj.other_district_adjacent && np.district.is_some() {
                    matches += 1;
                } else if let Some(ref ad) = adj.adjacent_district {
                    if np.district.as_deref() == Some(ad.as_str()) {
                        matches += 1;
                    }
                } else if let Some(ref at) = adj.adjacent_terrain {
                    if np.terrain == *at {
                        matches += 1;
                    }
                } else if let Some(ref af) = adj.adjacent_feature {
                    if np.feature.as_deref() == Some(af.as_str()) {
                        matches += 1;
                    }
                } else if let Some(ref ai) = adj.adjacent_improvement {
                    if np.improvement.as_deref() == Some(ai.as_str()) {
                        matches += 1;
                    }
                } else if adj.adjacent_wonder && np.wonder.is_some() {
                    matches += 1;
                } else if adj.adjacent_natural_wonder {
                    if let Some(ref f) = np.feature {
                        if self
                            .db
                            .features
                            .get(f)
                            .map(|fd| fd.natural_wonder)
                            .unwrap_or(false)
                        {
                            matches += 1;
                        }
                    }
                } else if adj.adjacent_sea_resource {
                    if np.terrain == "TERRAIN_COAST" && np.resource.is_some() {
                        matches += 1;
                    }
                } else if adj.adjacent_resource {
                    if let Some(ref r) = np.resource {
                        if self.is_resource_visible_to(owner, r) {
                            matches += 1;
                        }
                    }
                } else if let Some(ref rc) = adj.adjacent_resource_class {
                    if let Some(ref r) = np.resource {
                        if self.is_resource_visible_to(owner, r)
                            && self
                                .db
                                .resources
                                .get(r)
                                .map(|rd| rd.resource_class == *rc)
                                .unwrap_or(false)
                        {
                            matches += 1;
                        }
                    }
                }
            }
            let grants = matches / adj.tiles_required.max(1);
            if grants > 0 {
                y.add_yield(&adj.yield_type, (grants * adj.yield_change) as f64);
            }
        }
        y
    }

    pub fn recompute_all_yields_and_scores(&mut self) {
        let majors = self.major_player_count();
        for pid in 0..majors {
            self.recompute_player_yields(pid);
        }
    }

    pub fn recompute_player_yields(&mut self, pid: PlayerId) {
        if !self.state.players[pid as usize].alive {
            return;
        }
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let city_ids: Vec<CityId> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.id)
            .collect();

        // Count owned luxuries & compute amenities
        let mut lux_set = HashSet::new();
        for pl in &self.state.plots {
            if pl.owner == Some(pid) && pl.improvement.is_some() && !pl.improvement_pillaged {
                if let Some(ref r) = pl.resource {
                    if let Some(rd) = self.db.resources.get(r) {
                        if rd.resource_class == "RESOURCECLASS_LUXURY" {
                            lux_set.insert(r.clone());
                        }
                    }
                }
            }
        }
        self.state.players[pid as usize].luxury_owned = lux_set;
        let lux_amenities = self.state.players[pid as usize].luxury_owned.len() as i32;

        let mut empire_yields = Yields::default();
        let mut total_maint = 0.0;
        let mut city_updates: Vec<(CityId, Yields, Vec<HexCoord>, f64, i32)> = Vec::new();

        for cid in city_ids {
            let city = &self.state.cities[&cid];
            let mut cy = Yields::default();

            // 1. City Center tile is always worked for free
            cy.add(&self.compute_plot_yields(city.coord, pid));

            // 2. Auto-assign `population` citizens to highest-value owned plots within 3 hexes
            let mut owned_plots: Vec<(f64, HexCoord, Yields)> = self
                .state
                .plots
                .iter()
                .filter(|pl| {
                    pl.owning_city == Some(cid)
                        && pl.coord != city.coord
                        && pl.district.is_none()
                        && pl.wonder.is_none()
                })
                .map(|pl| {
                    let py = self.compute_plot_yields(pl.coord, pid);
                    (py.total_value(), pl.coord, py)
                })
                .collect();
            owned_plots.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut worked = Vec::new();
            for (_, coord, py) in owned_plots.into_iter().take(city.population.max(0) as usize) {
                cy.add(&py);
                worked.push(coord);
            }

            // 3. Per-citizen base Science (+0.5) & Culture (+0.3) (Civ 6 official base)
            cy.science += city.population as f64 * 0.5;
            cy.culture += city.population as f64 * 0.3;

            // 4. Completed Districts adjacency + maintenance + housing + entertainment
            let center_pl = self.state.plot(city.coord);
            let mut housing = if center_pl.has_river {
                5.0
            } else if center_pl.is_coastal_land {
                3.0
            } else {
                2.0
            };
            let mut entertainment = if city.is_original_capital { 1 } else { 0 };
            for d in &city.districts {
                if !d.completed || d.pillaged {
                    continue;
                }
                cy.add(&self.compute_district_adjacency(&d.district_type, d.coord, pid));
                if let Some(dd) = self.db.districts.get(&d.district_type) {
                    housing += dd.housing as f64;
                    entertainment += dd.entertainment;
                    total_maint += dd.maintenance as f64;
                }
            }

            // 5. Buildings base yields + maintenance + housing + entertainment
            for b in &city.buildings {
                if let Some(bd) = self.db.buildings.get(b) {
                    cy.add(&bd.base_yields);
                    housing += bd.housing as f64;
                    entertainment += bd.entertainment;
                    total_maint += bd.maintenance as f64;
                }
            }

            // 6. Improvement housing
            for pl in self.state.plots.iter().filter(|pl| pl.owning_city == Some(cid)) {
                if let Some(ref imp) = pl.improvement {
                    if !pl.improvement_pillaged {
                        if let Some(id) = self.db.improvements.get(imp) {
                            housing += id.housing;
                        }
                    }
                }
            }

            // 7. Trade route yields originating from this city
            for tr in &self.state.trade_routes {
                if tr.origin_city == cid {
                    cy.add(&tr.yields);
                }
            }

            // 8. Live Modifier Engine (Phase 1 + Phase 2: yields, housing, amenities, power, governors, beliefs)
            let ceff = evaluate_city_modifiers_full(
                &self.db,
                &self.state,
                pid,
                city,
                &active_mods,
                self.diff_index,
            );
            cy.add(&ceff.flat);
            housing += ceff.housing;
            entertainment += ceff.amenities;
            let mod_pct = ceff.pct;

            // Amenities modifier (Civ 6: needed = floor((pop-1)/2))
            let needed = ((city.population - 1).max(0) / 2) as i32;
            let net_amen = (entertainment + lux_amenities) - needed;
            let amen_pct = if net_amen >= 3 {
                10.0
            } else if net_amen >= 1 {
                5.0
            } else if net_amen <= -3 {
                -15.0
            } else if net_amen <= -1 {
                -5.0
            } else {
                0.0
            };

            cy.food = (cy.food * (1.0 + mod_pct.food / 100.0)).max(0.0);
            cy.production = (cy.production * (1.0 + (mod_pct.production + amen_pct) / 100.0)).max(1.0);
            cy.gold = (cy.gold * (1.0 + (mod_pct.gold + amen_pct) / 100.0)).max(0.0);
            cy.science = (cy.science * (1.0 + (mod_pct.science + amen_pct) / 100.0)).max(0.5);
            cy.culture = (cy.culture * (1.0 + (mod_pct.culture + amen_pct) / 100.0)).max(0.3);
            cy.faith = (cy.faith * (1.0 + (mod_pct.faith + amen_pct) / 100.0)).max(0.0);

            empire_yields.add(&cy);
            city_updates.push((cid, cy, worked, housing, net_amen));
        }

        // Unit maintenance & military strength
        let mut mil_str = 0i32;
        for u in self.state.units.values().filter(|u| u.owner == pid) {
            if let Some(ud) = self.db.units.get(&u.unit_type) {
                total_maint += ud.maintenance as f64;
                let s = ud.combat.max(ud.ranged_combat).max(ud.bombard);
                if s > 0 {
                    mil_str += (s as f64 * (u.hp as f64 / u.max_hp.max(1) as f64)).round() as i32;
                }
            }
        }

        // Palace base gold/sci/cul fallback when 0 cities yet (Turn 1 pre-settle)
        if city_updates.is_empty() {
            empire_yields.gold += 5.0;
            empire_yields.science += 2.0;
            empire_yields.culture += 1.0;
        }
        // Phase 3: City-State 1/3/6 Envoy tier yields + Monopolies/Industries/Corporations Gold!
        empire_yields.add(&self.compute_city_state_envoy_yields(pid));
        let (mono_gold, _) = self.compute_monopoly_bonuses(pid);
        empire_yields.gold += mono_gold;

        for (cid, cy, worked, housing, net_amen) in city_updates {
            if let Some(c) = self.state.cities.get_mut(&cid) {
                c.last_yields = cy;
                c.worked_plots = worked;
                c.housing = housing;
                c.amenities = net_amen;
            }
        }

        let num_cities = self.state.cities.values().filter(|c| c.owner == pid).count() as i32;
        let total_pop: i32 = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.population)
            .sum();
        let num_districts: i32 = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.districts.len() as i32)
            .sum();

        let p = &mut self.state.players[pid as usize];
        p.last_yields = empire_yields.clone();
        p.net_gpt = empire_yields.gold - total_maint;
        p.military_strength = mil_str;
        // Official Civ 6 score components: Cities*5 + Pop*2 + Districts*4 + Techs*3 + Civics*3 + Wonders*15
        p.score = num_cities * 5
            + total_pop * 2
            + num_districts * 4
            + (p.techs_unlocked.len() as i32) * 3
            + (p.civics_unlocked.len() as i32) * 3
            + p.wonders_built * 15;
    }

    pub fn effective_tech_cost(&self, tech_type: &str) -> f64 {
        let base = self
            .db
            .technologies
            .get(tech_type)
            .map(|t| t.cost as f64)
            .unwrap_or(50.0);
        (base * self.speed_mult).max(1.0)
    }

    pub fn effective_civic_cost(&self, civic_type: &str) -> f64 {
        let base = self
            .db
            .civics
            .get(civic_type)
            .map(|c| c.cost as f64)
            .unwrap_or(20.0);
        (base * self.speed_mult).max(1.0)
    }

    pub fn effective_district_cost(&self, pid: PlayerId, dtype: &str) -> f64 {
        let base = self
            .db
            .districts
            .get(dtype)
            .map(|d| d.cost as f64)
            .unwrap_or(54.0);
        let p = &self.state.players[pid as usize];
        let tech_pct = p.techs_unlocked.len() as f64 / self.db.technologies.len().max(1) as f64;
        let civic_pct = p.civics_unlocked.len() as f64 / self.db.civics.len().max(1) as f64;
        let prog = tech_pct.max(civic_pct);
        (base * self.speed_mult * (1.0 + 9.0 * prog)).round()
    }

    pub fn can_research_tech(&self, pid: PlayerId, tech_type: &str) -> bool {
        let p = &self.state.players[pid as usize];
        let Some(td) = self.db.technologies.get(tech_type) else {
            return false;
        };
        if !td.repeatable && p.techs_unlocked.contains(tech_type) {
            return false;
        }
        td.prereqs.iter().all(|pr| p.techs_unlocked.contains(pr))
    }

    pub fn can_progress_civic(&self, pid: PlayerId, civic_type: &str) -> bool {
        let p = &self.state.players[pid as usize];
        let Some(cd) = self.db.civics.get(civic_type) else {
            return false;
        };
        if !cd.repeatable && p.civics_unlocked.contains(civic_type) {
            return false;
        }
        cd.prereqs.iter().all(|pr| p.civics_unlocked.contains(pr))
    }

    pub fn available_techs(&self, pid: PlayerId) -> Vec<String> {
        let mut out: Vec<(&String, i32)> = self
            .db
            .technologies
            .values()
            .filter(|t| self.can_research_tech(pid, &t.tech_type))
            .map(|t| (&t.tech_type, t.cost))
            .collect();
        out.sort_by_key(|&(_, cost)| cost);
        out.into_iter().map(|(s, _)| s.clone()).collect()
    }

    pub fn available_civics(&self, pid: PlayerId) -> Vec<String> {
        let mut out: Vec<(&String, i32)> = self
            .db
            .civics
            .values()
            .filter(|c| self.can_progress_civic(pid, &c.civic_type))
            .map(|c| (&c.civic_type, c.cost))
            .collect();
        out.sort_by_key(|&(_, cost)| cost);
        out.into_iter().map(|(s, _)| s.clone()).collect()
    }

    /// Apply a Tech Eureka or Civic Inspiration (respecting Babylon's 100% Eureka Modifier!).
    pub fn apply_tech_boost(&mut self, pid: PlayerId, tech_type: &str, base_pct: i32) {
        if self.state.players[pid as usize].techs_unlocked.contains(tech_type)
            || self.state.players[pid as usize].tech_boosts.contains(tech_type)
        {
            return;
        }
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let pct = tech_boost_percent(
            &self.db,
            &self.state,
            pid,
            base_pct,
            &active_mods,
            self.diff_index,
        );
        let cost = self.effective_tech_cost(tech_type);
        let boost_pts = cost * (pct as f64 / 100.0);
        let unlocked_now = {
            let p = &mut self.state.players[pid as usize];
            p.tech_boosts.insert(tech_type.to_string());
            let entry = p.tech_progress.entry(tech_type.to_string()).or_insert(0.0);
            *entry += boost_pts;
            *entry >= cost - 1e-6
        };
        if unlocked_now {
            self.unlock_tech(pid, tech_type);
            self.log_event(format!(
                "T{} EUREKA_UNLOCK: P{}({}) instantly unlocked {} ({}% boost)!",
                self.state.turn, pid, self.state.players[pid as usize].civ_type, tech_type, pct
            ));
        } else {
            self.log_event(format!(
                "T{} EUREKA: P{} boosted {} (+{}%)",
                self.state.turn, pid, tech_type, pct
            ));
        }
    }

    pub fn apply_civic_boost(&mut self, pid: PlayerId, civic_type: &str, base_pct: i32) {
        if self.state.players[pid as usize].civics_unlocked.contains(civic_type)
            || self.state.players[pid as usize].civic_boosts.contains(civic_type)
        {
            return;
        }
        let cost = self.effective_civic_cost(civic_type);
        let boost_pts = cost * (base_pct as f64 / 100.0);
        let unlocked_now = {
            let p = &mut self.state.players[pid as usize];
            p.civic_boosts.insert(civic_type.to_string());
            let entry = p.civic_progress.entry(civic_type.to_string()).or_insert(0.0);
            *entry += boost_pts;
            *entry >= cost - 1e-6
        };
        if unlocked_now {
            self.unlock_civic(pid, civic_type);
        }
    }

    pub fn unlock_tech(&mut self, pid: PlayerId, tech_type: &str) {
        let era_idx = self
            .db
            .technologies
            .get(tech_type)
            .and_then(|t| self.db.eras.get(&t.era_type))
            .copied()
            .unwrap_or(0);
        let p = &mut self.state.players[pid as usize];
        p.techs_unlocked.insert(tech_type.to_string());
        p.tech_progress.remove(tech_type);
        if era_idx > p.era_index {
            p.era_index = era_idx;
        }
        if p.current_tech.as_deref() == Some(tech_type) {
            p.current_tech = None;
        }
        // TECH_STEEL grants Urban Defenses (400 wall HP) to all owned cities!
        if tech_type == "TECH_STEEL" {
            for c in self.state.cities.values_mut().filter(|c| c.owner == pid) {
                c.max_wall_hp = c.max_wall_hp.max(400);
                c.wall_hp = c.wall_hp.max(400);
                c.wall_strength = c.wall_strength.max(10);
            }
        }
    }

    pub fn unlock_civic(&mut self, pid: PlayerId, civic_type: &str) {
        let p = &mut self.state.players[pid as usize];
        p.civics_unlocked.insert(civic_type.to_string());
        p.civic_progress.remove(civic_type);
        if p.current_civic.as_deref() == Some(civic_type) {
            p.current_civic = None;
        }
        self.on_civic_unlocked_phase2(pid, civic_type);
    }

    /// Evaluate SQLite `Boosts` matching the given event class/counts for player `pid`.
    pub fn trigger_boost_by_class(&mut self, pid: PlayerId, boost_class: &str) {
        let matches: Vec<(Option<String>, Option<String>, i32)> = self
            .db
            .boosts
            .iter()
            .filter(|b| b.boost_class == boost_class)
            .map(|b| (b.tech_type.clone(), b.civic_type.clone(), b.boost_pct))
            .collect();
        for (tt, ct, pct) in matches {
            if let Some(t) = tt {
                self.apply_tech_boost(pid, &t, pct);
            }
            if let Some(c) = ct {
                self.apply_civic_boost(pid, &c, pct);
            }
        }
    }

    pub fn check_all_count_boosts(&mut self, pid: PlayerId) {
        let p = &self.state.players[pid as usize];
        let city_count = self.state.cities.values().filter(|c| c.owner == pid).count() as i32;
        let max_pop = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.population)
            .max()
            .unwrap_or(0);
        let barbs_killed = p.barbs_killed;
        let wonders_built = p.wonders_built;

        let mut building_counts: HashMap<String, i32> = HashMap::new();
        let mut district_counts: HashMap<String, i32> = HashMap::new();
        let mut specialty_total = 0i32;
        for c in self.state.cities.values().filter(|c| c.owner == pid) {
            for b in &c.buildings {
                *building_counts.entry(b.clone()).or_insert(0) += 1;
            }
            for d in &c.districts {
                if d.completed {
                    *district_counts.entry(d.district_type.clone()).or_insert(0) += 1;
                    if d.district_type != "DISTRICT_CITY_CENTER" {
                        specialty_total += 1;
                    }
                }
            }
        }

        let mut unit_counts: HashMap<String, i32> = HashMap::new();
        for u in self.state.units.values().filter(|u| u.owner == pid) {
            *unit_counts.entry(u.unit_type.clone()).or_insert(0) += 1;
        }
        let imp_counts = self.state.players[pid as usize].improvements_built.clone();

        let mut improved_res: HashSet<String> = HashSet::new();
        for pl in &self.state.plots {
            if pl.owner == Some(pid) && pl.improvement.is_some() && !pl.improvement_pillaged {
                if let Some(ref r) = pl.resource {
                    improved_res.insert(r.clone());
                }
            }
        }

        let mut triggers: Vec<(Option<String>, Option<String>, i32)> = Vec::new();
        for b in &self.db.boosts {
            let hit = match b.boost_class.as_str() {
                "BOOST_TRIGGER_KILL_WITH" => {
                    b.tech_type.as_deref() == Some("TECH_BRONZE_WORKING") && barbs_killed >= 3
                }
                "BOOST_TRIGGER_NUM_IMPROVEMENTS" => b
                    .improvement_type
                    .as_ref()
                    .map(|it| *imp_counts.get(it).unwrap_or(&0) >= b.num_items.max(1))
                    .unwrap_or(false),
                "BOOST_TRIGGER_IMPROVE_SPECIFIC_RESOURCE" => b
                    .resource_type
                    .as_ref()
                    .map(|rt| improved_res.contains(rt))
                    .unwrap_or(false),
                "BOOST_TRIGGER_CONSTRUCT_BUILDING" => b
                    .building_type
                    .as_ref()
                    .map(|bt| *building_counts.get(bt).unwrap_or(&0) >= b.num_items.max(1))
                    .unwrap_or(false),
                "BOOST_TRIGGER_HAVE_X_DISTRICTS" => {
                    if let Some(ref dt) = b.district_type {
                        *district_counts.get(dt).unwrap_or(&0) >= b.num_items.max(1)
                    } else {
                        specialty_total >= b.num_items.max(1)
                    }
                }
                "BOOST_TRIGGER_OWN_X_UNITS_OF_TYPE" => b
                    .unit1_type
                    .as_ref()
                    .map(|ut| *unit_counts.get(ut).unwrap_or(&0) >= b.num_items.max(1))
                    .unwrap_or(false),
                "BOOST_TRIGGER_NUM_CITIES" => city_count >= b.num_items.max(1),
                "BOOST_TRIGGER_CITY_POPULATION" => max_pop >= b.num_items.max(1),
                "BOOST_TRIGGER_HAVE_WONDER_PAST_X_ERA" => wonders_built >= 1,
                _ => false,
            };
            if hit {
                triggers.push((b.tech_type.clone(), b.civic_type.clone(), b.boost_pct));
            }
        }
        for (tt, ct, pct) in triggers {
            if let Some(t) = tt {
                self.apply_tech_boost(pid, &t, pct);
            }
            if let Some(c) = ct {
                self.apply_civic_boost(pid, &c, pct);
            }
        }
    }

    pub fn log_event(&mut self, msg: String) {
        self.state.event_log.push(msg);
        if self.state.event_log.len() > 250 {
            let drain_n = self.state.event_log.len() - 200;
            self.state.event_log.drain(0..drain_n);
        }
    }

    /// Execute a single typed Player Action with full rule validation.
    pub fn step_action(&mut self, pid: PlayerId, action: Action) -> ActionResult {
        if self.state.victory.is_some() {
            return ActionResult::err("Game already ended");
        }
        if !self.state.players[pid as usize].alive {
            return ActionResult::err("Player is eliminated");
        }
        match action {
            Action::MoveUnit { unit_id, target } => self.act_move_unit(pid, unit_id, target),
            Action::AttackUnit { unit_id, target } => self.act_melee_attack(pid, unit_id, target),
            Action::RangedAttack { unit_id, target } => self.act_ranged_attack(pid, unit_id, target),
            Action::CityStrike { city_id, target } => self.act_city_strike(pid, city_id, target),
            Action::FoundCity { unit_id, name } => self.act_found_city(pid, unit_id, name),
            Action::BuildImprovement {
                unit_id,
                improvement_type,
            } => self.act_build_improvement(pid, unit_id, &improvement_type),
            Action::ChopFeature { unit_id } => self.act_chop_feature(pid, unit_id),
            Action::FortifyUnit { unit_id } => self.act_fortify(pid, unit_id),
            Action::UpgradeUnit { unit_id } => self.act_upgrade_unit(pid, unit_id),
            Action::PromoteUnit { unit_id } => self.act_promote_unit(pid, unit_id),
            Action::SetProductionUnit { city_id, unit_type } => {
                self.act_set_production(pid, city_id, ProductionItem::Unit(unit_type))
            }
            Action::SetProductionBuilding {
                city_id,
                building_type,
            } => self.act_set_production(pid, city_id, ProductionItem::Building(building_type)),
            Action::SetProductionDistrict {
                city_id,
                district_type,
                coord,
            } => self.act_set_production(pid, city_id, ProductionItem::District(district_type, coord)),
            Action::SetProductionProject {
                city_id,
                project_type,
            } => self.act_set_production(pid, city_id, ProductionItem::Project(project_type)),
            Action::PurchaseUnit { city_id, unit_type } => {
                self.act_purchase_unit(pid, city_id, &unit_type)
            }
            Action::PurchaseBuilding {
                city_id,
                building_type,
            } => self.act_purchase_building(pid, city_id, &building_type),
            Action::SetResearch { tech_type } => {
                if !self.can_research_tech(pid, &tech_type) {
                    return ActionResult::err(format!("Cannot research {tech_type}"));
                }
                self.state.players[pid as usize].current_tech = Some(tech_type.clone());
                ActionResult::ok(format!("Researching {tech_type}"))
            }
            Action::SetCivic { civic_type } => {
                if !self.can_progress_civic(pid, &civic_type) {
                    return ActionResult::err(format!("Cannot progress civic {civic_type}"));
                }
                self.state.players[pid as usize].current_civic = Some(civic_type.clone());
                ActionResult::ok(format!("Progressing {civic_type}"))
            }
            Action::SetGovernment { gov_type } => {
                let Some(gd) = self.db.governments.get(&gov_type) else {
                    return ActionResult::err(format!("Unknown government {gov_type}"));
                };
                if let Some(ref pc) = gd.prereq_civic {
                    if !self.state.players[pid as usize].civics_unlocked.contains(pc) {
                        return ActionResult::err(format!("Government requires civic {pc}"));
                    }
                }
                self.state.players[pid as usize].government = gov_type.clone();
                self.recompute_player_yields(pid);
                ActionResult::ok(format!("Switched government to {gov_type}"))
            }
            Action::SetPolicies { policies } => {
                let p = &self.state.players[pid as usize];
                for pol in &policies {
                    let Some(pd) = self.db.policies.get(pol) else {
                        return ActionResult::err(format!("Unknown policy {pol}"));
                    };
                    if let Some(ref pc) = pd.prereq_civic {
                        if !p.civics_unlocked.contains(pc) {
                            return ActionResult::err(format!("Policy {pol} requires {pc}"));
                        }
                    }
                }
                self.state.players[pid as usize].slotted_policies = policies;
                self.recompute_player_yields(pid);
                ActionResult::ok("Policies updated")
            }
            Action::StartTradeRoute { unit_id, dest_city } => {
                self.act_start_trade_route(pid, unit_id, dest_city)
            }
            Action::DeclareWar { target_player } => self.act_declare_war(pid, target_player),
            Action::MakePeace { target_player } => self.act_make_peace(pid, target_player),
            Action::SendDelegation { target_player } => {
                if self.state.players[pid as usize].gold < 25.0 {
                    return ActionResult::err("Need 25 Gold for delegation");
                }
                self.state.players[pid as usize].gold -= 25.0;
                let rel = self.state.players[pid as usize]
                    .diplo
                    .entry(target_player)
                    .or_default();
                rel.delegation_sent = true;
                rel.opinion += 3;
                ActionResult::ok(format!("Sent delegation to P{target_player}"))
            }
            // Phase 2 Actions
            Action::AppointGovernor { governor_type } => {
                self.act_appoint_governor(pid, &governor_type)
            }
            Action::AssignGovernor {
                governor_type,
                city_id,
            } => self.act_assign_governor(pid, &governor_type, city_id),
            Action::PromoteGovernor {
                governor_type,
                promotion_type,
            } => self.act_promote_governor(pid, &governor_type, &promotion_type),
            Action::ChoosePantheon { belief_type } => self.act_choose_pantheon(pid, &belief_type),
            Action::FoundReligion { name, beliefs } => self.act_found_religion(pid, name, beliefs),
            Action::SpreadReligion {
                unit_id,
                target_city,
            } => self.act_spread_religion(pid, unit_id, target_city),
            Action::TheologicalCombat { unit_id, target } => {
                self.act_theological_combat(pid, unit_id, target)
            }
            Action::RecruitGreatPerson { class_type } => {
                self.act_recruit_great_person(pid, &class_type)
            }
            Action::ChooseCommemoration { commemoration_type } => {
                self.act_choose_commemoration(pid, &commemoration_type)
            }
            Action::AssignSpyMission {
                op_type,
                target_city,
            } => self.act_assign_spy_mission(pid, &op_type, target_city),
            Action::VoteWorldCongress {
                resolution_type,
                option,
                favor_spend,
            } => self.act_vote_world_congress(pid, &resolution_type, option, favor_spend),
            // Phase 3 Actions
            Action::SendEnvoy { city_state_id } => self.act_send_envoy(pid, city_state_id),
            Action::LevyCityState { city_state_id } => self.act_levy_city_state(pid, city_state_id),
            Action::ClanHire { clan_id } => self.act_clan_hire(pid, clan_id),
            Action::ClanBribe { clan_id } => self.act_clan_bribe(pid, clan_id),
            Action::ClanIncite {
                clan_id,
                target_player,
            } => self.act_clan_incite(pid, clan_id, target_player),
            Action::CreateIndustry { unit_id } => self.act_create_industry(pid, unit_id),
            Action::CreateCorporation { unit_id } => self.act_create_corporation(pid, unit_id),
            Action::CreateProduct {
                city_id,
                resource_type,
            } => self.act_create_product(pid, city_id, &resource_type),
            Action::BuildZombieTrap { unit_id, modern } => {
                self.act_build_zombie_trap(pid, unit_id, modern)
            }
            Action::RunZombieProject {
                city_id,
                project_type,
            } => self.act_run_zombie_project(pid, city_id, &project_type),
            Action::EndTurn => {
                self.end_player_turn(pid);
                ActionResult::ok(format!("Ended turn for P{pid}"))
            }
        }
    }

    fn act_move_unit(&mut self, pid: PlayerId, uid: UnitId, target: HexCoord) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid {
            return ActionResult::err("Not your unit");
        }
        if u.moves <= 0.0 {
            return ActionResult::err("No moves remaining");
        }
        let dist = hex_distance(
            u.coord,
            target,
            self.state.map_width,
            self.state.config.wrap_horizontal,
        );
        if dist != 1 {
            return ActionResult::err("MoveUnit accepts 1-hex adjacent step");
        }
        let ud = self.db.units.get(&u.unit_type).cloned();
        let domain = ud
            .as_ref()
            .map(|d| d.domain.as_str())
            .unwrap_or("DOMAIN_LAND");
        let is_water = self.is_water(target);
        let can_embark = self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_SHIPBUILDING");
        if domain == "DOMAIN_LAND" {
            if is_water && !can_embark {
                return ActionResult::err("Land unit cannot embark before TECH_SHIPBUILDING");
            }
            if !is_water && !self.is_passable_land(target) {
                return ActionResult::err("Impassable terrain");
            }
        } else if domain == "DOMAIN_SEA" && !is_water {
            let is_city = self.state.cities.values().any(|c| c.coord == target && c.owner == pid);
            if !is_city {
                return ActionResult::err("Naval unit requires water");
            }
        }

        // Check enemy unit blocking tile
        if let Some(enemy) = self
            .state
            .units
            .values()
            .find(|o| o.coord == target && o.owner != pid)
            .cloned()
        {
            let at_war = self.is_at_war(pid, enemy.owner);
            if at_war && ud.as_ref().map(|d| d.combat > 0).unwrap_or(false) {
                return self.act_melee_attack(pid, uid, target);
            }
            return ActionResult::err("Tile occupied by another player's unit");
        }

        // Check enemy city on tile
        if let Some(ecity) = self
            .state
            .cities
            .values()
            .find(|c| c.coord == target && c.owner != pid)
            .cloned()
        {
            if self.is_at_war(pid, ecity.owner)
                && ud.as_ref().map(|d| d.combat > 0 && d.can_capture).unwrap_or(false)
            {
                return self.act_melee_attack(pid, uid, target);
            }
            return ActionResult::err("Cannot enter foreign city");
        }

        // Same-player stacking check
        if self.has_same_class_unit(target, &u.unit_type) {
            return ActionResult::err("Tile already occupied by friendly unit of same formation class");
        }

        let pl = self.state.plot(target);
        let mut cost = self
            .db
            .terrains
            .get(&pl.terrain)
            .map(|t| t.movement_cost as f64)
            .unwrap_or(1.0);
        if let Some(ref f) = pl.feature {
            if let Some(fd) = self.db.features.get(f) {
                cost += fd.movement_change as f64;
            }
        }
        cost = cost.max(1.0);

        if let Some(um) = self.state.units.get_mut(&uid) {
            um.coord = target;
            um.moves = (um.moves - cost).max(0.0);
            um.fortify_turns = 0;
            um.acted_this_turn = true;
        }

        let mut events = Vec::new();
        // Collect Goody Hut
        if !self.state.players[pid as usize].is_barbarian && self.state.plot(target).goody_hut {
            self.state.plot_mut(target).goody_hut = false;
            let roll = self.rng.gen_range(0..4);
            match roll {
                0 => {
                    self.state.players[pid as usize].gold += 60.0;
                    events.push("GOODY_HUT:+60_GOLD".into());
                }
                1 => {
                    self.state.players[pid as usize].faith += 40.0;
                    events.push("GOODY_HUT:+40_FAITH".into());
                }
                2 => {
                    if let Some(t) = self.available_techs(pid).into_iter().next() {
                        self.apply_tech_boost(pid, &t, 40);
                        events.push(format!("GOODY_HUT:EUREKA:{t}"));
                    }
                }
                _ => {
                    self.spawn_unit(pid, "UNIT_SCOUT", target);
                    events.push("GOODY_HUT:FREE_SCOUT".into());
                }
            }
        }
        // Disperse Barbarian Camp
        if !self.state.players[pid as usize].is_barbarian && self.state.plot(target).barb_camp {
            self.state.plot_mut(target).barb_camp = false;
            let gold = self
                .db
                .improvements
                .get("IMPROVEMENT_BARBARIAN_CAMP")
                .map(|i| i.dispersal_gold as f64)
                .unwrap_or(40.0);
            self.state.players[pid as usize].gold += gold;
            self.award_era_score(pid, &format!("BARB_CAMP_{}_{}", target.x, target.y), 2);
            events.push(format!("BARB_CAMP_DISPERSED:+{gold}G"));
        }

        self.recompute_all_visibility();
        ActionResult::with_events(format!("Unit {uid} moved to ({},{})", target.x, target.y), events)
    }

    pub fn is_at_war(&self, a: PlayerId, b: PlayerId) -> bool {
        if a == b {
            return false;
        }
        if self.state.players[a as usize].is_barbarian
            || self.state.players[b as usize].is_barbarian
            || self.state.players[a as usize].is_free_city_faction
            || self.state.players[b as usize].is_free_city_faction
        {
            return true;
        }
        self.state.players[a as usize]
            .diplo
            .get(&b)
            .map(|r| r.at_war)
            .unwrap_or(false)
    }

    fn compute_combat_damage(&mut self, atk_cs: i32, def_cs: i32) -> i32 {
        let base = self.db.global_f64("COMBAT_BASE_DAMAGE", 24.0);
        let scale = self.db.global_f64("COMBAT_POWER_SCALING", 0.04);
        let max_extra = self.db.global_f64("COMBAT_MAX_EXTRA_DAMAGE", 12.0);
        let roll = self.rng.gen_range(0.0..=max_extra);
        let diff = (atk_cs - def_cs) as f64;
        ((base + roll) * (scale * diff).exp()).round().clamp(1.0, 100.0) as i32
    }

    fn effective_unit_cs(
        &self,
        u: &Unit,
        opponent: Option<&Unit>,
        is_attacking: bool,
        use_ranged: bool,
        use_bombard: bool,
    ) -> i32 {
        let ud = self.db.units.get(&u.unit_type);
        let mut cs = if u.unit_type == "UNIT_MODE_ZOMBIE" {
            let opp_is_ai = opponent
                .map(|o| !self.state.players[o.owner as usize].is_human)
                .unwrap_or(false);
            self.zombie_combat_strength(opp_is_ai)
        } else if use_bombard {
            ud.map(|d| d.bombard).unwrap_or(0)
        } else if use_ranged {
            ud.map(|d| d.ranged_combat).unwrap_or(0)
        } else {
            ud.map(|d| d.combat).unwrap_or(10)
        };
        // Wounded penalty: -1 CS per 10 missing HP
        cs -= (u.max_hp - u.hp).max(0) / 10;
        // Gathering Storm strategic resource shortage penalty (-10 CS!)
        if let Some(ref rt) = ud.and_then(|d| d.resource_maint_type.as_ref()) {
            if self.state.players[u.owner as usize]
                .strategic_shortage
                .contains(*rt)
            {
                cs -= 10;
            }
        }
        // Promotion levels: +7 CS per promotion beyond level 1
        cs += (u.level - 1).max(0) * 7;
        // Defense terrain + fortification bonuses
        if !is_attacking {
            let pl = self.state.plot(u.coord);
            if let Some(t) = self.db.terrains.get(&pl.terrain) {
                cs += t.defense_modifier;
            }
            if let Some(ref f) = pl.feature {
                if let Some(fd) = self.db.features.get(f) {
                    cs += fd.defense_modifier;
                }
            }
            let fort_per = self.db.global_i32("FORTIFY_BONUS_PER_TURN", 3);
            let fort_max = self.db.global_i32("FORTIFY_TURN_MAX", 2);
            cs += u.fortify_turns.min(fort_max) * fort_per;
        }
        // Live Modifier Engine (Deity +4 CS, Discipline +5 vs Barbs, Oligarchy, etc.)
        let mods = collect_player_modifiers(&self.db, &self.state, u.owner);
        cs += evaluate_combat_modifiers(
            &self.db,
            &self.state,
            u,
            opponent,
            is_attacking,
            &mods,
            self.diff_index,
        );
        cs.max(1)
    }

    fn city_defense_strength(&self, city: &City) -> i32 {
        let mut best_melee = 10i32;
        for u in self.state.units.values().filter(|u| u.owner == city.owner) {
            if let Some(ud) = self.db.units.get(&u.unit_type) {
                if ud.combat > best_melee {
                    best_melee = ud.combat;
                }
            }
        }
        let base = (best_melee - 10).max(15);
        let garrison = self
            .state
            .units
            .values()
            .filter(|u| u.owner == city.owner && u.coord == city.coord)
            .filter_map(|u| self.db.units.get(&u.unit_type).map(|d| d.combat))
            .max()
            .unwrap_or(0);
        let districts_bonus = (city.districts.len() as i32 - 1).max(0) * 2;
        let hill_bonus = if self
            .db
            .terrains
            .get(&self.state.plot(city.coord).terrain)
            .map(|t| t.hills)
            .unwrap_or(false)
        {
            3
        } else {
            0
        };
        let cap_bonus = if city.is_original_capital { 3 } else { 0 };
        base.max(garrison) + city.wall_strength + districts_bonus + hill_bonus + cap_bonus
    }

    fn act_melee_attack(&mut self, pid: PlayerId, uid: UnitId, target: HexCoord) -> ActionResult {
        let Some(attacker) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Attacker not found");
        };
        if attacker.owner != pid || attacker.moves <= 0.0 || attacker.has_attacked {
            return ActionResult::err("Unit cannot attack");
        }
        if hex_distance(
            attacker.coord,
            target,
            self.state.map_width,
            self.state.config.wrap_horizontal,
        ) != 1
        {
            return ActionResult::err("Melee target must be adjacent");
        }

        // Case A: Attack enemy city
        if let Some(city) = self
            .state
            .cities
            .values()
            .find(|c| c.coord == target && c.owner != pid)
            .cloned()
        {
            if !self.is_at_war(pid, city.owner) {
                return ActionResult::err("Not at war with city owner");
            }
            let atk_cs = self.effective_unit_cs(&attacker, None, true, false, false);
            let def_cs = self.city_defense_strength(&city);
            let dmg_to_city = self.compute_combat_damage(atk_cs, def_cs);
            let dmg_to_atk = self.compute_combat_damage(def_cs, atk_cs);

            let (wall_dmg, city_dmg) = if city.wall_hp > 0 {
                // Melee does 15% damage to walls without siege support
                (((dmg_to_city as f64) * 0.5).ceil() as i32, ((dmg_to_city as f64) * 0.15).ceil() as i32)
            } else {
                (0, dmg_to_city)
            };

            let mut captured = false;
            if let Some(cm) = self.state.cities.get_mut(&city.id) {
                cm.wall_hp = (cm.wall_hp - wall_dmg).max(0);
                cm.hp = (cm.hp - city_dmg).max(0);
                if cm.hp == 0 {
                    captured = true;
                }
            }

            let atk_survived = {
                let um = self.state.units.get_mut(&uid).unwrap();
                um.hp = (um.hp - dmg_to_atk).max(0);
                um.moves = 0.0;
                um.has_attacked = true;
                um.acted_this_turn = true;
                um.xp += 5;
                um.hp > 0
            };

            if !atk_survived {
                self.state.units.remove(&uid);
                self.state.players[pid as usize].units_lost += 1;
            }
            if captured && atk_survived {
                self.capture_city(city.id, pid, uid);
                return ActionResult::ok(format!("Captured city {}!", city.name));
            }
            return ActionResult::ok(format!(
                "Attacked city {}: dealt {city_dmg} (walls -{wall_dmg}), took {dmg_to_atk}",
                city.name
            ));
        }

        // Case B: Attack enemy unit
        let Some(defender) = self
            .state
            .units
            .values()
            .find(|u| u.coord == target && u.owner != pid)
            .cloned()
        else {
            return ActionResult::err("No enemy unit or city at target");
        };
        if !self.is_at_war(pid, defender.owner) {
            return ActionResult::err("Not at war with target owner");
        }

        // Civilian capture!
        let def_cs_raw = self
            .db
            .units
            .get(&defender.unit_type)
            .map(|d| d.combat)
            .unwrap_or(0);
        if def_cs_raw == 0 {
            self.state.units.remove(&defender.id);
            self.state.players[defender.owner as usize].units_lost += 1;
            if let Some(um) = self.state.units.get_mut(&uid) {
                um.coord = target;
                um.moves = 0.0;
                um.has_attacked = true;
                um.acted_this_turn = true;
            }
            self.recompute_all_visibility();
            return ActionResult::ok(format!("Captured/eliminated civilian {}", defender.unit_type));
        }

        let atk_cs = self.effective_unit_cs(&attacker, Some(&defender), true, false, false);
        let def_cs = self.effective_unit_cs(&defender, Some(&attacker), false, false, false);
        let dmg_to_def = self.compute_combat_damage(atk_cs, def_cs);
        let dmg_to_atk = self.compute_combat_damage(def_cs, atk_cs);

        let def_dead = defender.hp <= dmg_to_def;
        let atk_dead = attacker.hp <= dmg_to_atk;

        if def_dead {
            self.state.units.remove(&defender.id);
            self.state.players[pid as usize].units_killed += 1;
            self.state.players[defender.owner as usize].units_lost += 1;
            self.on_unit_killed_zombie_hook(&defender.unit_type, defender.coord, pid);
            if self.state.players[defender.owner as usize].is_barbarian {
                self.state.players[pid as usize].barbs_killed += 1;
                self.check_all_count_boosts(pid);
            }
        } else if let Some(dm) = self.state.units.get_mut(&defender.id) {
            dm.hp -= dmg_to_def;
            dm.xp += 2;
        }

        if atk_dead {
            self.state.units.remove(&uid);
            self.state.players[pid as usize].units_lost += 1;
            self.state.players[defender.owner as usize].units_killed += 1;
            self.on_unit_killed_zombie_hook(&attacker.unit_type, attacker.coord, defender.owner);
        } else if let Some(um) = self.state.units.get_mut(&uid) {
            um.hp -= dmg_to_atk;
            um.moves = 0.0;
            um.has_attacked = true;
            um.acted_this_turn = true;
            um.xp += 4;
            if def_dead {
                um.coord = target;
            }
        }

        self.recompute_all_visibility();
        ActionResult::ok(format!(
            "Melee combat: dealt {dmg_to_def} (killed={def_dead}), took {dmg_to_atk}"
        ))
    }

    fn act_ranged_attack(&mut self, pid: PlayerId, uid: UnitId, target: HexCoord) -> ActionResult {
        let Some(attacker) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Attacker not found");
        };
        if attacker.owner != pid || attacker.moves <= 0.0 || attacker.has_attacked {
            return ActionResult::err("Unit cannot ranged attack");
        }
        let Some(ud) = self.db.units.get(&attacker.unit_type).cloned() else {
            return ActionResult::err("Unit def missing");
        };
        if ud.range <= 0 || (ud.ranged_combat <= 0 && ud.bombard <= 0) {
            return ActionResult::err("Unit has no ranged/bombard attack");
        }
        let dist = hex_distance(
            attacker.coord,
            target,
            self.state.map_width,
            self.state.config.wrap_horizontal,
        );
        if dist < 1 || dist > ud.range {
            return ActionResult::err(format!("Target out of range (dist={dist}, range={})", ud.range));
        }
        let is_bombard = ud.bombard > 0;

        // Target enemy city
        if let Some(city) = self
            .state
            .cities
            .values()
            .find(|c| c.coord == target && c.owner != pid)
            .cloned()
        {
            if !self.is_at_war(pid, city.owner) {
                return ActionResult::err("Not at war");
            }
            let atk_cs = self.effective_unit_cs(&attacker, None, true, !is_bombard, is_bombard);
            let def_cs = self.city_defense_strength(&city);
            let raw_dmg = self.compute_combat_damage(atk_cs, def_cs);
            let (wall_dmg, city_dmg) = if is_bombard {
                if city.wall_hp > 0 {
                    (raw_dmg, ((raw_dmg as f64) * 0.5).ceil() as i32)
                } else {
                    (0, raw_dmg)
                }
            } else if city.wall_hp > 0 {
                (((raw_dmg as f64) * 0.5).ceil() as i32, ((raw_dmg as f64) * 0.15).ceil() as i32)
            } else {
                (0, ((raw_dmg as f64) * 0.85).ceil() as i32)
            };

            if let Some(cm) = self.state.cities.get_mut(&city.id) {
                cm.wall_hp = (cm.wall_hp - wall_dmg).max(0);
                // Ranged cannot capture city, floors HP at 1
                cm.hp = (cm.hp - city_dmg).max(1);
            }
            if let Some(um) = self.state.units.get_mut(&uid) {
                um.moves = 0.0;
                um.has_attacked = true;
                um.acted_this_turn = true;
                um.xp += 3;
            }
            return ActionResult::ok(format!(
                "Ranged attack on {}: city -{city_dmg}, walls -{wall_dmg}",
                city.name
            ));
        }

        // Target enemy unit
        let Some(defender) = self
            .state
            .units
            .values()
            .find(|u| u.coord == target && u.owner != pid)
            .cloned()
        else {
            return ActionResult::err("No enemy at target");
        };
        if !self.is_at_war(pid, defender.owner) {
            return ActionResult::err("Not at war");
        }
        let atk_cs = self.effective_unit_cs(&attacker, Some(&defender), true, !is_bombard, is_bombard);
        let def_cs = self.effective_unit_cs(&defender, Some(&attacker), false, false, false);
        let dmg = self.compute_combat_damage(atk_cs, def_cs);
        let killed = defender.hp <= dmg;
        if killed {
            self.state.units.remove(&defender.id);
            self.state.players[pid as usize].units_killed += 1;
            self.state.players[defender.owner as usize].units_lost += 1;
            self.on_unit_killed_zombie_hook(&defender.unit_type, defender.coord, pid);
            if self.state.players[defender.owner as usize].is_barbarian {
                self.state.players[pid as usize].barbs_killed += 1;
                self.check_all_count_boosts(pid);
            }
        } else if let Some(dm) = self.state.units.get_mut(&defender.id) {
            dm.hp -= dmg;
        }
        if let Some(um) = self.state.units.get_mut(&uid) {
            um.moves = 0.0;
            um.has_attacked = true;
            um.acted_this_turn = true;
            um.xp += 3;
        }
        ActionResult::ok(format!("Ranged hit for {dmg} (killed={killed})"))
    }

    fn act_city_strike(&mut self, pid: PlayerId, cid: CityId, target: HexCoord) -> ActionResult {
        let Some(city) = self.state.cities.get(&cid).cloned() else {
            return ActionResult::err("City not found");
        };
        if city.owner != pid || city.has_attacked_this_turn || city.wall_hp <= 0 {
            return ActionResult::err("City cannot strike (needs walls & unused strike)");
        }
        let dist = hex_distance(
            city.coord,
            target,
            self.state.map_width,
            self.state.config.wrap_horizontal,
        );
        if dist < 1 || dist > 2 {
            return ActionResult::err("City strike range is 2");
        }
        let Some(defender) = self
            .state
            .units
            .values()
            .find(|u| u.coord == target && self.is_at_war(pid, u.owner))
            .cloned()
        else {
            return ActionResult::err("No hostile unit in range");
        };
        let atk_cs = self.city_defense_strength(&city);
        let def_cs = self.effective_unit_cs(&defender, None, false, false, false);
        let dmg = self.compute_combat_damage(atk_cs, def_cs);
        let killed = defender.hp <= dmg;
        if killed {
            self.state.units.remove(&defender.id);
            self.state.players[pid as usize].units_killed += 1;
            self.state.players[defender.owner as usize].units_lost += 1;
            self.on_unit_killed_zombie_hook(&defender.unit_type, defender.coord, pid);
            if self.state.players[defender.owner as usize].is_barbarian {
                self.state.players[pid as usize].barbs_killed += 1;
                self.check_all_count_boosts(pid);
            }
        } else if let Some(dm) = self.state.units.get_mut(&defender.id) {
            dm.hp -= dmg;
        }
        if let Some(cm) = self.state.cities.get_mut(&cid) {
            cm.has_attacked_this_turn = true;
        }
        ActionResult::ok(format!("City {} struck for {dmg} (killed={killed})", city.name))
    }

    fn capture_city(&mut self, cid: CityId, new_owner: PlayerId, attacker_uid: UnitId) {
        let old_owner = self.state.cities[&cid].owner;
        let city_coord = self.state.cities[&cid].coord;
        let city_name = self.state.cities[&cid].name.clone();

        if let Some(c) = self.state.cities.get_mut(&cid) {
            c.owner = new_owner;
            c.hp = 100;
            c.wall_hp = 0;
            c.population = (c.population - 1).max(1);
            c.current_production = None;
        }
        for pl in &mut self.state.plots {
            if pl.owning_city == Some(cid) {
                pl.owner = Some(new_owner);
            }
        }
        // Remove enemy garrison units on that tile
        let to_rm: Vec<UnitId> = self
            .state
            .units
            .values()
            .filter(|u| u.coord == city_coord && u.owner == old_owner)
            .map(|u| u.id)
            .collect();
        for id in to_rm {
            self.state.units.remove(&id);
        }
        if let Some(u) = self.state.units.get_mut(&attacker_uid) {
            u.coord = city_coord;
        }

        // Check if old_owner lost all cities
        if !self.state.cities.values().any(|c| c.owner == old_owner) {
            self.state.players[old_owner as usize].alive = false;
            let stale: Vec<UnitId> = self
                .state
                .units
                .values()
                .filter(|u| u.owner == old_owner)
                .map(|u| u.id)
                .collect();
            for id in stale {
                self.state.units.remove(&id);
            }
            self.log_event(format!("T{} ELIMINATED: P{old_owner}", self.state.turn));
        }

        self.log_event(format!(
            "T{} CAPTURED: P{new_owner} captured {city_name} from P{old_owner}",
            self.state.turn
        ));
        self.recompute_all_visibility();
        self.recompute_all_yields_and_scores();
        self.check_victory();
    }

    fn act_found_city(&mut self, pid: PlayerId, uid: UnitId, name: Option<String>) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Settler not found");
        };
        if u.owner != pid || u.moves <= 0.0 {
            return ActionResult::err("Settler cannot act");
        }
        if !self
            .db
            .units
            .get(&u.unit_type)
            .map(|d| d.found_city)
            .unwrap_or(false)
        {
            return ActionResult::err("Unit cannot found cities");
        }
        if !self.is_passable_land(u.coord) {
            return ActionResult::err("Cannot settle here");
        }
        let min_range = self.db.global_i32("CITY_MIN_RANGE", 3);
        for c in self.state.cities.values() {
            if hex_distance(
                c.coord,
                u.coord,
                self.state.map_width,
                self.state.config.wrap_horizontal,
            ) <= min_range
            {
                return ActionResult::err(format!("Too close to city {}", c.name));
            }
        }

        let cid = self.state.next_city_id;
        self.state.next_city_id += 1;
        let is_cap = !self.state.cities.values().any(|c| c.owner == pid);
        let city_num = self.state.cities.values().filter(|c| c.owner == pid).count() + 1;
        let cname = name.unwrap_or_else(|| {
            let short = self.state.players[pid as usize]
                .civ_type
                .replace("CIVILIZATION_", "");
            format!("{short}_{city_num}")
        });

        let mut buildings = HashSet::new();
        if is_cap {
            buildings.insert("BUILDING_PALACE".into());
        }
        let city = City {
            id: cid,
            owner: pid,
            original_owner: pid,
            is_original_capital: is_cap,
            name: cname.clone(),
            coord: u.coord,
            population: 1,
            food_stored: 0.0,
            border_culture_stored: 0.0,
            hp: 200,
            max_hp: 200,
            wall_hp: 0,
            max_wall_hp: 0,
            wall_strength: 0,
            has_attacked_this_turn: false,
            districts: vec![PlacedDistrict {
                district_type: "DISTRICT_CITY_CENTER".into(),
                coord: u.coord,
                completed: true,
                locked_cost: 0.0,
                progress: 0.0,
                pillaged: false,
            }],
            buildings,
            current_production: None,
            prod_progress: HashMap::new(),
            prod_overflow: 0.0,
            worked_plots: Vec::new(),
            last_yields: Yields::default(),
            housing: 5.0,
            amenities: 0,
            loyalty: 100.0,
            loyalty_per_turn: 0.0,
            is_free_city: false,
            power_needed: 0,
            power_supplied: 0,
            is_powered: true,
            religion_pressure: HashMap::new(),
            majority_religion: None,
            great_works: Vec::new(),
            tourism_per_turn: 0.0,
        };

        // Claim center + ring-1 unowned plots
        let ring1 = hex_spiral(
            u.coord,
            1,
            self.state.map_width,
            self.state.map_height,
            self.state.config.wrap_horizontal,
        );
        for c in ring1 {
            let pl = self.state.plot_mut(c);
            if pl.owner.is_none() {
                pl.owner = Some(pid);
                pl.owning_city = Some(cid);
            }
        }
        let center_pl = self.state.plot_mut(u.coord);
        center_pl.owner = Some(pid);
        center_pl.owning_city = Some(cid);
        center_pl.district = Some("DISTRICT_CITY_CENTER".into());
        center_pl.feature = None;
        let is_coastal = center_pl.is_coastal_land;

        self.state.cities.insert(cid, city);
        self.state.units.remove(&uid);

        if is_coastal {
            self.trigger_boost_by_class(pid, "BOOST_TRIGGER_SETTLE_COAST");
        }
        self.check_all_count_boosts(pid);
        self.recompute_all_visibility();
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} FOUNDED: P{pid} founded {cname} at ({},{})", self.state.turn, u.coord.x, u.coord.y));
        ActionResult::ok(format!("Founded city {cname} (id={cid})"))
    }

    fn act_build_improvement(
        &mut self,
        pid: PlayerId,
        uid: UnitId,
        imp_type: &str,
    ) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Builder not found");
        };
        if u.owner != pid || u.moves <= 0.0 || u.build_charges <= 0 {
            return ActionResult::err("Unit cannot build improvements");
        }
        let Some(idef) = self.db.improvements.get(imp_type).cloned() else {
            return ActionResult::err(format!("Unknown improvement {imp_type}"));
        };
        if let Some(ref pt) = idef.prereq_tech {
            if !self.state.players[pid as usize].techs_unlocked.contains(pt) {
                return ActionResult::err(format!("{imp_type} requires {pt}"));
            }
        }
        let pl = self.state.plot(u.coord);
        if pl.owner != Some(pid) || pl.district.is_some() || pl.wonder.is_some() {
            return ActionResult::err("Tile must be owned and free of districts/wonders");
        }
        let valid_t = idef.valid_terrains.contains(&pl.terrain);
        let valid_f = pl
            .feature
            .as_ref()
            .map(|f| idef.valid_features.contains(f))
            .unwrap_or(false);
        if !valid_t && !valid_f {
            return ActionResult::err(format!("{imp_type} invalid on {}", pl.terrain));
        }

        let plm = self.state.plot_mut(u.coord);
        plm.improvement = Some(imp_type.to_string());
        plm.improvement_pillaged = false;

        let consumed = {
            let um = self.state.units.get_mut(&uid).unwrap();
            um.build_charges -= 1;
            um.moves = 0.0;
            um.acted_this_turn = true;
            um.build_charges <= 0
        };
        if consumed {
            self.state.units.remove(&uid);
        }
        *self.state.players[pid as usize]
            .improvements_built
            .entry(imp_type.to_string())
            .or_insert(0) += 1;

        self.check_all_count_boosts(pid);
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Built {imp_type} at ({},{})", u.coord.x, u.coord.y))
    }

    fn act_chop_feature(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Builder not found");
        };
        if u.owner != pid || u.moves <= 0.0 || u.build_charges <= 0 {
            return ActionResult::err("Unit cannot chop");
        }
        let pl = self.state.plot(u.coord).clone();
        if pl.owner != Some(pid) {
            return ActionResult::err("Must own plot to chop");
        }
        let Some(ref feat) = pl.feature else {
            return ActionResult::err("No removable feature on plot");
        };
        let Some(fd) = self.db.features.get(feat) else {
            return ActionResult::err("Feature unknown");
        };
        if !fd.removable {
            return ActionResult::err("Feature is not removable");
        }
        if let Some(ref rt) = fd.remove_tech {
            if !self.state.players[pid as usize].techs_unlocked.contains(rt) {
                return ActionResult::err(format!("Chopping {feat} requires {rt}"));
            }
        }
        self.state.plot_mut(u.coord).feature = None;

        // Civ 6 chop yield scales with tech/civic progress
        let p = &self.state.players[pid as usize];
        let prog = (p.techs_unlocked.len() as f64 / self.db.technologies.len().max(1) as f64)
            .max(p.civics_unlocked.len() as f64 / self.db.civics.len().max(1) as f64);
        let harvest_prod = (20.0 * (1.0 + 9.0 * prog) * self.speed_mult).round();
        if let Some(cid) = pl.owning_city {
            if let Some(c) = self.state.cities.get_mut(&cid) {
                if feat == "FEATURE_MARSH" {
                    c.food_stored += harvest_prod;
                } else if feat == "FEATURE_JUNGLE" {
                    c.prod_overflow += harvest_prod * 0.5;
                    c.food_stored += harvest_prod * 0.5;
                } else {
                    c.prod_overflow += harvest_prod;
                }
            }
        }

        let consumed = {
            let um = self.state.units.get_mut(&uid).unwrap();
            um.build_charges -= 1;
            um.moves = 0.0;
            um.acted_this_turn = true;
            um.build_charges <= 0
        };
        if consumed {
            self.state.units.remove(&uid);
        }
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Chopped {feat} for ~{harvest_prod} yield"))
    }

    fn act_fortify(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        let Some(u) = self.state.units.get_mut(&uid) else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid {
            return ActionResult::err("Not your unit");
        }
        u.fortify_turns = (u.fortify_turns + 1).min(2);
        u.moves = 0.0;
        u.acted_this_turn = true;
        ActionResult::ok(format!("Unit {uid} fortified"))
    }

    fn act_promote_unit(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        let Some(u) = self.state.units.get_mut(&uid) else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid || u.moves <= 0.0 {
            return ActionResult::err("Cannot promote unit");
        }
        let xp_needed = u.level * 15;
        if u.xp < xp_needed {
            return ActionResult::err(format!("Need {xp_needed} XP (have {})", u.xp));
        }
        u.level += 1;
        u.hp = (u.hp + 50).min(u.max_hp);
        u.moves = 0.0;
        u.acted_this_turn = true;
        ActionResult::ok(format!("Promoted unit {uid} to level {} (+50 HP)", u.level))
    }

    fn act_upgrade_unit(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid || u.moves <= 0.0 {
            return ActionResult::err("Unit cannot upgrade");
        }
        if self.state.plot(u.coord).owner != Some(pid) {
            return ActionResult::err("Must be in friendly territory to upgrade");
        }
        let Some(ud) = self.db.units.get(&u.unit_type).cloned() else {
            return ActionResult::err("Unit def missing");
        };
        let Some(ref target_type) = ud.upgrades_to else {
            return ActionResult::err("Unit has no upgrade");
        };
        let Some(td) = self.db.units.get(target_type).cloned() else {
            return ActionResult::err("Target upgrade def missing");
        };
        if let Some(ref pt) = td.prereq_tech {
            if !self.state.players[pid as usize].techs_unlocked.contains(pt) {
                return ActionResult::err(format!("Upgrade requires {pt}"));
            }
        }
        let gold_cost = (((td.cost - ud.cost).max(20) as f64) * 1.5 * self.speed_mult).round();
        if self.state.players[pid as usize].gold < gold_cost {
            return ActionResult::err(format!("Need {gold_cost}G to upgrade"));
        }
        if let Some(ref res) = td.strategic_resource {
            let need = td.resource_cost.max(10);
            let have = *self.state.players[pid as usize]
                .strategic_stockpile
                .get(res)
                .unwrap_or(&0);
            if have < need {
                return ActionResult::err(format!("Need {need} {res} (have {have})"));
            }
            *self.state.players[pid as usize]
                .strategic_stockpile
                .entry(res.clone())
                .or_insert(0) -= need;
        }
        self.state.players[pid as usize].gold -= gold_cost;
        if let Some(um) = self.state.units.get_mut(&uid) {
            um.unit_type = target_type.clone();
            um.max_moves = td.base_moves as f64;
            um.moves = 0.0;
            um.acted_this_turn = true;
        }
        self.check_all_count_boosts(pid);
        ActionResult::ok(format!("Upgraded {uid} -> {target_type} (-{gold_cost}G)"))
    }

    fn act_set_production(
        &mut self,
        pid: PlayerId,
        cid: CityId,
        item: ProductionItem,
    ) -> ActionResult {
        let Some(city) = self.state.cities.get(&cid).cloned() else {
            return ActionResult::err("City not found");
        };
        if city.owner != pid {
            return ActionResult::err("Not your city");
        }
        let p = &self.state.players[pid as usize];
        match &item {
            ProductionItem::Unit(ut) => {
                let Some(ud) = self.db.units.get(ut) else {
                    return ActionResult::err(format!("Unknown unit {ut}"));
                };
                if !ud.can_train {
                    return ActionResult::err(format!("{ut} is not trainable"));
                }
                if let Some(ref tr) = ud.trait_type {
                    if !p.traits.contains(tr) {
                        return ActionResult::err(format!("{ut} requires trait {tr}"));
                    }
                }
                if let Some(ref pt) = ud.prereq_tech {
                    if !p.techs_unlocked.contains(pt) {
                        return ActionResult::err(format!("{ut} requires {pt}"));
                    }
                }
                if let Some(ref pd) = ud.prereq_district {
                    if !city.has_district(pd) {
                        return ActionResult::err(format!("{ut} requires {pd}"));
                    }
                }
            }
            ProductionItem::Building(bt) => {
                let Some(bd) = self.db.buildings.get(bt) else {
                    return ActionResult::err(format!("Unknown building {bt}"));
                };
                if city.buildings.contains(bt) {
                    return ActionResult::err("Building already exists in city");
                }
                if bd.is_wonder && self.state.wonders_claimed.contains(bt) {
                    return ActionResult::err("Wonder already built");
                }
                if let Some(ref pt) = bd.prereq_tech {
                    if !p.techs_unlocked.contains(pt) {
                        return ActionResult::err(format!("{bt} requires {pt}"));
                    }
                }
                if let Some(ref pc) = bd.prereq_civic {
                    if !p.civics_unlocked.contains(pc) {
                        return ActionResult::err(format!("{bt} requires {pc}"));
                    }
                }
                if let Some(ref pd) = bd.prereq_district {
                    if !city.has_district(pd) {
                        return ActionResult::err(format!("{bt} requires {pd}"));
                    }
                }
                for pb in &bd.prereq_buildings {
                    if !city.buildings.contains(pb) {
                        return ActionResult::err(format!("{bt} requires {pb}"));
                    }
                }
            }
            ProductionItem::District(dt, coord) => {
                let Some(dd) = self.db.districts.get(dt) else {
                    return ActionResult::err(format!("Unknown district {dt}"));
                };
                if let Some(ref pt) = dd.prereq_tech {
                    if !p.techs_unlocked.contains(pt) {
                        return ActionResult::err(format!("{dt} requires {pt}"));
                    }
                }
                if let Some(ref pc) = dd.prereq_civic {
                    if !p.civics_unlocked.contains(pc) {
                        return ActionResult::err(format!("{dt} requires {pc}"));
                    }
                }
                if dd.one_per_city && city.has_district_placed(dt) {
                    return ActionResult::err(format!("City already has {dt}"));
                }
                if dd.requires_population && city.specialty_district_count() >= city.specialty_district_cap() {
                    return ActionResult::err("Population cap for specialty districts reached");
                }
                let pl = self.state.plot(*coord);
                if pl.owning_city != Some(cid) || pl.district.is_some() || pl.wonder.is_some() {
                    return ActionResult::err("Invalid district placement tile");
                }
                if dd.coast && !self.is_water(*coord) {
                    return ActionResult::err(format!("{dt} must be placed on Coast"));
                }
                if !dd.coast && !self.is_passable_land(*coord) {
                    return ActionResult::err("District must be placed on passable land");
                }
                // Lock district cost immediately ("拍区锁锤"!)
                let locked = self.effective_district_cost(pid, dt);
                self.state.plot_mut(*coord).district = Some(dt.clone());
                self.state.plot_mut(*coord).improvement = None;
                self.state.plot_mut(*coord).feature = None;
                if let Some(cm) = self.state.cities.get_mut(&cid) {
                    cm.districts.push(PlacedDistrict {
                        district_type: dt.clone(),
                        coord: *coord,
                        completed: false,
                        locked_cost: locked,
                        progress: 0.0,
                        pillaged: false,
                    });
                }
            }
            ProductionItem::Project(_) => {}
        }

        if let Some(cm) = self.state.cities.get_mut(&cid) {
            cm.current_production = Some(item);
        }
        ActionResult::ok(format!("Set production for city {cid}"))
    }

    fn act_purchase_unit(&mut self, pid: PlayerId, cid: CityId, ut: &str) -> ActionResult {
        let Some(city) = self.state.cities.get(&cid).cloned() else {
            return ActionResult::err("City not found");
        };
        let Some(ud) = self.db.units.get(ut).cloned() else {
            return ActionResult::err("Unknown unit");
        };
        let gold_cost = (ud.cost as f64 * 4.0 * self.speed_mult).round();
        if self.state.players[pid as usize].gold < gold_cost {
            return ActionResult::err(format!("Need {gold_cost}G"));
        }
        self.state.players[pid as usize].gold -= gold_cost;
        let uid = self.spawn_unit(pid, ut, city.coord);
        self.check_all_count_boosts(pid);
        ActionResult::ok(format!("Purchased {ut} (id={uid}) for {gold_cost}G"))
    }

    fn act_purchase_building(&mut self, pid: PlayerId, cid: CityId, bt: &str) -> ActionResult {
        let Some(city) = self.state.cities.get(&cid).cloned() else {
            return ActionResult::err("City not found");
        };
        let Some(bd) = self.db.buildings.get(bt).cloned() else {
            return ActionResult::err("Unknown building");
        };
        if bd.is_wonder || city.buildings.contains(bt) {
            return ActionResult::err("Cannot purchase building");
        }
        let gold_cost = (bd.cost as f64 * 4.0 * self.speed_mult).round();
        if self.state.players[pid as usize].gold < gold_cost {
            return ActionResult::err(format!("Need {gold_cost}G"));
        }
        self.state.players[pid as usize].gold -= gold_cost;
        self.complete_building(pid, cid, bt);
        ActionResult::ok(format!("Purchased {bt} for {gold_cost}G"))
    }

    fn act_start_trade_route(&mut self, pid: PlayerId, uid: UnitId, dest_cid: CityId) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Trader not found");
        };
        if u.owner != pid || u.unit_type != "UNIT_TRADER" {
            return ActionResult::err("Not a valid trader");
        }
        let Some(orig_cid) = self
            .state
            .cities
            .values()
            .find(|c| c.owner == pid && c.coord == u.coord)
            .map(|c| c.id)
        else {
            return ActionResult::err("Trader must be in an owned city");
        };
        let Some(dest) = self.state.cities.get(&dest_cid) else {
            return ActionResult::err("Destination city not found");
        };
        if orig_cid == dest_cid || self.is_at_war(pid, dest.owner) {
            return ActionResult::err("Invalid trade destination");
        }
        let domestic = dest.owner == pid;
        let yields = if domestic {
            Yields {
                food: 2.0 + (dest.districts.len() as f64 * 0.5),
                production: 2.0 + (dest.districts.len() as f64 * 0.5),
                ..Default::default()
            }
        } else {
            Yields {
                gold: 6.0 + (dest.districts.len() as f64),
                science: 1.0,
                culture: 1.0,
                ..Default::default()
            }
        };
        self.state.trade_routes.push(TradeRoute {
            origin_city: orig_cid,
            dest_city: dest_cid,
            owner: pid,
            turns_remaining: (20.0 * self.speed_mult).round() as i32,
            yields,
        });
        self.state.units.remove(&uid);
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Started trade route {orig_cid} -> {dest_cid}"))
    }

    fn act_declare_war(&mut self, pid: PlayerId, target: PlayerId) -> ActionResult {
        if pid == target || target >= self.major_player_count() {
            return ActionResult::err("Invalid war target");
        }
        if !self.state.players[target as usize].alive {
            return ActionResult::err("Target eliminated");
        }
        let turn = self.state.turn;
        for (a, b) in [(pid, target), (target, pid)] {
            let rel = self.state.players[a as usize].diplo.entry(b).or_default();
            rel.met = true;
            rel.at_war = true;
            rel.war_turn = turn;
            rel.friendship = false;
            rel.opinion -= 30;
        }
        // Cancel trade routes between warring players
        self.state.trade_routes.retain(|tr| {
            let dest_owner = self.state.cities.get(&tr.dest_city).map(|c| c.owner);
            !((tr.owner == pid && dest_owner == Some(target))
                || (tr.owner == target && dest_owner == Some(pid)))
        });
        self.log_event(format!("T{turn} WAR: P{pid} declared war on P{target}"));
        ActionResult::ok(format!("Declared war on P{target}"))
    }

    fn act_make_peace(&mut self, pid: PlayerId, target: PlayerId) -> ActionResult {
        let rel = self.state.players[pid as usize]
            .diplo
            .get(&target)
            .cloned()
            .unwrap_or_default();
        if !rel.at_war {
            return ActionResult::err("Not at war");
        }
        if self.state.turn - rel.war_turn < 10 {
            return ActionResult::err("Must wait 10 turns before making peace");
        }
        for (a, b) in [(pid, target), (target, pid)] {
            let r = self.state.players[a as usize].diplo.entry(b).or_default();
            r.at_war = false;
        }
        self.log_event(format!("T{} PEACE: P{pid} made peace with P{target}", self.state.turn));
        ActionResult::ok(format!("Made peace with P{target}"))
    }

    fn complete_building(&mut self, pid: PlayerId, cid: CityId, bt: &str) {
        if let Some(bd) = self.db.buildings.get(bt).cloned() {
            if let Some(c) = self.state.cities.get_mut(&cid) {
                c.buildings.insert(bt.to_string());
                if bd.outer_defense_hp > 0 {
                    c.max_wall_hp = c.max_wall_hp.max(bd.outer_defense_hp);
                    c.wall_hp = c.wall_hp.max(bd.outer_defense_hp);
                    c.wall_strength = c.wall_strength.max(bd.outer_defense_strength);
                }
            }
            if bd.is_wonder {
                self.state.wonders_claimed.insert(bt.to_string());
                self.state.players[pid as usize].wonders_built += 1;
                self.log_event(format!("T{} WONDER: P{pid} completed {bt}", self.state.turn));
            }
        }
        self.check_all_count_boosts(pid);
    }

    /// Process end-of-turn yields, city growth, production, tech/civic completion, unit refresh,
    /// and strategic resource accumulation for player `pid`.
    pub fn end_player_turn(&mut self, pid: PlayerId) {
        if !self.state.players[pid as usize].alive || self.state.players[pid as usize].is_barbarian {
            return;
        }
        self.recompute_player_yields(pid);

        // 1. Treasury & Faith
        let (net_gpt, sci, cul, faith) = {
            let p = &self.state.players[pid as usize];
            (p.net_gpt, p.last_yields.science, p.last_yields.culture, p.last_yields.faith)
        };
        {
            let p = &mut self.state.players[pid as usize];
            p.gold = (p.gold + net_gpt).max(0.0);
            p.faith += faith;
        }

        // Phase 2 per-player ticks: Strategic Resource Consumption + Power Grid + CO2,
        // Great People points, Tourism & Culture, Spies, Diplomatic Favor
        self.tick_power_and_strategic_for_player(pid);
        self.tick_great_people_for_player(pid);
        self.tick_tourism_and_culture_for_player(pid);
        self.tick_spies_for_player(pid);
        self.tick_diplomatic_favor_for_player(pid);
        self.tick_city_states_for_player(pid);

        // 2. Tech & Civic research progression
        if self.state.players[pid as usize].current_tech.is_none() {
            if let Some(first) = self.available_techs(pid).into_iter().next() {
                self.state.players[pid as usize].current_tech = Some(first);
            }
        }
        if let Some(cur_t) = self.state.players[pid as usize].current_tech.clone() {
            let cost = self.effective_tech_cost(&cur_t);
            let done = {
                let p = &mut self.state.players[pid as usize];
                let e = p.tech_progress.entry(cur_t.clone()).or_insert(0.0);
                *e += sci;
                *e >= cost - 1e-6
            };
            if done {
                self.unlock_tech(pid, &cur_t);
            }
        }

        if self.state.players[pid as usize].current_civic.is_none() {
            if let Some(first) = self.available_civics(pid).into_iter().next() {
                self.state.players[pid as usize].current_civic = Some(first);
            }
        }
        if let Some(cur_c) = self.state.players[pid as usize].current_civic.clone() {
            let cost = self.effective_civic_cost(&cur_c);
            let done = {
                let p = &mut self.state.players[pid as usize];
                let e = p.civic_progress.entry(cur_c.clone()).or_insert(0.0);
                *e += cul;
                *e >= cost - 1e-6
            };
            if done {
                self.unlock_civic(pid, &cur_c);
            }
        }

        // 3. Process Cities: Growth, Border Expansion, Healing, Production Completion
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let growth_base = self.db.global_f64("CITY_GROWTH_THRESHOLD", 15.0);
        let growth_mult = self.db.global_f64("CITY_GROWTH_MULTIPLIER", 8.0);
        let growth_exp = self.db.global_f64("CITY_GROWTH_EXPONENT", 1.5);
        let city_ids: Vec<CityId> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.id)
            .collect();

        let mut completed_units: Vec<(HexCoord, String)> = Vec::new();
        let mut completed_buildings: Vec<(CityId, String)> = Vec::new();
        let mut completed_districts: Vec<(CityId, String)> = Vec::new();
        let mut completed_projects: Vec<(CityId, String)> = Vec::new();
        let mut borders_to_expand: Vec<CityId> = Vec::new();

        for cid in city_ids {
            let (prod_pts, food_pts, cul_pts, pop, housing, cur_item) = {
                let c = self.state.cities.get_mut(&cid).unwrap();
                c.has_attacked_this_turn = false;
                if c.hp < c.max_hp {
                    c.hp = (c.hp + 20).min(c.max_hp);
                }
                (
                    c.last_yields.production + c.prod_overflow,
                    c.last_yields.food,
                    c.last_yields.culture,
                    c.population,
                    c.housing,
                    c.current_production.clone(),
                )
            };

            // Growth (exact Civ 6 formula: 15 + 8*(pop-1) + (pop-1)^1.5)
            let surplus = food_pts - (pop as f64 * 2.0);
            let housing_factor = if (pop as f64) >= housing {
                0.25
            } else if (pop as f64) >= housing - 1.0 {
                0.5
            } else {
                1.0
            };
            let need_food =
                (growth_base + growth_mult * ((pop - 1) as f64) + ((pop - 1) as f64).powf(growth_exp))
                    * self.speed_mult;
            let mut expand_border = false;
            if let Some(c) = self.state.cities.get_mut(&cid) {
                c.prod_overflow = 0.0;
                if surplus > 0.0 {
                    c.food_stored += surplus * housing_factor;
                    if c.food_stored >= need_food {
                        c.food_stored -= need_food;
                        c.population += 1;
                    }
                }
                c.border_culture_stored += cul_pts;
                let border_cost = 15.0 * self.speed_mult;
                if c.border_culture_stored >= border_cost {
                    c.border_culture_stored -= border_cost;
                    expand_border = true;
                }
            }
            if expand_border {
                borders_to_expand.push(cid);
            }

            // Production progress
            if let Some(item) = cur_item {
                match item {
                    ProductionItem::Unit(ref ut) => {
                        let bonus_pct =
                            evaluate_unit_prod_modifier(&self.db, ut, &active_mods, self.diff_index);
                        let eff_prod = prod_pts * (1.0 + bonus_pct / 100.0);
                        let cost = self
                            .db
                            .units
                            .get(ut)
                            .map(|u| u.cost as f64 * self.speed_mult)
                            .unwrap_or(40.0);
                        let c = self.state.cities.get_mut(&cid).unwrap();
                        let e = c.prod_progress.entry(ut.clone()).or_insert(0.0);
                        *e += eff_prod;
                        if *e >= cost - 1e-6 {
                            c.prod_overflow = (*e - cost).max(0.0);
                            c.prod_progress.remove(ut);
                            c.current_production = None;
                            if ut == "UNIT_SETTLER" && c.population > 1 {
                                c.population -= 1;
                            }
                            completed_units.push((c.coord, ut.clone()));
                        }
                    }
                    ProductionItem::Building(ref bt) => {
                        let cost = self
                            .db
                            .buildings
                            .get(bt)
                            .map(|b| b.cost as f64 * self.speed_mult)
                            .unwrap_or(60.0);
                        let c = self.state.cities.get_mut(&cid).unwrap();
                        let e = c.prod_progress.entry(bt.clone()).or_insert(0.0);
                        *e += prod_pts;
                        if *e >= cost - 1e-6 {
                            c.prod_overflow = (*e - cost).max(0.0);
                            c.prod_progress.remove(bt);
                            c.current_production = None;
                            completed_buildings.push((cid, bt.clone()));
                        }
                    }
                    ProductionItem::District(ref dt, _) => {
                        let c = self.state.cities.get_mut(&cid).unwrap();
                        if let Some(d) = c
                            .districts
                            .iter_mut()
                            .find(|d| d.district_type == *dt && !d.completed)
                        {
                            d.progress += prod_pts;
                            if d.progress >= d.locked_cost - 1e-6 {
                                d.completed = true;
                                c.prod_overflow = (d.progress - d.locked_cost).max(0.0);
                                c.current_production = None;
                                completed_districts.push((cid, dt.clone()));
                            }
                        } else {
                            c.current_production = None;
                        }
                    }
                    ProductionItem::Project(ref pr) => {
                        let cost = 600.0 * self.speed_mult;
                        let c = self.state.cities.get_mut(&cid).unwrap();
                        let e = c.prod_progress.entry(pr.clone()).or_insert(0.0);
                        *e += prod_pts;
                        if *e >= cost - 1e-6 {
                            c.prod_progress.remove(pr);
                            c.current_production = None;
                            completed_projects.push((cid, pr.clone()));
                        }
                    }
                }
            }
        }

        drop(active_mods);

        for cid in borders_to_expand {
            self.expand_city_border(pid, cid);
        }
        for (coord, ut) in completed_units {
            self.spawn_unit(pid, &ut, coord);
        }
        for (cid, bt) in completed_buildings {
            self.complete_building(pid, cid, &bt);
        }
        for (cid, dt) in completed_districts {
            // Hammurabi free building when constructing a specialty district for the FIRST time!
            let first_time = self.state.players[pid as usize]
                .districts_built_first_time
                .insert(dt.clone());
            if first_time {
                let mods = collect_player_modifiers(&self.db, &self.state, pid);
                if has_hammurabi_free_building(&mods, &dt) {
                    if let Some(cheapest) = self
                        .db
                        .buildings
                        .values()
                        .filter(|b| {
                            !b.is_wonder
                                && b.prereq_district.as_deref() == Some(dt.as_str())
                                && b.prereq_buildings.is_empty()
                                && b.trait_type.is_none()
                        })
                        .min_by_key(|b| b.cost)
                        .map(|b| b.building_type.clone())
                    {
                        self.complete_building(pid, cid, &cheapest);
                        self.log_event(format!(
                            "T{} HAMMURABI_FREE_BLDG: P{pid} got free {cheapest} in {dt}!",
                            self.state.turn
                        ));
                    }
                }
            }
        }
        for (_cid, pr) in completed_projects {
            if pr.contains("LAUNCH_") || pr.contains("SPACE") {
                self.state.players[pid as usize].space_projects_done += 1;
            }
        }

        // 4. Refresh units (moves + healing when fortified/unmoved)
        let map_w = self.state.map_width;
        let plots = &self.state.plots;
        for u in self.state.units.values_mut().filter(|u| u.owner == pid) {
            if !u.acted_this_turn || u.fortify_turns > 0 {
                let pidx = (u.coord.y * map_w + u.coord.x) as usize;
                let heal = if plots[pidx].owner == Some(pid) {
                    15
                } else {
                    10
                };
                if u.hp < u.max_hp {
                    u.hp = (u.hp + heal).min(u.max_hp);
                }
            }
            u.moves = u.max_moves;
            u.has_attacked = false;
            u.acted_this_turn = false;
        }

        // Tick trade routes
        self.state.trade_routes.retain_mut(|tr| {
            if tr.owner == pid {
                tr.turns_remaining -= 1;
                tr.turns_remaining > 0
            } else {
                true
            }
        });

        self.check_all_count_boosts(pid);
        self.recompute_all_visibility();
        self.recompute_player_yields(pid);
    }

    fn expand_city_border(&mut self, pid: PlayerId, cid: CityId) {
        let Some(city_coord) = self.state.cities.get(&cid).map(|c| c.coord) else {
            return;
        };
        let candidates = hex_spiral(
            city_coord,
            3,
            self.state.map_width,
            self.state.map_height,
            self.state.config.wrap_horizontal,
        );
        let best = candidates
            .into_iter()
            .filter(|&c| {
                let pl = self.state.plot(c);
                pl.owner.is_none()
                    && neighbors(
                        c,
                        self.state.map_width,
                        self.state.map_height,
                        self.state.config.wrap_horizontal,
                    )
                    .into_iter()
                    .any(|nb| self.state.plot(nb).owning_city == Some(cid))
            })
            .max_by(|&a, &b| {
                let ya = self.compute_plot_yields(a, pid).total_value();
                let yb = self.compute_plot_yields(b, pid).total_value();
                ya.partial_cmp(&yb).unwrap_or(std::cmp::Ordering::Equal)
            });
        if let Some(c) = best {
            let pl = self.state.plot_mut(c);
            pl.owner = Some(pid);
            pl.owning_city = Some(cid);
        }
    }

    /// Run Barbarian turn (camp spawning + aggressive raids).
    pub fn run_barbarian_turn(&mut self) {
        if !self.state.config.enable_barbarians {
            return;
        }
        let bpid = self.barb_player_id();
        // Refresh barb moves
        for u in self.state.units.values_mut().filter(|u| u.owner == bpid) {
            u.moves = u.max_moves;
            u.has_attacked = false;
            u.acted_this_turn = false;
        }
        // Spawn a barb unit every 8 turns per active camp (capped)
        if self.state.turn % 8 == 0 {
            let barb_count = self.state.units.values().filter(|u| u.owner == bpid).count();
            let camps: Vec<HexCoord> = self
                .state
                .plots
                .iter()
                .filter(|pl| pl.barb_camp)
                .map(|pl| pl.coord)
                .collect();
            if barb_count < camps.len() * 2 + 4 {
                for cc in camps {
                    if !self.has_same_class_unit(cc, "UNIT_WARRIOR") {
                        self.spawn_unit(bpid, "UNIT_WARRIOR", cc);
                    }
                }
            }
        }
        // Move each barb toward nearest major unit/city and attack if adjacent
        let barb_ids: Vec<UnitId> = self
            .state
            .units
            .values()
            .filter(|u| u.owner == bpid)
            .map(|u| u.id)
            .collect();
        for uid in barb_ids {
            let Some(u) = self.state.units.get(&uid).cloned() else {
                continue;
            };
            // Attack adjacent major unit if any
            let adj_enemy = self
                .state
                .units
                .values()
                .find(|o| {
                    o.owner != bpid
                        && hex_distance(
                            u.coord,
                            o.coord,
                            self.state.map_width,
                            self.state.config.wrap_horizontal,
                        ) == 1
                })
                .map(|o| o.coord);
            if let Some(tc) = adj_enemy {
                self.act_melee_attack(bpid, uid, tc);
                continue;
            }
            // Otherwise step toward nearest non-barb unit within 6 hexes
            let nearest = self
                .state
                .units
                .values()
                .filter(|o| o.owner != bpid)
                .map(|o| {
                    (
                        hex_distance(
                            u.coord,
                            o.coord,
                            self.state.map_width,
                            self.state.config.wrap_horizontal,
                        ),
                        o.coord,
                    )
                })
                .filter(|&(d, _)| d <= 6)
                .min_by_key(|&(d, _)| d);
            if let Some((_, goal)) = nearest {
                let nbs = neighbors(
                    u.coord,
                    self.state.map_width,
                    self.state.map_height,
                    self.state.config.wrap_horizontal,
                );
                if let Some(step) = nbs
                    .into_iter()
                    .filter(|&nc| self.is_passable_land(nc))
                    .min_by_key(|&nc| {
                        hex_distance(
                            nc,
                            goal,
                            self.state.map_width,
                            self.state.config.wrap_horizontal,
                        )
                    })
                {
                    let _ = self.act_move_unit(bpid, uid, step);
                }
            }
        }
    }

    /// Advance global turn counter after all players + barbarians have acted, run Phase 2 global systems,
    /// check all 6 victory types & record telemetry.
    pub fn finish_global_turn(&mut self) {
        self.run_barbarian_turn();
        self.tick_barbarian_clans();
        self.tick_zombies();
        self.tick_loyalty_and_governors();
        self.tick_religion_pressure();
        self.state.turn += 1;
        self.tick_world_era_clock();
        self.tick_climate_and_disasters();
        self.tick_world_congress();
        self.recompute_monopolies();
        self.recompute_all_visibility();
        self.recompute_all_yields_and_scores();
        self.check_victory();
        self.record_turn_telemetry();
    }

    pub fn check_victory(&mut self) {
        if self.state.victory.is_some() {
            return;
        }
        let majors = self.major_player_count();

        // 1. Domination Victory: one player controls ALL original capitals (when >=2 exist)
        let orig_caps: Vec<PlayerId> = self
            .state
            .cities
            .values()
            .filter(|c| c.is_original_capital)
            .map(|c| c.owner)
            .collect();
        if orig_caps.len() >= 2 {
            let first = orig_caps[0];
            if orig_caps.iter().all(|&o| o == first) && first < majors {
                self.state.victory = Some(VictoryResult {
                    winner: first,
                    winner_civ: self.state.players[first as usize].civ_type.clone(),
                    victory_type: "DOMINATION".into(),
                    turn: self.state.turn,
                });
                return;
            }
        }
        let alive_majors: Vec<PlayerId> = (0..majors)
            .filter(|&pid| self.state.players[pid as usize].alive)
            .collect();
        if alive_majors.len() == 1 && majors >= 2 {
            let w = alive_majors[0];
            self.state.victory = Some(VictoryResult {
                winner: w,
                winner_civ: self.state.players[w as usize].civ_type.clone(),
                victory_type: "DOMINATION".into(),
                turn: self.state.turn,
            });
            return;
        }

        // 2. Science Victory: unlocked TECH_OFFWORLD_MISSION + 3 space projects
        for pid in 0..majors {
            let p = &self.state.players[pid as usize];
            if p.alive
                && p.techs_unlocked.contains("TECH_OFFWORLD_MISSION")
                && p.space_projects_done >= 3
            {
                self.state.victory = Some(VictoryResult {
                    winner: pid,
                    winner_civ: p.civ_type.clone(),
                    victory_type: "SCIENCE".into(),
                    turn: self.state.turn,
                });
                return;
            }
        }

        // 3. Cultural Victory: Visiting Tourists > every rival's Domestic Tourists (and >= 1)
        if majors >= 2 {
            for pid in 0..majors {
                let p = &self.state.players[pid as usize];
                if !p.alive || p.visiting_tourists < 1 {
                    continue;
                }
                let max_rival_dom = (0..majors)
                    .filter(|&o| o != pid && self.state.players[o as usize].alive)
                    .map(|o| self.state.players[o as usize].domestic_tourists)
                    .max()
                    .unwrap_or(0);
                if max_rival_dom > 0 && p.visiting_tourists > max_rival_dom {
                    self.state.victory = Some(VictoryResult {
                        winner: pid,
                        winner_civ: p.civ_type.clone(),
                        victory_type: "CULTURE".into(),
                        turn: self.state.turn,
                    });
                    return;
                }
            }
        }

        // 4. Religious Victory: Founded religion is majority in >50% of cities of EVERY living major civ
        if majors >= 2 {
            for pid in 0..majors {
                let Some(rid) = self.state.players[pid as usize].founded_religion else {
                    continue;
                };
                let all_converted = (0..majors)
                    .filter(|&o| self.state.players[o as usize].alive)
                    .all(|o| {
                        let ocities: Vec<&City> = self
                            .state
                            .cities
                            .values()
                            .filter(|c| c.owner == o)
                            .collect();
                        if ocities.is_empty() {
                            return false;
                        }
                        let conv = ocities
                            .iter()
                            .filter(|c| c.majority_religion == Some(rid))
                            .count();
                        conv * 2 > ocities.len()
                    });
                if all_converted {
                    self.state.victory = Some(VictoryResult {
                        winner: pid,
                        winner_civ: self.state.players[pid as usize].civ_type.clone(),
                        victory_type: "RELIGIOUS".into(),
                        turn: self.state.turn,
                    });
                    return;
                }
            }
        }

        // 5. Diplomatic Victory: >= 20 Diplomatic Victory Points
        for pid in 0..majors {
            let p = &self.state.players[pid as usize];
            if p.alive && p.diplo_vp >= 20 {
                self.state.victory = Some(VictoryResult {
                    winner: pid,
                    winner_civ: p.civ_type.clone(),
                    victory_type: "DIPLOMATIC".into(),
                    turn: self.state.turn,
                });
                return;
            }
        }

        // 6. Score Victory at max_turns
        if self.state.turn >= self.max_turns {
            if let Some(best) = (0..majors)
                .filter(|&pid| self.state.players[pid as usize].alive)
                .max_by_key(|&pid| self.state.players[pid as usize].score)
            {
                self.state.victory = Some(VictoryResult {
                    winner: best,
                    winner_civ: self.state.players[best as usize].civ_type.clone(),
                    victory_type: "SCORE".into(),
                    turn: self.state.turn,
                });
            }
        }
    }

    pub fn snapshot_metrics(&self) -> Vec<PlayerTurnMetrics> {
        let majors = self.major_player_count();
        (0..majors)
            .map(|pid| {
                let p = &self.state.players[pid as usize];
                let cities: Vec<&City> = self
                    .state
                    .cities
                    .values()
                    .filter(|c| c.owner == pid)
                    .collect();
                let pop: i32 = cities.iter().map(|c| c.population).sum();
                let units = self.state.units.values().filter(|u| u.owner == pid).count();
                let wars = p.diplo.values().filter(|d| d.at_war).count();
                let avg_loyalty = if cities.is_empty() {
                    100.0
                } else {
                    (cities.iter().map(|c| c.loyalty).sum::<f64>() / (cities.len() as f64) * 10.0)
                        .round()
                        / 10.0
                };
                let great_works: usize = cities.iter().map(|c| c.great_works.len()).sum();
                let powered_cities = cities.iter().filter(|c| c.is_powered && c.power_needed > 0).count();
                let religion_cities = p
                    .founded_religion
                    .map(|rid| {
                        self.state
                            .cities
                            .values()
                            .filter(|c| c.majority_religion == Some(rid))
                            .count()
                    })
                    .unwrap_or(0);
                PlayerTurnMetrics {
                    player_id: pid,
                    civ_type: p.civ_type.clone(),
                    alive: p.alive,
                    cities: cities.len(),
                    population: pop,
                    units,
                    military_strength: p.military_strength,
                    techs: p.techs_unlocked.len(),
                    civics: p.civics_unlocked.len(),
                    eurekas: p.tech_boosts.len(),
                    gold: (p.gold * 10.0).round() / 10.0,
                    gpt: (p.net_gpt * 10.0).round() / 10.0,
                    science: (p.last_yields.science * 10.0).round() / 10.0,
                    culture: (p.last_yields.culture * 10.0).round() / 10.0,
                    production: (p.last_yields.production * 10.0).round() / 10.0,
                    faith: (p.faith * 10.0).round() / 10.0,
                    score: p.score,
                    units_killed: p.units_killed,
                    units_lost: p.units_lost,
                    wars,
                    era_score: p.era_score,
                    age: p.age,
                    avg_loyalty,
                    governors: p.governors.len(),
                    great_people: p.recruited_gp.len(),
                    great_works,
                    tourism: p.tourism_per_turn,
                    visiting_tourists: p.visiting_tourists,
                    domestic_tourists: p.domestic_tourists,
                    diplo_vp: p.diplo_vp,
                    favor: (p.diplomatic_favor * 10.0).round() / 10.0,
                    religion_cities,
                    powered_cities,
                    co2: (p.co2_emitted * 10.0).round() / 10.0,
                    envoys: p.envoys,
                    suzerain_of: p.suzerain_count,
                    industries: p.industries_built.len(),
                    corporations: p.corporations_built.len(),
                    monopolies: p.monopolies_held.len(),
                    zombies_killed: p.zombies_killed,
                }
            })
            .collect()
    }

    pub fn record_turn_telemetry(&mut self) {
        let bpid = self.barb_player_id();
        let barb_units = self.state.units.values().filter(|u| u.owner == bpid).count();
        let barb_camps = self.state.plots.iter().filter(|p| p.barb_camp).count();
        let free_cities = self.state.cities.values().filter(|c| c.is_free_city).count();
        let rec = TurnRecord {
            turn: self.state.turn,
            global_era: self.state.global_era,
            climate_phase: self.state.climate.phase,
            total_co2: (self.state.climate.total_co2 * 10.0).round() / 10.0,
            players: self.snapshot_metrics(),
            barb_units,
            barb_camps,
            free_cities,
        };
        self.state.history.push(rec);
    }

    /// Strict Fog-of-War observation for player `pid` (human commander or AI agent).
    pub fn observe_player(&self, pid: PlayerId) -> PlayerObservation {
        let p = &self.state.players[pid as usize];
        let mut techs: Vec<String> = p.techs_unlocked.iter().cloned().collect();
        techs.sort();
        let mut civics: Vec<String> = p.civics_unlocked.iter().cloned().collect();
        civics.sort();

        let cities: Vec<City> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .cloned()
            .collect();
        let units: Vec<Unit> = self
            .state
            .units
            .values()
            .filter(|u| u.owner == pid)
            .cloned()
            .collect();

        let visible_enemy_units: Vec<VisibleUnitInfo> = self
            .state
            .units
            .values()
            .filter(|u| u.owner != pid && p.visible_plots.contains(&self.state.plot_index(u.coord)))
            .map(|u| VisibleUnitInfo {
                id: u.id,
                owner: u.owner,
                unit_type: u.unit_type.clone(),
                coord: u.coord,
                hp: u.hp,
                max_hp: u.max_hp,
                is_barbarian: self.state.players[u.owner as usize].is_barbarian,
                at_war: self.is_at_war(pid, u.owner),
            })
            .collect();

        let visible_enemy_cities: Vec<VisibleCityInfo> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner != pid && p.revealed_plots.contains(&self.state.plot_index(c.coord)))
            .map(|c| VisibleCityInfo {
                id: c.id,
                owner: c.owner,
                name: c.name.clone(),
                coord: c.coord,
                hp: c.hp,
                wall_hp: c.wall_hp,
                population: c.population,
                is_original_capital: c.is_original_capital,
                at_war: self.is_at_war(pid, c.owner),
            })
            .collect();

        let visible_barb_camps: Vec<HexCoord> = self
            .state
            .plots
            .iter()
            .enumerate()
            .filter(|(idx, pl)| pl.barb_camp && p.revealed_plots.contains(idx))
            .map(|(_, pl)| pl.coord)
            .collect();

        let visible_goody_huts: Vec<HexCoord> = self
            .state
            .plots
            .iter()
            .enumerate()
            .filter(|(idx, pl)| pl.goody_hut && p.revealed_plots.contains(idx))
            .map(|(_, pl)| pl.coord)
            .collect();

        let recent_events = self
            .state
            .event_log
            .iter()
            .rev()
            .take(15)
            .cloned()
            .collect::<Vec<_>>();

        PlayerObservation {
            turn: self.state.turn,
            max_turns: self.max_turns,
            player_id: pid,
            civ_type: p.civ_type.clone(),
            leader_type: p.leader_type.clone(),
            alive: p.alive,
            victory: self.state.victory.clone(),
            gold: (p.gold * 10.0).round() / 10.0,
            gpt: (p.net_gpt * 10.0).round() / 10.0,
            faith: (p.faith * 10.0).round() / 10.0,
            science: (p.last_yields.science * 10.0).round() / 10.0,
            culture: (p.last_yields.culture * 10.0).round() / 10.0,
            production: (p.last_yields.production * 10.0).round() / 10.0,
            military_strength: p.military_strength,
            score: p.score,
            current_tech: p.current_tech.clone(),
            current_civic: p.current_civic.clone(),
            techs_unlocked: techs,
            civics_unlocked: civics,
            available_techs: self.available_techs(pid),
            available_civics: self.available_civics(pid),
            government: p.government.clone(),
            slotted_policies: p.slotted_policies.clone(),
            strategic_stockpile: p.strategic_stockpile.clone(),
            cities,
            units,
            visible_enemy_units,
            visible_enemy_cities,
            visible_barb_camps,
            visible_goody_huts,
            revealed_count: p.revealed_plots.len(),
            total_plots: self.state.plots.len(),
            diplomacy: p.diplo.clone(),
            recent_events,
            global_era: self.state.global_era,
            era_score: p.era_score,
            age: p.age,
            commemoration: p.commemoration.clone(),
            available_governor_titles: p.available_governor_titles(),
            governors: p.governors.clone(),
            pantheon: p.pantheon.clone(),
            founded_religion: p.founded_religion,
            gp_points: p.gp_points.clone(),
            recruited_gp: p.recruited_gp.clone(),
            tourism_per_turn: p.tourism_per_turn,
            visiting_tourists: p.visiting_tourists,
            domestic_tourists: p.domestic_tourists,
            diplomatic_favor: (p.diplomatic_favor * 10.0).round() / 10.0,
            diplo_vp: p.diplo_vp,
            spy_cap: p.spy_cap,
            spy_missions: p.spy_missions.clone(),
            climate_phase: self.state.climate.phase,
            total_co2: (self.state.climate.total_co2 * 10.0).round() / 10.0,
            wc_next_session: self.state.world_congress.next_session_turn,
            wc_sessions: self.state.world_congress.session_count,
            envoys: p.envoys,
            suzerain_count: p.suzerain_count,
            city_states: self.state.city_states.clone(),
            barbarian_clans: self.state.barbarian_clans.clone(),
            industries_built: p.industries_built.clone(),
            corporations_built: p.corporations_built.clone(),
            monopolies_held: p.monopolies_held.clone(),
            zombie_deaths: self.state.zombies.deaths,
            zombie_cs_vs_human: self.zombie_combat_strength(false),
            zombies_killed: p.zombies_killed,
        }
    }
}
