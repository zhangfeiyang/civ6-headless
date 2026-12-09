//! Complete in-memory game state structs for the headless Civilization VI engine (Phase 1 + Phase 2).

use crate::db::Yields;
use crate::hex::HexCoord;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub type PlayerId = u8;
pub type CityId = u32;
pub type UnitId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgeType {
    Normal,
    Golden,
    Dark,
    Heroic,
}

impl Default for AgeType {
    fn default() -> Self {
        Self::Normal
    }
}

impl AgeType {
    /// Official Rise & Fall population loyalty pressure multiplier.
    pub fn loyalty_multiplier(self) -> f64 {
        match self {
            AgeType::Golden | AgeType::Heroic => 1.5,
            AgeType::Normal => 1.0,
            AgeType::Dark => 0.5,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_num_cs() -> usize {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameConfig {
    pub map_width: i32,
    pub map_height: i32,
    pub wrap_horizontal: bool,
    pub seed: u64,
    pub game_speed: String,
    pub difficulty: String,
    pub max_turns: i32,
    pub enable_barbarians: bool,
    #[serde(default = "default_true")]
    pub enable_disasters: bool,
    #[serde(default = "default_num_cs")]
    pub num_city_states: usize,
    #[serde(default = "default_true")]
    pub enable_barbarian_clans: bool,
    #[serde(default = "default_true")]
    pub enable_monopolies: bool,
    #[serde(default = "default_true")]
    pub enable_zombies: bool,
    pub players: Vec<PlayerSetup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSetup {
    pub civ_type: String,
    pub leader_type: String,
    pub is_human: bool,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            map_width: 44,
            map_height: 28,
            wrap_horizontal: true,
            seed: 42,
            game_speed: "GAMESPEED_STANDARD".into(),
            difficulty: "DIFFICULTY_PRINCE".into(),
            max_turns: 250,
            enable_barbarians: true,
            enable_disasters: true,
            num_city_states: 4,
            enable_barbarian_clans: true,
            enable_monopolies: true,
            enable_zombies: true,
            players: vec![
                PlayerSetup {
                    civ_type: "CIVILIZATION_BABYLON_STK".into(),
                    leader_type: "LEADER_HAMMURABI".into(),
                    is_human: true,
                },
                PlayerSetup {
                    civ_type: "CIVILIZATION_ROME".into(),
                    leader_type: "LEADER_TRAJAN".into(),
                    is_human: false,
                },
                PlayerSetup {
                    civ_type: "CIVILIZATION_GREECE".into(),
                    leader_type: "LEADER_PERICLES".into(),
                    is_human: false,
                },
                PlayerSetup {
                    civ_type: "CIVILIZATION_EGYPT".into(),
                    leader_type: "LEADER_CLEOPATRA".into(),
                    is_human: false,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plot {
    pub coord: HexCoord,
    pub terrain: String,
    pub feature: Option<String>,
    pub resource: Option<String>,
    pub improvement: Option<String>,
    pub improvement_pillaged: bool,
    pub has_river: bool,
    pub is_coastal_land: bool,
    pub owner: Option<PlayerId>,
    pub owning_city: Option<CityId>,
    pub district: Option<String>,
    pub district_pillaged: bool,
    pub wonder: Option<String>,
    pub goody_hut: bool,
    pub barb_camp: bool,
    pub continent_id: u8,
    // Phase 2: Gathering Storm Climate & Disasters
    #[serde(default)]
    pub flooded_level: u8, // 0=dry, 1=flooded, 2=submerged
    #[serde(default)]
    pub fertility_bonus: Yields,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProductionItem {
    Unit(String),
    Building(String),
    District(String, HexCoord),
    Project(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacedDistrict {
    pub district_type: String,
    pub coord: HexCoord,
    pub completed: bool,
    pub locked_cost: f64,
    pub progress: f64,
    pub pillaged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct City {
    pub id: CityId,
    pub owner: PlayerId,
    pub original_owner: PlayerId,
    pub is_original_capital: bool,
    pub name: String,
    pub coord: HexCoord,
    pub population: i32,
    pub food_stored: f64,
    pub border_culture_stored: f64,
    pub hp: i32,
    pub max_hp: i32,
    pub wall_hp: i32,
    pub max_wall_hp: i32,
    pub wall_strength: i32,
    pub has_attacked_this_turn: bool,
    pub districts: Vec<PlacedDistrict>,
    pub buildings: HashSet<String>,
    pub current_production: Option<ProductionItem>,
    pub prod_progress: HashMap<String, f64>,
    pub prod_overflow: f64,
    pub worked_plots: Vec<HexCoord>,
    pub last_yields: Yields,
    pub housing: f64,
    pub amenities: i32,
    // Phase 2: Loyalty, Power, Religion, Great Works & Tourism
    pub loyalty: f64,
    pub loyalty_per_turn: f64,
    pub is_free_city: bool,
    pub power_needed: i32,
    pub power_supplied: i32,
    pub is_powered: bool,
    pub religion_pressure: HashMap<u8, f64>,
    pub majority_religion: Option<u8>,
    pub great_works: Vec<String>,
    pub tourism_per_turn: f64,
}

impl City {
    pub fn has_district(&self, dtype: &str) -> bool {
        self.districts
            .iter()
            .any(|d| d.district_type == dtype && d.completed && !d.pillaged)
    }

    pub fn has_district_placed(&self, dtype: &str) -> bool {
        self.districts.iter().any(|d| d.district_type == dtype)
    }

    pub fn specialty_district_count(&self) -> i32 {
        self.districts
            .iter()
            .filter(|d| {
                d.district_type != "DISTRICT_CITY_CENTER"
                    && d.district_type != "DISTRICT_AQUEDUCT"
                    && d.district_type != "DISTRICT_NEIGHBORHOOD"
                    && d.district_type != "DISTRICT_DAM"
                    && d.district_type != "DISTRICT_CANAL"
                    && d.district_type != "DISTRICT_SPACEPORT"
            })
            .count() as i32
    }

    pub fn specialty_district_cap(&self) -> i32 {
        1 + ((self.population - 1).max(0) / 3)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unit {
    pub id: UnitId,
    pub owner: PlayerId,
    pub unit_type: String,
    pub coord: HexCoord,
    pub hp: i32,
    pub max_hp: i32,
    pub moves: f64,
    pub max_moves: f64,
    pub build_charges: i32,
    pub spread_charges: i32,
    pub religion_id: Option<u8>,
    pub xp: i32,
    pub level: i32,
    pub promotions: Vec<String>,
    pub fortify_turns: i32,
    pub has_attacked: bool,
    pub acted_this_turn: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRoute {
    pub origin_city: CityId,
    pub dest_city: CityId,
    pub owner: PlayerId,
    pub turns_remaining: i32,
    pub yields: Yields,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiploRelation {
    pub met: bool,
    pub at_war: bool,
    pub war_turn: i32,
    pub delegation_sent: bool,
    pub friendship: bool,
    pub open_borders: bool,
    pub opinion: i32,
    pub grievances: i32,
}

impl Default for DiploRelation {
    fn default() -> Self {
        Self {
            met: false,
            at_war: false,
            war_turn: 0,
            delegation_sent: false,
            friendship: false,
            open_borders: false,
            opinion: 0,
            grievances: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernorState {
    pub governor_type: String,
    pub assigned_city: Option<CityId>,
    pub turns_to_establish: i32,
    pub promotions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReligionState {
    pub id: u8,
    pub founder: PlayerId,
    pub name: String,
    pub beliefs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpyMission {
    pub spy_id: u32,
    pub owner: PlayerId,
    pub op_type: String,
    pub target_city: CityId,
    pub turns_remaining: i32,
    pub level: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveResolution {
    pub resolution_type: String,
    pub target_param: String,
    pub option_idx: u8, // 0 = Option A, 1 = Option B
    pub expires_turn: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorldCongressState {
    pub next_session_turn: i32,
    pub session_count: i32,
    pub pending_votes: HashMap<PlayerId, (String, u8, i32)>, // (resolution_type, option, favor_spent)
    pub active_resolutions: Vec<ActiveResolution>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClimateState {
    pub total_co2: f64,
    pub phase: i32, // 0..=7
    pub disasters_triggered: i32,
    pub flooded_plots: usize,
}

// ===== Phase 3 Runtime Structs =====

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CityStateRuntime {
    pub id: u16,
    pub civ_type: String,
    pub category: String,
    pub suzerain_trait: Option<String>,
    pub coord: HexCoord,
    pub envoys_by_player: HashMap<PlayerId, i32>,
    pub suzerain: Option<PlayerId>,
    pub levied_by: Option<(PlayerId, i32)>, // (player, expires_turn)
    pub alive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarbarianClan {
    pub id: u32,
    pub coord: HexCoord,
    pub tribe_type: String,
    pub conversion_points: f64,
    pub conversion_threshold: f64,
    pub bribed_until: HashMap<PlayerId, i32>,
    pub hire_cooldown: HashMap<PlayerId, i32>,
    pub incite_target: Option<PlayerId>,
    pub converted_cs_id: Option<u16>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorporationProduct {
    pub id: u32,
    pub resource_type: String,
    pub owner: PlayerId,
    pub city_id: CityId,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ZombieState {
    /// Official `GAME_NUMBER_OF_ZOMBIE_DEATHS` — Zombie CS = `20 + floor(deaths * 0.5)`.
    pub deaths: i32,
    pub spawned: i32,
    pub cities_razed: i32,
    pub graveyards: Vec<(HexCoord, i32)>,
    pub controlled_until: HashMap<UnitId, (PlayerId, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub civ_type: String,
    pub leader_type: String,
    pub is_human: bool,
    pub is_barbarian: bool,
    pub is_free_city_faction: bool,
    pub alive: bool,
    pub traits: Vec<String>,
    pub active_modifiers: Vec<String>,
    pub gold: f64,
    pub faith: f64,
    pub last_yields: Yields,
    pub net_gpt: f64,
    pub envoys: i32,
    pub techs_unlocked: HashSet<String>,
    pub tech_boosts: HashSet<String>,
    pub tech_progress: HashMap<String, f64>,
    pub current_tech: Option<String>,
    pub civics_unlocked: HashSet<String>,
    pub civic_boosts: HashSet<String>,
    pub civic_progress: HashMap<String, f64>,
    pub current_civic: Option<String>,
    pub government: String,
    pub slotted_policies: Vec<String>,
    pub strategic_stockpile: HashMap<String, i32>,
    pub strategic_shortage: HashSet<String>,
    pub luxury_owned: HashSet<String>,
    pub revealed_plots: HashSet<usize>,
    pub visible_plots: HashSet<usize>,
    pub diplo: HashMap<PlayerId, DiploRelation>,
    pub barbs_killed: i32,
    pub units_killed: i32,
    pub units_lost: i32,
    pub improvements_built: HashMap<String, i32>,
    pub districts_built_first_time: HashSet<String>,
    pub wonders_built: i32,
    pub space_projects_done: i32,
    pub science_victory_points: f64,
    pub science_vp_per_turn: f64,
    pub military_strength: i32,
    pub score: i32,
    pub era_index: i32,
    // Phase 2: Governors, Ages, Religion, Great People, Culture/Tourism, Espionage, Diplomacy/WC, CO2
    pub governor_titles_earned: i32,
    pub governor_titles_spent: i32,
    pub governors: HashMap<String, GovernorState>,
    pub era_score: i32,
    pub age: AgeType,
    pub commemoration: Option<String>,
    pub moments_earned: HashSet<String>,
    pub pantheon: Option<String>,
    pub founded_religion: Option<u8>,
    pub gp_points: HashMap<String, f64>,
    pub recruited_gp: Vec<String>,
    pub lifetime_culture: f64,
    pub tourism_per_turn: f64,
    pub lifetime_tourism_by_target: HashMap<PlayerId, f64>,
    pub domestic_tourists: i32,
    pub visiting_tourists: i32,
    pub diplomatic_favor: f64,
    pub diplo_vp: i32,
    pub spy_cap: i32,
    pub spy_missions: Vec<SpyMission>,
    pub co2_emitted: f64,
    // Phase 3: City-States / Influence, Monopolies & Corporations, Zombies
    pub influence_points: f64,
    pub suzerain_count: usize,
    pub industries_built: Vec<String>,
    pub corporations_built: Vec<String>,
    pub monopolies_held: Vec<String>,
    pub products_owned: usize,
    pub zombies_killed: i32,
}

impl Player {
    pub fn available_governor_titles(&self) -> i32 {
        (self.governor_titles_earned - self.governor_titles_spent).max(0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VictoryResult {
    pub winner: PlayerId,
    pub winner_civ: String,
    pub victory_type: String, // DOMINATION | SCIENCE | CULTURE | RELIGIOUS | DIPLOMATIC | SCORE
    pub turn: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerTurnMetrics {
    pub player_id: PlayerId,
    pub civ_type: String,
    pub alive: bool,
    pub cities: usize,
    pub population: i32,
    pub units: usize,
    pub military_strength: i32,
    pub techs: usize,
    pub civics: usize,
    pub eurekas: usize,
    pub gold: f64,
    pub gpt: f64,
    pub science: f64,
    pub culture: f64,
    pub production: f64,
    pub faith: f64,
    pub score: i32,
    pub units_killed: i32,
    pub units_lost: i32,
    pub wars: usize,
    // Phase 2 metrics
    pub era_score: i32,
    pub age: AgeType,
    pub avg_loyalty: f64,
    pub governors: usize,
    pub great_people: usize,
    pub great_works: usize,
    pub tourism: f64,
    pub visiting_tourists: i32,
    pub domestic_tourists: i32,
    pub diplo_vp: i32,
    pub favor: f64,
    pub religion_cities: usize,
    pub powered_cities: usize,
    pub co2: f64,
    // Phase 3 metrics
    pub envoys: i32,
    pub suzerain_of: usize,
    pub industries: usize,
    pub corporations: usize,
    pub monopolies: usize,
    pub zombies_killed: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnRecord {
    pub turn: i32,
    pub global_era: i32,
    pub climate_phase: i32,
    pub total_co2: f64,
    pub players: Vec<PlayerTurnMetrics>,
    pub barb_units: usize,
    pub barb_camps: usize,
    pub free_cities: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchSummary {
    pub seed: u64,
    pub turns_played: i32,
    pub game_speed: String,
    pub difficulty: String,
    pub final_climate_phase: i32,
    pub total_co2: f64,
    pub disasters_triggered: i32,
    pub wc_sessions: i32,
    pub city_states_total: usize,
    pub clans_converted: usize,
    pub zombie_deaths: i32,
    pub zombie_cities_razed: i32,
    pub monopolies_total: usize,
    pub victory: Option<VictoryResult>,
    pub final_standings: Vec<PlayerTurnMetrics>,
    pub elapsed_ms: f64,
    pub turns_per_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameState {
    pub config: GameConfig,
    pub turn: i32,
    pub active_player: PlayerId,
    pub map_width: i32,
    pub map_height: i32,
    pub plots: Vec<Plot>,
    pub players: Vec<Player>,
    pub cities: HashMap<CityId, City>,
    pub units: HashMap<UnitId, Unit>,
    pub trade_routes: Vec<TradeRoute>,
    pub next_city_id: CityId,
    pub next_unit_id: UnitId,
    pub next_spy_id: u32,
    pub wonders_claimed: HashSet<String>,
    pub victory: Option<VictoryResult>,
    pub history: Vec<TurnRecord>,
    pub event_log: Vec<String>,
    // Phase 2 global state
    pub global_era: i32,
    pub next_era_turn: i32,
    pub religions: Vec<ReligionState>,
    pub gp_pool: HashMap<String, Vec<String>>,
    pub gp_claimed: HashSet<String>,
    pub climate: ClimateState,
    pub world_congress: WorldCongressState,
    // Phase 3 global state
    pub city_states: Vec<CityStateRuntime>,
    pub barbarian_clans: Vec<BarbarianClan>,
    pub next_clan_id: u32,
    pub products: Vec<CorporationProduct>,
    pub zombies: ZombieState,
}

impl GameState {
    #[inline]
    pub fn plot_index(&self, c: HexCoord) -> usize {
        (c.y * self.map_width + c.x) as usize
    }

    #[inline]
    pub fn plot(&self, c: HexCoord) -> &Plot {
        &self.plots[self.plot_index(c)]
    }

    #[inline]
    pub fn plot_mut(&mut self, c: HexCoord) -> &mut Plot {
        let idx = self.plot_index(c);
        &mut self.plots[idx]
    }
}
