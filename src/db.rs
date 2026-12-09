//! Full data-driven loader for Civilization VI's `DebugGameplay.sqlite` (Phase 1 + Phase 2).
//!
//! Reads base + Rise & Fall + Gathering Storm tables directly from the user's local SQLite cache:
//! Terrains, Features, Resources, Resource_Consumption, Improvements, Technologies, Civics, Boosts,
//! Units (+ Units_XP2, UnitPromotions), Districts (+ Adjacencies, GP Points), Buildings (+ Buildings_XP2,
//! GreatWork slots, GP Points), Policies, Governments, Civilizations, Leaders, Governors (+ Promotions),
//! GreatPersonClasses, GreatPersonIndividuals (+ ActionModifiers), GreatWorks, Beliefs, Projects,
//! Moments, CommemorationTypes, Resolutions, RandomEvents, GlobalParameters, and the complete
//! Modifier / DynamicModifier / RequirementSet graph.

use rusqlite::{Connection, Result as SqlResult};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Yields {
    pub food: f64,
    pub production: f64,
    pub gold: f64,
    pub science: f64,
    pub culture: f64,
    pub faith: f64,
}

impl Yields {
    pub fn add_yield(&mut self, yield_type: &str, amount: f64) {
        match yield_type {
            "YIELD_FOOD" => self.food += amount,
            "YIELD_PRODUCTION" => self.production += amount,
            "YIELD_GOLD" => self.gold += amount,
            "YIELD_SCIENCE" => self.science += amount,
            "YIELD_CULTURE" => self.culture += amount,
            "YIELD_FAITH" => self.faith += amount,
            _ => {}
        }
    }

    pub fn add(&mut self, other: &Yields) {
        self.food += other.food;
        self.production += other.production;
        self.gold += other.gold;
        self.science += other.science;
        self.culture += other.culture;
        self.faith += other.faith;
    }

    pub fn total_value(&self) -> f64 {
        self.food * 1.4
            + self.production * 1.8
            + self.gold * 0.6
            + self.science * 2.0
            + self.culture * 1.8
            + self.faith * 0.9
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerrainDef {
    pub terrain_type: String,
    pub mountain: bool,
    pub hills: bool,
    pub water: bool,
    pub shallow_water: bool,
    pub impassable: bool,
    pub movement_cost: i32,
    pub defense_modifier: i32,
    pub appeal: i32,
    pub base_yields: Yields,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureDef {
    pub feature_type: String,
    pub movement_change: i32,
    pub impassable: bool,
    pub natural_wonder: bool,
    pub removable: bool,
    pub remove_tech: Option<String>,
    pub defense_modifier: i32,
    pub adds_fresh_water: bool,
    pub appeal: i32,
    pub forest: bool,
    pub base_yields: Yields,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceDef {
    pub resource_type: String,
    pub resource_class: String,
    pub happiness: i32,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub frequency: i32,
    pub sea_frequency: i32,
    pub base_yields: Yields,
    pub valid_terrains: HashSet<String>,
    pub valid_features: HashSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceConsumptionDef {
    pub resource_type: String,
    pub accumulate: bool,
    pub power_provided: i32,
    pub co2_per_kwh: i32,
    pub base_extraction_rate: i32,
    pub improved_extraction_rate: i32,
    pub stockpile_cap: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementDef {
    pub improvement_type: String,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub buildable: bool,
    pub housing: f64,
    pub tiles_required: i32,
    pub defense_modifier: i32,
    pub barbarian_camp: bool,
    pub goody: bool,
    pub dispersal_gold: i32,
    pub trait_type: Option<String>,
    pub base_yields: Yields,
    pub valid_terrains: HashSet<String>,
    pub valid_features: HashSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechDef {
    pub tech_type: String,
    pub cost: i32,
    pub era_type: String,
    pub repeatable: bool,
    pub embark_all: bool,
    pub prereqs: Vec<String>,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CivicDef {
    pub civic_type: String,
    pub cost: i32,
    pub era_type: String,
    pub repeatable: bool,
    pub prereqs: Vec<String>,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoostDef {
    pub boost_id: i32,
    pub tech_type: Option<String>,
    pub civic_type: Option<String>,
    pub boost_pct: i32,
    pub boost_class: String,
    pub num_items: i32,
    pub unit1_type: Option<String>,
    pub building_type: Option<String>,
    pub district_type: Option<String>,
    pub improvement_type: Option<String>,
    pub resource_type: Option<String>,
    pub boosting_tech: Option<String>,
    pub boosting_civic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitDef {
    pub unit_type: String,
    pub domain: String,
    pub formation_class: String,
    pub promotion_class: Option<String>,
    pub cost: i32,
    pub combat: i32,
    pub ranged_combat: i32,
    pub bombard: i32,
    pub range: i32,
    pub base_moves: i32,
    pub base_sight: i32,
    pub build_charges: i32,
    pub spread_charges: i32,
    pub religious_strength: i32,
    pub found_city: bool,
    pub found_religion: bool,
    pub make_trade_route: bool,
    pub can_capture: bool,
    pub can_train: bool,
    pub is_spy: bool,
    pub maintenance: i32,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub prereq_district: Option<String>,
    pub obsolete_tech: Option<String>,
    pub mandatory_obsolete_tech: Option<String>,
    pub strategic_resource: Option<String>,
    pub resource_cost: i32,
    pub resource_maint_type: Option<String>,
    pub resource_maint_amount: i32,
    pub trait_type: Option<String>,
    pub zone_of_control: bool,
    pub air_slots: i32,
    pub upgrades_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdjacencyDef {
    pub id: String,
    pub yield_type: String,
    pub yield_change: i32,
    pub tiles_required: i32,
    pub other_district_adjacent: bool,
    pub adjacent_sea_resource: bool,
    pub adjacent_terrain: Option<String>,
    pub adjacent_feature: Option<String>,
    pub adjacent_river: bool,
    pub adjacent_wonder: bool,
    pub adjacent_natural_wonder: bool,
    pub adjacent_improvement: Option<String>,
    pub adjacent_district: Option<String>,
    pub adjacent_resource: bool,
    pub adjacent_resource_class: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DistrictDef {
    pub district_type: String,
    pub cost: i32,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub requires_placement: bool,
    pub requires_population: bool,
    pub city_center: bool,
    pub coast: bool,
    pub one_per_city: bool,
    pub housing: i32,
    pub entertainment: i32,
    pub maintenance: i32,
    pub hit_points: i32,
    pub can_attack: bool,
    pub air_slots: i32,
    pub trait_type: Option<String>,
    pub adjacencies: Vec<String>,
    pub modifiers: Vec<String>,
    pub gp_points: Vec<(String, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingDef {
    pub building_type: String,
    pub cost: i32,
    pub prereq_district: Option<String>,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub is_wonder: bool,
    pub max_player_instances: i32,
    pub max_world_instances: i32,
    pub housing: i32,
    pub entertainment: i32,
    pub maintenance: i32,
    pub outer_defense_hp: i32,
    pub outer_defense_strength: i32,
    pub required_power: i32,
    pub power_resource_converted: Option<String>,
    pub blocks_coastal_flooding: bool,
    pub prevents_floods: bool,
    pub great_work_slots: i32,
    pub theming_tourism_mult: i32,
    pub trait_type: Option<String>,
    pub prereq_buildings: Vec<String>,
    pub base_yields: Yields,
    pub modifiers: Vec<String>,
    pub gp_points: Vec<(String, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyDef {
    pub policy_type: String,
    pub slot_type: String,
    pub prereq_civic: Option<String>,
    pub prereq_tech: Option<String>,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernmentDef {
    pub gov_type: String,
    pub prereq_civic: Option<String>,
    pub tier: String,
    pub influence_points_per_turn: i32,
    pub slots: HashMap<String, i32>,
    pub modifiers: Vec<String>,
}

// ===== Phase 2 Definitions =====

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernorPromotionDef {
    pub promo_type: String,
    pub level: i32,
    pub base_ability: bool,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernorDef {
    pub governor_type: String,
    pub identity_pressure: i32,
    pub transition_strength: i32, // 150 => 3 turns to establish, 100 => 5 turns
    pub assign_city_state: bool,
    pub trait_type: Option<String>,
    pub promotions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GreatPersonIndividualDef {
    pub individual_type: String,
    pub class_type: String,
    pub era_type: String,
    pub era_index: i32,
    pub action_charges: i32,
    pub action_modifiers: Vec<String>,
    pub great_works: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GreatWorkDef {
    pub work_type: String,
    pub object_type: String,
    pub gp_individual: Option<String>,
    pub tourism: i32,
    pub era_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeliefDef {
    pub belief_type: String,
    pub belief_class: String, // BELIEF_CLASS_PANTHEON, BELIEF_CLASS_FOLLOWER, BELIEF_CLASS_FOUNDER, ...
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDef {
    pub project_type: String,
    pub cost: i32,
    pub prereq_tech: Option<String>,
    pub prereq_civic: Option<String>,
    pub prereq_district: Option<String>,
    pub space_race: bool,
    pub outer_defense_repair: bool,
    pub required_power: i32,
    pub gp_points: Vec<(String, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MomentDef {
    pub moment_type: String,
    pub era_score: i32,
    pub repeat_cooldown: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommemorationDef {
    pub comm_type: String,
    pub min_era: Option<String>,
    pub max_era: Option<String>,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolutionDef {
    pub resolution_type: String,
    pub target_kind: String,
    pub earliest_era: Option<String>,
    pub latest_era: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpyOpDef {
    pub op_type: String,
    pub turns: i32,
    pub base_prob: i32,
    pub level_prob_change: i32,
    pub target_district: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RandomEventDef {
    pub event_type: String,
    pub severity: i32,
    pub climate_points: i32,
    pub chance_per_degree: i32,
    pub hexes: i32,
    pub yield_bonuses: Vec<(String, i32)>,
}

// ===== Phase 3 Definitions (City-States & New Frontier Pass Modes) =====

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CityStateDef {
    pub civ_type: String,
    pub leader_type: String,
    pub category: String, // SCIENTIFIC | CULTURAL | INDUSTRIAL | TRADE | MILITARISTIC | RELIGIOUS
    pub suzerain_trait: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarbarianTribeDef {
    pub tribe_type: String,
    pub is_coastal: bool,
    pub turns_to_spawn: i32,
    pub percent_ranged: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModifierArg {
    pub name: String,
    pub arg_type: String,
    pub value: String,
    pub extra: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModifierDef {
    pub modifier_id: String,
    pub modifier_type: String,
    pub collection_type: String,
    pub effect_type: String,
    pub run_once: bool,
    pub permanent: bool,
    pub owner_req_set: Option<String>,
    pub subject_req_set: Option<String>,
    pub args: HashMap<String, ModifierArg>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequirementDef {
    pub req_id: String,
    pub req_type: String,
    pub inverse: bool,
    pub args: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequirementSetDef {
    pub set_id: String,
    pub set_type: String,
    pub requirement_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartingUnitDef {
    pub unit_type: String,
    pub era: String,
    pub quantity: i32,
    pub ai_only: bool,
    pub min_difficulty: Option<String>,
    pub difficulty_delta: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CivDef {
    pub civ_type: String,
    pub traits: Vec<String>,
    pub starting_level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaderDef {
    pub leader_type: String,
    pub inherit_from: Option<String>,
    pub traits: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSpeedDef {
    pub speed_type: String,
    pub cost_multiplier: i32,
    pub max_turns: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbStats {
    pub total_tables: usize,
    pub technologies: usize,
    pub civics: usize,
    pub boosts: usize,
    pub units: usize,
    pub districts: usize,
    pub buildings: usize,
    pub improvements: usize,
    pub resources: usize,
    pub policies: usize,
    pub governments: usize,
    pub civilizations: usize,
    pub leaders: usize,
    pub governors: usize,
    pub governor_promotions: usize,
    pub great_people: usize,
    pub great_works: usize,
    pub beliefs: usize,
    pub projects: usize,
    pub resolutions: usize,
    pub moments: usize,
    pub commemorations: usize,
    pub random_events: usize,
    pub city_states: usize,
    pub barbarian_tribes: usize,
    pub resource_industries: usize,
    pub resource_corporations: usize,
    pub modifiers: usize,
    pub distinct_collection_types: usize,
    pub distinct_effect_types: usize,
    pub distinct_requirement_types: usize,
}

/// Immutable game rulebook loaded from `DebugGameplay.sqlite`.
#[derive(Debug, Clone)]
pub struct GameDatabase {
    pub source_path: PathBuf,
    pub stats: DbStats,
    pub global_params: HashMap<String, String>,
    pub difficulties: Vec<String>,
    pub eras: HashMap<String, i32>,
    pub era_names_ordered: Vec<String>,
    pub game_speeds: HashMap<String, GameSpeedDef>,
    pub terrains: HashMap<String, TerrainDef>,
    pub features: HashMap<String, FeatureDef>,
    pub resources: HashMap<String, ResourceDef>,
    pub resource_consumption: HashMap<String, ResourceConsumptionDef>,
    pub improvements: HashMap<String, ImprovementDef>,
    pub technologies: HashMap<String, TechDef>,
    pub civics: HashMap<String, CivicDef>,
    pub boosts: Vec<BoostDef>,
    pub units: HashMap<String, UnitDef>,
    pub adjacencies: HashMap<String, AdjacencyDef>,
    pub districts: HashMap<String, DistrictDef>,
    pub buildings: HashMap<String, BuildingDef>,
    pub policies: HashMap<String, PolicyDef>,
    pub governments: HashMap<String, GovernmentDef>,
    pub civilizations: HashMap<String, CivDef>,
    pub leaders: HashMap<String, LeaderDef>,
    pub trait_modifiers: HashMap<String, Vec<String>>,
    pub governors: HashMap<String, GovernorDef>,
    pub governor_promotions: HashMap<String, GovernorPromotionDef>,
    pub great_person_classes: Vec<String>,
    pub great_people: HashMap<String, GreatPersonIndividualDef>,
    pub great_works: HashMap<String, GreatWorkDef>,
    pub beliefs: HashMap<String, BeliefDef>,
    pub projects: HashMap<String, ProjectDef>,
    pub moments: HashMap<String, MomentDef>,
    pub commemorations: HashMap<String, CommemorationDef>,
    pub resolutions: Vec<ResolutionDef>,
    pub spy_ops: HashMap<String, SpyOpDef>,
    pub random_events: Vec<RandomEventDef>,
    pub city_states: Vec<CityStateDef>,
    pub barbarian_tribes: Vec<BarbarianTribeDef>,
    pub resource_industries: HashMap<String, String>,
    pub resource_corporations: HashMap<String, String>,
    pub modifiers: HashMap<String, ModifierDef>,
    pub requirements: HashMap<String, RequirementDef>,
    pub requirement_sets: HashMap<String, RequirementSetDef>,
    pub starting_units: Vec<StartingUnitDef>,
}

impl GameDatabase {
    pub fn find_default_sqlite() -> Option<PathBuf> {
        if let Ok(p) = std::env::var("CIV6_SQLITE_PATH") {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                return Some(pb);
            }
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let base = PathBuf::from(local_app).join("Firaxis Games");
            if let Ok(entries) = std::fs::read_dir(&base) {
                for ent in entries.flatten() {
                    let name = ent.file_name().to_string_lossy().to_string();
                    if name.contains("Civilization VI") {
                        let cand = ent.path().join("Cache").join("DebugGameplay.sqlite");
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                }
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            for rel in [
                "Library/Application Support/Sid Meier's Civilization VI/Cache/DebugGameplay.sqlite",
                ".local/share/aspyr-media/Sid Meier's Civilization VI/Cache/DebugGameplay.sqlite",
            ] {
                let cand = PathBuf::from(&home).join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        None
    }

    pub fn load_from_sqlite<P: AsRef<Path>>(path: P) -> SqlResult<Self> {
        let path_ref = path.as_ref();
        let conn = Connection::open(path_ref)?;

        let total_tables: usize = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
            [],
            |r| r.get::<_, i64>(0),
        )? as usize;

        // GlobalParameters
        let mut global_params = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT Name, Value FROM GlobalParameters")?;
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?
                .flatten()
            {
                if let Some(v) = row.1 {
                    global_params.insert(row.0, v);
                }
            }
        }

        // Difficulties
        let mut difficulties = Vec::new();
        for row in conn
            .prepare("SELECT DifficultyType FROM Difficulties ORDER BY rowid")?
            .query_map([], |r| r.get::<_, String>(0))?
            .flatten()
        {
            difficulties.push(row);
        }

        // Eras
        let mut eras = HashMap::new();
        let mut era_pairs: Vec<(i32, String)> = Vec::new();
        for row in conn
            .prepare("SELECT EraType, ChronologyIndex FROM Eras")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?)))?
            .flatten()
        {
            eras.insert(row.0.clone(), row.1);
            era_pairs.push((row.1, row.0));
        }
        era_pairs.sort_by_key(|(idx, _)| *idx);
        let era_names_ordered: Vec<String> = era_pairs.into_iter().map(|(_, n)| n).collect();

        // GameSpeeds
        let mut speed_turns: HashMap<String, i32> = HashMap::new();
        for row in conn
            .prepare("SELECT GameSpeedType, SUM(TurnsPerIncrement) FROM GameSpeed_Turns GROUP BY GameSpeedType")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?)))?
            .flatten()
        {
            speed_turns.insert(row.0, row.1);
        }
        let mut game_speeds = HashMap::new();
        for row in conn
            .prepare("SELECT GameSpeedType, CostMultiplier FROM GameSpeeds")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?)))?
            .flatten()
        {
            let max_turns = *speed_turns.get(&row.0).unwrap_or(&500);
            game_speeds.insert(
                row.0.clone(),
                GameSpeedDef {
                    speed_type: row.0,
                    cost_multiplier: row.1,
                    max_turns,
                },
            );
        }

        // Terrains
        let mut terrains = HashMap::new();
        for row in conn
            .prepare("SELECT TerrainType, Mountain, Hills, Water, ShallowWater, Impassable, MovementCost, DefenseModifier, Appeal FROM Terrains")?
            .query_map([], |r| {
                Ok(TerrainDef {
                    terrain_type: r.get(0)?,
                    mountain: r.get::<_, i32>(1).unwrap_or(0) != 0,
                    hills: r.get::<_, i32>(2).unwrap_or(0) != 0,
                    water: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    shallow_water: r.get::<_, i32>(4).unwrap_or(0) != 0,
                    impassable: r.get::<_, i32>(5).unwrap_or(0) != 0,
                    movement_cost: r.get::<_, i32>(6).unwrap_or(1),
                    defense_modifier: r.get::<_, i32>(7).unwrap_or(0),
                    appeal: r.get::<_, i32>(8).unwrap_or(0),
                    base_yields: Yields::default(),
                })
            })?
            .flatten()
        {
            terrains.insert(row.terrain_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT TerrainType, YieldType, YieldChange FROM Terrain_YieldChanges")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(t) = terrains.get_mut(&row.0) {
                t.base_yields.add_yield(&row.1, row.2 as f64);
            }
        }

        // Features
        let mut features = HashMap::new();
        for row in conn
            .prepare("SELECT FeatureType, MovementChange, Impassable, NaturalWonder, Removable, RemoveTech, DefenseModifier, AddsFreshWater, Appeal, Forest FROM Features")?
            .query_map([], |r| {
                Ok(FeatureDef {
                    feature_type: r.get(0)?,
                    movement_change: r.get::<_, i32>(1).unwrap_or(0),
                    impassable: r.get::<_, i32>(2).unwrap_or(0) != 0,
                    natural_wonder: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    removable: r.get::<_, i32>(4).unwrap_or(0) != 0,
                    remove_tech: r.get(5).ok(),
                    defense_modifier: r.get::<_, i32>(6).unwrap_or(0),
                    adds_fresh_water: r.get::<_, i32>(7).unwrap_or(0) != 0,
                    appeal: r.get::<_, i32>(8).unwrap_or(0),
                    forest: r.get::<_, i32>(9).unwrap_or(0) != 0,
                    base_yields: Yields::default(),
                })
            })?
            .flatten()
        {
            features.insert(row.feature_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT FeatureType, YieldType, YieldChange FROM Feature_YieldChanges")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(f) = features.get_mut(&row.0) {
                f.base_yields.add_yield(&row.1, row.2 as f64);
            }
        }

        // Resources + Resource_Consumption (Gathering Storm power/CO2/extraction)
        let mut resources = HashMap::new();
        for row in conn
            .prepare("SELECT ResourceType, ResourceClassType, Happiness, PrereqTech, PrereqCivic, Frequency, SeaFrequency FROM Resources")?
            .query_map([], |r| {
                Ok(ResourceDef {
                    resource_type: r.get(0)?,
                    resource_class: r.get(1)?,
                    happiness: r.get::<_, i32>(2).unwrap_or(0),
                    prereq_tech: r.get(3).ok(),
                    prereq_civic: r.get(4).ok(),
                    frequency: r.get::<_, i32>(5).unwrap_or(0),
                    sea_frequency: r.get::<_, i32>(6).unwrap_or(0),
                    base_yields: Yields::default(),
                    valid_terrains: HashSet::new(),
                    valid_features: HashSet::new(),
                })
            })?
            .flatten()
        {
            resources.insert(row.resource_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT ResourceType, YieldType, YieldChange FROM Resource_YieldChanges")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(res) = resources.get_mut(&row.0) {
                res.base_yields.add_yield(&row.1, row.2 as f64);
            }
        }
        for row in conn
            .prepare("SELECT ResourceType, TerrainType FROM Resource_ValidTerrains")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(res) = resources.get_mut(&row.0) {
                res.valid_terrains.insert(row.1);
            }
        }
        for row in conn
            .prepare("SELECT ResourceType, FeatureType FROM Resource_ValidFeatures")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(res) = resources.get_mut(&row.0) {
                res.valid_features.insert(row.1);
            }
        }

        let mut resource_consumption = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT ResourceType, Accumulate, PowerProvided, CO2perkWh, BaseExtractionRate, ImprovedExtractionRate, StockpileCap FROM Resource_Consumption",
        ) {
            for row in stmt
                .query_map([], |r| {
                    Ok(ResourceConsumptionDef {
                        resource_type: r.get(0)?,
                        accumulate: r.get::<_, i32>(1).unwrap_or(1) != 0,
                        power_provided: r.get::<_, i32>(2).unwrap_or(0),
                        co2_per_kwh: r.get::<_, i32>(3).unwrap_or(0),
                        base_extraction_rate: r.get::<_, i32>(4).unwrap_or(0),
                        improved_extraction_rate: r.get::<_, i32>(5).unwrap_or(2),
                        stockpile_cap: r.get::<_, i32>(6).unwrap_or(50),
                    })
                })?
                .flatten()
            {
                resource_consumption.insert(row.resource_type.clone(), row);
            }
        }

        // Improvements
        let mut improvements = HashMap::new();
        for row in conn
            .prepare("SELECT ImprovementType, PrereqTech, PrereqCivic, Buildable, Housing, TilesRequired, DefenseModifier, BarbarianCamp, Goody, DispersalGold, TraitType FROM Improvements")?
            .query_map([], |r| {
                let h = r.get::<_, i32>(4).unwrap_or(0) as f64;
                let tr = r.get::<_, i32>(5).unwrap_or(1).max(1);
                Ok(ImprovementDef {
                    improvement_type: r.get(0)?,
                    prereq_tech: r.get(1).ok(),
                    prereq_civic: r.get(2).ok(),
                    buildable: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    housing: h / (tr as f64),
                    tiles_required: tr,
                    defense_modifier: r.get::<_, i32>(6).unwrap_or(0),
                    barbarian_camp: r.get::<_, i32>(7).unwrap_or(0) != 0,
                    goody: r.get::<_, i32>(8).unwrap_or(0) != 0,
                    dispersal_gold: r.get::<_, i32>(9).unwrap_or(0),
                    trait_type: r.get(10).ok(),
                    base_yields: Yields::default(),
                    valid_terrains: HashSet::new(),
                    valid_features: HashSet::new(),
                })
            })?
            .flatten()
        {
            improvements.insert(row.improvement_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT ImprovementType, YieldType, YieldChange FROM Improvement_YieldChanges")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(imp) = improvements.get_mut(&row.0) {
                imp.base_yields.add_yield(&row.1, row.2 as f64);
            }
        }
        for row in conn
            .prepare("SELECT ImprovementType, TerrainType FROM Improvement_ValidTerrains")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(imp) = improvements.get_mut(&row.0) {
                imp.valid_terrains.insert(row.1);
            }
        }
        for row in conn
            .prepare("SELECT ImprovementType, FeatureType FROM Improvement_ValidFeatures")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(imp) = improvements.get_mut(&row.0) {
                imp.valid_features.insert(row.1);
            }
        }

        // Technologies
        let mut technologies = HashMap::new();
        for row in conn
            .prepare("SELECT TechnologyType, Cost, EraType, Repeatable, EmbarkAll FROM Technologies")?
            .query_map([], |r| {
                Ok(TechDef {
                    tech_type: r.get(0)?,
                    cost: r.get::<_, i32>(1).unwrap_or(50),
                    era_type: r.get::<_, String>(2).unwrap_or_else(|_| "ERA_ANCIENT".into()),
                    repeatable: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    embark_all: r.get::<_, i32>(4).unwrap_or(0) != 0,
                    prereqs: Vec::new(),
                    modifiers: Vec::new(),
                })
            })?
            .flatten()
        {
            technologies.insert(row.tech_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT Technology, PrereqTech FROM TechnologyPrereqs")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(t) = technologies.get_mut(&row.0) {
                t.prereqs.push(row.1);
            }
        }
        for row in conn
            .prepare("SELECT TechnologyType, ModifierId FROM TechnologyModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(t) = technologies.get_mut(&row.0) {
                t.modifiers.push(row.1);
            }
        }

        // Civics
        let mut civics = HashMap::new();
        for row in conn
            .prepare("SELECT CivicType, Cost, EraType, Repeatable FROM Civics")?
            .query_map([], |r| {
                Ok(CivicDef {
                    civic_type: r.get(0)?,
                    cost: r.get::<_, i32>(1).unwrap_or(20),
                    era_type: r.get::<_, String>(2).unwrap_or_else(|_| "ERA_ANCIENT".into()),
                    repeatable: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    prereqs: Vec::new(),
                    modifiers: Vec::new(),
                })
            })?
            .flatten()
        {
            civics.insert(row.civic_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT Civic, PrereqCivic FROM CivicPrereqs")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(c) = civics.get_mut(&row.0) {
                c.prereqs.push(row.1);
            }
        }
        for row in conn
            .prepare("SELECT CivicType, ModifierId FROM CivicModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(c) = civics.get_mut(&row.0) {
                c.modifiers.push(row.1);
            }
        }

        // Boosts
        let mut boosts = Vec::new();
        for row in conn
            .prepare("SELECT BoostID, TechnologyType, CivicType, Boost, BoostClass, NumItems, Unit1Type, BuildingType, DistrictType, ImprovementType, ResourceType, BoostingTechType, BoostingCivicType FROM Boosts")?
            .query_map([], |r| {
                Ok(BoostDef {
                    boost_id: r.get::<_, i32>(0).unwrap_or(0),
                    tech_type: r.get(1).ok(),
                    civic_type: r.get(2).ok(),
                    boost_pct: r.get::<_, i32>(3).unwrap_or(40),
                    boost_class: r.get::<_, String>(4).unwrap_or_default(),
                    num_items: r.get::<_, i32>(5).unwrap_or(1),
                    unit1_type: r.get(6).ok(),
                    building_type: r.get(7).ok(),
                    district_type: r.get(8).ok(),
                    improvement_type: r.get(9).ok(),
                    resource_type: r.get(10).ok(),
                    boosting_tech: r.get(11).ok(),
                    boosting_civic: r.get(12).ok(),
                })
            })?
            .flatten()
        {
            boosts.push(row);
        }

        // Units + Units_XP2 + UnitUpgrades
        let mut units = HashMap::new();
        for row in conn
            .prepare(
                "SELECT u.UnitType, u.Domain, u.FormationClass, u.PromotionClass, u.Cost, u.Combat, u.RangedCombat, u.Bombard, u.Range, u.BaseMoves, u.BaseSightRange, u.BuildCharges, u.SpreadCharges, u.ReligiousStrength, u.FoundCity, u.FoundReligion, u.MakeTradeRoute, u.CanCapture, u.CanTrain, u.Spy, u.Maintenance, u.PrereqTech, u.PrereqCivic, u.PrereqDistrict, u.ObsoleteTech, u.MandatoryObsoleteTech, u.StrategicResource, u.TraitType, u.ZoneOfControl, u.AirSlots, x.ResourceCost, x.ResourceMaintenanceType, x.ResourceMaintenanceAmount
                 FROM Units u LEFT JOIN Units_XP2 x ON u.UnitType = x.UnitType",
            )?
            .query_map([], |r| {
                Ok(UnitDef {
                    unit_type: r.get(0)?,
                    domain: r.get::<_, String>(1).unwrap_or_else(|_| "DOMAIN_LAND".into()),
                    formation_class: r.get::<_, String>(2).unwrap_or_else(|_| "FORMATION_CLASS_LAND_COMBAT".into()),
                    promotion_class: r.get(3).ok(),
                    cost: r.get::<_, i32>(4).unwrap_or(40),
                    combat: r.get::<_, i32>(5).unwrap_or(0),
                    ranged_combat: r.get::<_, i32>(6).unwrap_or(0),
                    bombard: r.get::<_, i32>(7).unwrap_or(0),
                    range: r.get::<_, i32>(8).unwrap_or(0),
                    base_moves: r.get::<_, i32>(9).unwrap_or(2),
                    base_sight: r.get::<_, i32>(10).unwrap_or(2),
                    build_charges: r.get::<_, i32>(11).unwrap_or(0),
                    spread_charges: r.get::<_, i32>(12).unwrap_or(0),
                    religious_strength: r.get::<_, i32>(13).unwrap_or(0),
                    found_city: r.get::<_, i32>(14).unwrap_or(0) != 0,
                    found_religion: r.get::<_, i32>(15).unwrap_or(0) != 0,
                    make_trade_route: r.get::<_, i32>(16).unwrap_or(0) != 0,
                    can_capture: r.get::<_, i32>(17).unwrap_or(1) != 0,
                    can_train: r.get::<_, i32>(18).unwrap_or(1) != 0,
                    is_spy: r.get::<_, i32>(19).unwrap_or(0) != 0,
                    maintenance: r.get::<_, i32>(20).unwrap_or(0),
                    prereq_tech: r.get(21).ok(),
                    prereq_civic: r.get(22).ok(),
                    prereq_district: r.get(23).ok(),
                    obsolete_tech: r.get(24).ok(),
                    mandatory_obsolete_tech: r.get(25).ok(),
                    strategic_resource: r.get(26).ok(),
                    trait_type: r.get(27).ok(),
                    zone_of_control: r.get::<_, i32>(28).unwrap_or(0) != 0,
                    air_slots: r.get::<_, i32>(29).unwrap_or(0),
                    resource_cost: r.get::<_, i32>(30).unwrap_or(0),
                    resource_maint_type: r.get(31).ok(),
                    resource_maint_amount: r.get::<_, i32>(32).unwrap_or(0),
                    upgrades_to: None,
                })
            })?
            .flatten()
        {
            units.insert(row.unit_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT Unit, UpgradeUnit FROM UnitUpgrades")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(u) = units.get_mut(&row.0) {
                u.upgrades_to = Some(row.1);
            }
        }

        // Adjacencies & Districts (+ District_GreatPersonPoints)
        let mut adjacencies = HashMap::new();
        for row in conn
            .prepare("SELECT ID, YieldType, YieldChange, TilesRequired, OtherDistrictAdjacent, AdjacentSeaResource, AdjacentTerrain, AdjacentFeature, AdjacentRiver, AdjacentWonder, AdjacentNaturalWonder, AdjacentImprovement, AdjacentDistrict, AdjacentResource, AdjacentResourceClass FROM Adjacency_YieldChanges")?
            .query_map([], |r| {
                Ok(AdjacencyDef {
                    id: r.get(0)?,
                    yield_type: r.get(1)?,
                    yield_change: r.get::<_, i32>(2).unwrap_or(0),
                    tiles_required: r.get::<_, i32>(3).unwrap_or(1).max(1),
                    other_district_adjacent: r.get::<_, i32>(4).unwrap_or(0) != 0,
                    adjacent_sea_resource: r.get::<_, i32>(5).unwrap_or(0) != 0,
                    adjacent_terrain: r.get(6).ok(),
                    adjacent_feature: r.get(7).ok(),
                    adjacent_river: r.get::<_, i32>(8).unwrap_or(0) != 0,
                    adjacent_wonder: r.get::<_, i32>(9).unwrap_or(0) != 0,
                    adjacent_natural_wonder: r.get::<_, i32>(10).unwrap_or(0) != 0,
                    adjacent_improvement: r.get(11).ok(),
                    adjacent_district: r.get(12).ok(),
                    adjacent_resource: r.get::<_, i32>(13).unwrap_or(0) != 0,
                    adjacent_resource_class: r.get(14).ok(),
                })
            })?
            .flatten()
        {
            adjacencies.insert(row.id.clone(), row);
        }

        let mut districts = HashMap::new();
        for row in conn
            .prepare("SELECT DistrictType, Cost, PrereqTech, PrereqCivic, RequiresPlacement, RequiresPopulation, CityCenter, Coast, OnePerCity, Housing, Entertainment, Maintenance, HitPoints, CanAttack, AirSlots, TraitType FROM Districts")?
            .query_map([], |r| {
                Ok(DistrictDef {
                    district_type: r.get(0)?,
                    cost: r.get::<_, i32>(1).unwrap_or(54),
                    prereq_tech: r.get(2).ok(),
                    prereq_civic: r.get(3).ok(),
                    requires_placement: r.get::<_, i32>(4).unwrap_or(1) != 0,
                    requires_population: r.get::<_, i32>(5).unwrap_or(1) != 0,
                    city_center: r.get::<_, i32>(6).unwrap_or(0) != 0,
                    coast: r.get::<_, i32>(7).unwrap_or(0) != 0,
                    one_per_city: r.get::<_, i32>(8).unwrap_or(1) != 0,
                    housing: r.get::<_, i32>(9).unwrap_or(0),
                    entertainment: r.get::<_, i32>(10).unwrap_or(0),
                    maintenance: r.get::<_, i32>(11).unwrap_or(0),
                    hit_points: r.get::<_, i32>(12).unwrap_or(0),
                    can_attack: r.get::<_, i32>(13).unwrap_or(0) != 0,
                    air_slots: r.get::<_, i32>(14).unwrap_or(0),
                    trait_type: r.get(15).ok(),
                    adjacencies: Vec::new(),
                    modifiers: Vec::new(),
                    gp_points: Vec::new(),
                })
            })?
            .flatten()
        {
            districts.insert(row.district_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT DistrictType, YieldChangeId FROM District_Adjacencies")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(d) = districts.get_mut(&row.0) {
                d.adjacencies.push(row.1);
            }
        }
        for row in conn
            .prepare("SELECT DistrictType, ModifierId FROM DistrictModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(d) = districts.get_mut(&row.0) {
                d.modifiers.push(row.1);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT DistrictType, GreatPersonClassType, PointsPerTurn FROM District_GreatPersonPoints") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
                .flatten()
            {
                if let Some(d) = districts.get_mut(&row.0) {
                    d.gp_points.push((row.1, row.2));
                }
            }
        }

        // Buildings + Buildings_XP2 + Building_GreatWorks + Building_GreatPersonPoints
        let mut buildings = HashMap::new();
        for row in conn
            .prepare(
                "SELECT b.BuildingType, b.Cost, b.PrereqDistrict, b.PrereqTech, b.PrereqCivic, b.IsWonder, b.MaxPlayerInstances, b.MaxWorldInstances, b.Housing, b.Entertainment, b.Maintenance, b.OuterDefenseHitPoints, b.OuterDefenseStrength, b.TraitType, x.RequiredPower, x.ResourceTypeConvertedToPower, x.BlocksCoastalFlooding, x.PreventsFloods
                 FROM Buildings b LEFT JOIN Buildings_XP2 x ON b.BuildingType = x.BuildingType",
            )?
            .query_map([], |r| {
                Ok(BuildingDef {
                    building_type: r.get(0)?,
                    cost: r.get::<_, i32>(1).unwrap_or(60),
                    prereq_district: r.get(2).ok(),
                    prereq_tech: r.get(3).ok(),
                    prereq_civic: r.get(4).ok(),
                    is_wonder: r.get::<_, i32>(5).unwrap_or(0) != 0,
                    max_player_instances: r.get::<_, i32>(6).unwrap_or(-1),
                    max_world_instances: r.get::<_, i32>(7).unwrap_or(-1),
                    housing: r.get::<_, i32>(8).unwrap_or(0),
                    entertainment: r.get::<_, i32>(9).unwrap_or(0),
                    maintenance: r.get::<_, i32>(10).unwrap_or(0),
                    outer_defense_hp: r.get::<_, i32>(11).unwrap_or(0),
                    outer_defense_strength: r.get::<_, i32>(12).unwrap_or(0),
                    trait_type: r.get(13).ok(),
                    required_power: r.get::<_, i32>(14).unwrap_or(0),
                    power_resource_converted: r.get(15).ok(),
                    blocks_coastal_flooding: r.get::<_, i32>(16).unwrap_or(0) != 0,
                    prevents_floods: r.get::<_, i32>(17).unwrap_or(0) != 0,
                    great_work_slots: 0,
                    theming_tourism_mult: 100,
                    prereq_buildings: Vec::new(),
                    base_yields: Yields::default(),
                    modifiers: Vec::new(),
                    gp_points: Vec::new(),
                })
            })?
            .flatten()
        {
            buildings.insert(row.building_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT BuildingType, YieldType, YieldChange FROM Building_YieldChanges")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(b) = buildings.get_mut(&row.0) {
                b.base_yields.add_yield(&row.1, row.2 as f64);
            }
        }
        for row in conn
            .prepare("SELECT Building, PrereqBuilding FROM BuildingPrereqs")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(b) = buildings.get_mut(&row.0) {
                b.prereq_buildings.push(row.1);
            }
        }
        for row in conn
            .prepare("SELECT BuildingType, ModifierId FROM BuildingModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(b) = buildings.get_mut(&row.0) {
                b.modifiers.push(row.1);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT BuildingType, NumSlots, ThemingTourismMultiplier FROM Building_GreatWorks") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?, r.get::<_, i32>(2).unwrap_or(100))))?
                .flatten()
            {
                if let Some(b) = buildings.get_mut(&row.0) {
                    b.great_work_slots += row.1;
                    b.theming_tourism_mult = b.theming_tourism_mult.max(row.2);
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT BuildingType, GreatPersonClassType, PointsPerTurn FROM Building_GreatPersonPoints") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
                .flatten()
            {
                if let Some(b) = buildings.get_mut(&row.0) {
                    b.gp_points.push((row.1, row.2));
                }
            }
        }

        // Policies & Governments
        let mut policies = HashMap::new();
        for row in conn
            .prepare("SELECT PolicyType, GovernmentSlotType, PrereqCivic, PrereqTech FROM Policies")?
            .query_map([], |r| {
                Ok(PolicyDef {
                    policy_type: r.get(0)?,
                    slot_type: r.get(1)?,
                    prereq_civic: r.get(2).ok(),
                    prereq_tech: r.get(3).ok(),
                    modifiers: Vec::new(),
                })
            })?
            .flatten()
        {
            policies.insert(row.policy_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT PolicyType, ModifierId FROM PolicyModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(p) = policies.get_mut(&row.0) {
                p.modifiers.push(row.1);
            }
        }

        let mut governments = HashMap::new();
        for row in conn
            .prepare("SELECT GovernmentType, PrereqCivic, Tier, InfluencePointsPerTurn FROM Governments")?
            .query_map([], |r| {
                Ok(GovernmentDef {
                    gov_type: r.get(0)?,
                    prereq_civic: r.get(1).ok(),
                    tier: r.get::<_, String>(2).unwrap_or_else(|_| "Tier0".into()),
                    influence_points_per_turn: r.get::<_, i32>(3).unwrap_or(1),
                    slots: HashMap::new(),
                    modifiers: Vec::new(),
                })
            })?
            .flatten()
        {
            governments.insert(row.gov_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT GovernmentType, GovernmentSlotType, NumSlots FROM Government_SlotCounts")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
            .flatten()
        {
            if let Some(g) = governments.get_mut(&row.0) {
                g.slots.insert(row.1, row.2);
            }
        }
        for row in conn
            .prepare("SELECT GovernmentType, ModifierId FROM GovernmentModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(g) = governments.get_mut(&row.0) {
                g.modifiers.push(row.1);
            }
        }

        // Civilizations, Leaders, TraitModifiers
        let mut civilizations = HashMap::new();
        for row in conn
            .prepare("SELECT CivilizationType, StartingCivilizationLevelType FROM Civilizations")?
            .query_map([], |r| {
                Ok(CivDef {
                    civ_type: r.get(0)?,
                    traits: Vec::new(),
                    starting_level: r.get::<_, String>(1).unwrap_or_default(),
                })
            })?
            .flatten()
        {
            civilizations.insert(row.civ_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT CivilizationType, TraitType FROM CivilizationTraits")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(c) = civilizations.get_mut(&row.0) {
                c.traits.push(row.1);
            }
        }

        let mut leaders = HashMap::new();
        for row in conn
            .prepare("SELECT LeaderType, InheritFrom FROM Leaders")?
            .query_map([], |r| {
                Ok(LeaderDef {
                    leader_type: r.get(0)?,
                    inherit_from: r.get(1).ok(),
                    traits: Vec::new(),
                })
            })?
            .flatten()
        {
            leaders.insert(row.leader_type.clone(), row);
        }
        for row in conn
            .prepare("SELECT LeaderType, TraitType FROM LeaderTraits")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(l) = leaders.get_mut(&row.0) {
                l.traits.push(row.1);
            }
        }

        let mut trait_modifiers: HashMap<String, Vec<String>> = HashMap::new();
        for row in conn
            .prepare("SELECT TraitType, ModifierId FROM TraitModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            trait_modifiers.entry(row.0).or_default().push(row.1);
        }

        // ===== Phase 2 Tables =====

        // Governors & Promotions
        let mut governors = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT GovernorType, IdentityPressure, TransitionStrength, AssignCityState, TraitType FROM Governors") {
            for row in stmt
                .query_map([], |r| {
                    Ok(GovernorDef {
                        governor_type: r.get(0)?,
                        identity_pressure: r.get::<_, i32>(1).unwrap_or(8),
                        transition_strength: r.get::<_, i32>(2).unwrap_or(100),
                        assign_city_state: r.get::<_, i32>(3).unwrap_or(0) != 0,
                        trait_type: r.get(4).ok(),
                        promotions: Vec::new(),
                    })
                })?
                .flatten()
            {
                governors.insert(row.governor_type.clone(), row);
            }
        }
        let mut governor_promotions = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT GovernorPromotionType, Level, BaseAbility FROM GovernorPromotions") {
            for row in stmt
                .query_map([], |r| {
                    Ok(GovernorPromotionDef {
                        promo_type: r.get(0)?,
                        level: r.get::<_, i32>(1).unwrap_or(0),
                        base_ability: r.get::<_, i32>(2).unwrap_or(0) != 0,
                        modifiers: Vec::new(),
                    })
                })?
                .flatten()
            {
                governor_promotions.insert(row.promo_type.clone(), row);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT GovernorType, GovernorPromotion FROM GovernorPromotionSets") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                if let Some(g) = governors.get_mut(&row.0) {
                    g.promotions.push(row.1);
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT GovernorPromotionType, ModifierId FROM GovernorPromotionModifiers") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                if let Some(gp) = governor_promotions.get_mut(&row.0) {
                    gp.modifiers.push(row.1);
                }
            }
        }

        // Great People & Great Works
        let mut great_person_classes = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT GreatPersonClassType FROM GreatPersonClasses") {
            for row in stmt.query_map([], |r| r.get::<_, String>(0))?.flatten() {
                great_person_classes.push(row);
            }
        }
        let mut great_people = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT GreatPersonIndividualType, GreatPersonClassType, EraType, ActionCharges FROM GreatPersonIndividuals") {
            for row in stmt
                .query_map([], |r| {
                    let era: String = r.get::<_, String>(2).unwrap_or_else(|_| "ERA_CLASSICAL".into());
                    let eidx = *eras.get(&era).unwrap_or(&1);
                    Ok(GreatPersonIndividualDef {
                        individual_type: r.get(0)?,
                        class_type: r.get(1)?,
                        era_type: era,
                        era_index: eidx,
                        action_charges: r.get::<_, i32>(3).unwrap_or(1),
                        action_modifiers: Vec::new(),
                        great_works: Vec::new(),
                    })
                })?
                .flatten()
            {
                great_people.insert(row.individual_type.clone(), row);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT GreatPersonIndividualType, ModifierId FROM GreatPersonIndividualActionModifiers") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                if let Some(gp) = great_people.get_mut(&row.0) {
                    gp.action_modifiers.push(row.1);
                }
            }
        }
        let mut great_works = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT GreatWorkType, GreatWorkObjectType, GreatPersonIndividualType, Tourism, EraType FROM GreatWorks") {
            for row in stmt
                .query_map([], |r| {
                    Ok(GreatWorkDef {
                        work_type: r.get(0)?,
                        object_type: r.get(1)?,
                        gp_individual: r.get(2).ok(),
                        tourism: r.get::<_, i32>(3).unwrap_or(2),
                        era_type: r.get(4).ok(),
                    })
                })?
                .flatten()
            {
                if let Some(ref gpi) = row.gp_individual {
                    if let Some(gp) = great_people.get_mut(gpi) {
                        gp.great_works.push(row.work_type.clone());
                    }
                }
                great_works.insert(row.work_type.clone(), row);
            }
        }

        // Beliefs & BeliefModifiers
        let mut beliefs = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT BeliefType, BeliefClassType FROM Beliefs") {
            for row in stmt
                .query_map([], |r| {
                    Ok(BeliefDef {
                        belief_type: r.get(0)?,
                        belief_class: r.get(1)?,
                        modifiers: Vec::new(),
                    })
                })?
                .flatten()
            {
                beliefs.insert(row.belief_type.clone(), row);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT BeliefType, ModifierID FROM BeliefModifiers") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                if let Some(b) = beliefs.get_mut(&row.0) {
                    b.modifiers.push(row.1);
                }
            }
        }

        // Projects
        let mut projects = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT p.ProjectType, p.Cost, p.PrereqTech, p.PrereqCivic, p.PrereqDistrict, p.SpaceRace, p.OuterDefenseRepair, x.RequiredPowerWhileActive
             FROM Projects p LEFT JOIN Projects_XP2 x ON p.ProjectType = x.ProjectType",
        ) {
            for row in stmt
                .query_map([], |r| {
                    Ok(ProjectDef {
                        project_type: r.get(0)?,
                        cost: r.get::<_, i32>(1).unwrap_or(100),
                        prereq_tech: r.get(2).ok(),
                        prereq_civic: r.get(3).ok(),
                        prereq_district: r.get(4).ok(),
                        space_race: r.get::<_, i32>(5).unwrap_or(0) != 0,
                        outer_defense_repair: r.get::<_, i32>(6).unwrap_or(0) != 0,
                        required_power: r.get::<_, i32>(7).unwrap_or(0),
                        gp_points: Vec::new(),
                    })
                })?
                .flatten()
            {
                projects.insert(row.project_type.clone(), row);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT ProjectType, GreatPersonClassType, Points FROM Project_GreatPersonPoints") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?)))?
                .flatten()
            {
                if let Some(p) = projects.get_mut(&row.0) {
                    p.gp_points.push((row.1, row.2));
                }
            }
        }

        // Moments & Commemorations
        let mut moments = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT MomentType, EraScore, RepeatTurnCooldown FROM Moments") {
            for row in stmt
                .query_map([], |r| {
                    Ok(MomentDef {
                        moment_type: r.get(0)?,
                        era_score: r.get::<_, i32>(1).unwrap_or(1),
                        repeat_cooldown: r.get::<_, i32>(2).unwrap_or(0),
                    })
                })?
                .flatten()
            {
                moments.insert(row.moment_type.clone(), row);
            }
        }
        let mut commemorations = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT CommemorationType, MinimumGameEra, MaximumGameEra FROM CommemorationTypes") {
            for row in stmt
                .query_map([], |r| {
                    Ok(CommemorationDef {
                        comm_type: r.get(0)?,
                        min_era: r.get(1).ok(),
                        max_era: r.get(2).ok(),
                        modifiers: Vec::new(),
                    })
                })?
                .flatten()
            {
                commemorations.insert(row.comm_type.clone(), row);
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT CommemorationType, ModifierId FROM CommemorationModifiers") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                if let Some(c) = commemorations.get_mut(&row.0) {
                    c.modifiers.push(row.1);
                }
            }
        }

        // World Congress Resolutions
        let mut resolutions = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT ResolutionType, TargetKind, EarliestEra, LatestEra FROM Resolutions") {
            for row in stmt
                .query_map([], |r| {
                    Ok(ResolutionDef {
                        resolution_type: r.get(0)?,
                        target_kind: r.get::<_, String>(1).unwrap_or_else(|_| "PLAYER".into()),
                        earliest_era: r.get(2).ok(),
                        latest_era: r.get(3).ok(),
                    })
                })?
                .flatten()
            {
                resolutions.push(row);
            }
        }

        // Spy Operations from UnitOperations
        let mut spy_ops = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT OperationType, Turns, BaseProbability, LevelProbChange, TargetDistrict FROM UnitOperations WHERE OperationType LIKE 'UNITOPERATION_SPY_%'",
        ) {
            for row in stmt
                .query_map([], |r| {
                    Ok(SpyOpDef {
                        op_type: r.get(0)?,
                        turns: r.get::<_, i32>(1).unwrap_or(8).max(1),
                        base_prob: r.get::<_, i32>(2).unwrap_or(14),
                        level_prob_change: r.get::<_, i32>(3).unwrap_or(2),
                        target_district: r.get(4).ok(),
                    })
                })?
                .flatten()
            {
                spy_ops.insert(row.op_type.clone(), row);
            }
        }

        // RandomEvents (Disasters)
        let mut random_events = Vec::new();
        let mut event_yields: HashMap<String, Vec<(String, i32)>> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT RandomEventType, YieldType, Amount FROM RandomEvent_Yields") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2).unwrap_or(1))))?
                .flatten()
            {
                event_yields.entry(row.0).or_default().push((row.1, row.2));
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT RandomEventType, Severity, ClimateChangePoints, ChanceIncreasePerDegree, Hexes FROM RandomEvents") {
            for row in stmt
                .query_map([], |r| {
                    let et: String = r.get(0)?;
                    let y = event_yields.get(&et).cloned().unwrap_or_default();
                    Ok(RandomEventDef {
                        event_type: et,
                        severity: r.get::<_, i32>(1).unwrap_or(1),
                        climate_points: r.get::<_, i32>(2).unwrap_or(0),
                        chance_per_degree: r.get::<_, i32>(3).unwrap_or(0),
                        hexes: r.get::<_, i32>(4).unwrap_or(3),
                        yield_bonuses: y,
                    })
                })?
                .flatten()
            {
                random_events.push(row);
            }
        }

        // ===== Phase 3 Tables: City-States, Barbarian Clans, Monopolies & Corporations =====
        let mut city_states = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT c.CivilizationType, cl.LeaderType, l.InheritFrom, lt.TraitType
             FROM Civilizations c
             JOIN CivilizationLeaders cl ON c.CivilizationType = cl.CivilizationType
             JOIN Leaders l ON cl.LeaderType = l.LeaderType
             LEFT JOIN LeaderTraits lt ON l.LeaderType = lt.LeaderType
             WHERE c.StartingCivilizationLevelType = 'CIVILIZATION_LEVEL_CITY_STATE'
             ORDER BY c.CivilizationType",
        ) {
            let mut seen_cs = HashSet::new();
            for row in stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })?
                .flatten()
            {
                if seen_cs.insert(row.0.clone()) {
                    let inh = row.2.unwrap_or_default();
                    let category = if inh.contains("SCIENTIFIC") {
                        "SCIENTIFIC"
                    } else if inh.contains("CULTURAL") {
                        "CULTURAL"
                    } else if inh.contains("INDUSTRIAL") {
                        "INDUSTRIAL"
                    } else if inh.contains("TRADE") {
                        "TRADE"
                    } else if inh.contains("MILITARISTIC") {
                        "MILITARISTIC"
                    } else {
                        "RELIGIOUS"
                    }
                    .to_string();
                    city_states.push(CityStateDef {
                        civ_type: row.0,
                        leader_type: row.1,
                        category,
                        suzerain_trait: row.3,
                    });
                }
            }
        }

        let mut barbarian_tribes = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT TribeType, IsCoastal, TurnsToWarriorSpawn, PercentRangedUnits FROM BarbarianTribes",
        ) {
            for row in stmt
                .query_map([], |r| {
                    Ok(BarbarianTribeDef {
                        tribe_type: r.get(0)?,
                        is_coastal: r.get::<_, i32>(1).unwrap_or(0) != 0,
                        turns_to_spawn: r.get::<_, i32>(2).unwrap_or(10).max(4),
                        percent_ranged: r.get::<_, i32>(3).unwrap_or(25),
                    })
                })?
                .flatten()
            {
                barbarian_tribes.push(row);
            }
        }

        let mut resource_industries = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT ResourceType, ResourceEffect FROM ResourceIndustries") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                resource_industries.insert(row.0, row.1);
            }
        }

        let mut resource_corporations = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT ResourceType, ResourceEffect FROM ResourceCorporations") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .flatten()
            {
                resource_corporations.insert(row.0, row.1);
            }
        }

        // Full Modifier & Requirement Graph
        let mut dyn_mods: HashMap<String, (String, String)> = HashMap::new();
        let mut distinct_cols = HashSet::new();
        let mut distinct_effs = HashSet::new();
        for row in conn
            .prepare("SELECT ModifierType, CollectionType, EffectType FROM DynamicModifiers")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .flatten()
        {
            distinct_cols.insert(row.1.clone());
            distinct_effs.insert(row.2.clone());
            dyn_mods.insert(row.0, (row.1, row.2));
        }

        let mut modifiers = HashMap::new();
        for row in conn
            .prepare("SELECT ModifierId, ModifierType, RunOnce, Permanent, OwnerRequirementSetId, SubjectRequirementSetId FROM Modifiers")?
            .query_map([], |r| {
                let mtype: String = r.get(1)?;
                let (col, eff) = dyn_mods
                    .get(&mtype)
                    .cloned()
                    .unwrap_or_else(|| ("COLLECTION_OWNER".into(), mtype.clone()));
                Ok(ModifierDef {
                    modifier_id: r.get(0)?,
                    modifier_type: mtype,
                    collection_type: col,
                    effect_type: eff,
                    run_once: r.get::<_, i32>(2).unwrap_or(0) != 0,
                    permanent: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    owner_req_set: r.get(4).ok(),
                    subject_req_set: r.get(5).ok(),
                    args: HashMap::new(),
                })
            })?
            .flatten()
        {
            modifiers.insert(row.modifier_id.clone(), row);
        }
        for row in conn
            .prepare("SELECT ModifierId, Name, Type, Value, Extra FROM ModifierArguments")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    ModifierArg {
                        name: r.get(1)?,
                        arg_type: r.get::<_, String>(2).unwrap_or_else(|_| "ARGTYPE_IDENTITY".into()),
                        value: r.get::<_, String>(3).unwrap_or_default(),
                        extra: r.get(4).ok(),
                    },
                ))
            })?
            .flatten()
        {
            if let Some(m) = modifiers.get_mut(&row.0) {
                m.args.insert(row.1.name.clone(), row.1);
            }
        }

        let mut requirements = HashMap::new();
        let mut distinct_reqs = HashSet::new();
        for row in conn
            .prepare("SELECT RequirementId, RequirementType, Inverse FROM Requirements")?
            .query_map([], |r| {
                Ok(RequirementDef {
                    req_id: r.get(0)?,
                    req_type: r.get(1)?,
                    inverse: r.get::<_, i32>(2).unwrap_or(0) != 0,
                    args: HashMap::new(),
                })
            })?
            .flatten()
        {
            distinct_reqs.insert(row.req_type.clone());
            requirements.insert(row.req_id.clone(), row);
        }
        for row in conn
            .prepare("SELECT RequirementId, Name, Value FROM RequirementArguments")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2).unwrap_or_default())))?
            .flatten()
        {
            if let Some(req) = requirements.get_mut(&row.0) {
                req.args.insert(row.1, row.2);
            }
        }

        let mut requirement_sets = HashMap::new();
        for row in conn
            .prepare("SELECT RequirementSetId, RequirementSetType FROM RequirementSets")?
            .query_map([], |r| {
                Ok(RequirementSetDef {
                    set_id: r.get(0)?,
                    set_type: r.get(1)?,
                    requirement_ids: Vec::new(),
                })
            })?
            .flatten()
        {
            requirement_sets.insert(row.set_id.clone(), row);
        }
        for row in conn
            .prepare("SELECT RequirementSetId, RequirementId FROM RequirementSetRequirements")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .flatten()
        {
            if let Some(rs) = requirement_sets.get_mut(&row.0) {
                rs.requirement_ids.push(row.1);
            }
        }

        // MajorStartingUnits
        let mut starting_units = Vec::new();
        for row in conn
            .prepare("SELECT Unit, Era, Quantity, AiOnly, MinDifficulty, DifficultyDelta FROM MajorStartingUnits")?
            .query_map([], |r| {
                Ok(StartingUnitDef {
                    unit_type: r.get(0)?,
                    era: r.get(1)?,
                    quantity: r.get::<_, i32>(2).unwrap_or(1),
                    ai_only: r.get::<_, i32>(3).unwrap_or(0) != 0,
                    min_difficulty: r.get(4).ok(),
                    difficulty_delta: r.get::<_, f64>(5).unwrap_or(0.0),
                })
            })?
            .flatten()
        {
            starting_units.push(row);
        }

        let stats = DbStats {
            total_tables,
            technologies: technologies.len(),
            civics: civics.len(),
            boosts: boosts.len(),
            units: units.len(),
            districts: districts.len(),
            buildings: buildings.len(),
            improvements: improvements.len(),
            resources: resources.len(),
            policies: policies.len(),
            governments: governments.len(),
            civilizations: civilizations.len(),
            leaders: leaders.len(),
            governors: governors.len(),
            governor_promotions: governor_promotions.len(),
            great_people: great_people.len(),
            great_works: great_works.len(),
            beliefs: beliefs.len(),
            projects: projects.len(),
            resolutions: resolutions.len(),
            moments: moments.len(),
            commemorations: commemorations.len(),
            random_events: random_events.len(),
            city_states: city_states.len(),
            barbarian_tribes: barbarian_tribes.len(),
            resource_industries: resource_industries.len(),
            resource_corporations: resource_corporations.len(),
            modifiers: modifiers.len(),
            distinct_collection_types: distinct_cols.len(),
            distinct_effect_types: distinct_effs.len(),
            distinct_requirement_types: distinct_reqs.len(),
        };

        Ok(Self {
            source_path: path_ref.to_path_buf(),
            stats,
            global_params,
            difficulties,
            eras,
            era_names_ordered,
            game_speeds,
            terrains,
            features,
            resources,
            resource_consumption,
            improvements,
            technologies,
            civics,
            boosts,
            units,
            adjacencies,
            districts,
            buildings,
            policies,
            governments,
            civilizations,
            leaders,
            trait_modifiers,
            governors,
            governor_promotions,
            great_person_classes,
            great_people,
            great_works,
            beliefs,
            projects,
            moments,
            commemorations,
            resolutions,
            spy_ops,
            random_events,
            city_states,
            barbarian_tribes,
            resource_industries,
            resource_corporations,
            modifiers,
            requirements,
            requirement_sets,
            starting_units,
        })
    }

    pub fn global_f64(&self, key: &str, default: f64) -> f64 {
        self.global_params
            .get(key)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(default)
    }

    pub fn global_i32(&self, key: &str, default: i32) -> i32 {
        self.global_params
            .get(key)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(default)
    }

    pub fn difficulty_index(&self, diff: &str) -> i32 {
        self.difficulties
            .iter()
            .position(|d| d == diff)
            .map(|i| i as i32)
            .unwrap_or(3)
    }

    pub fn collect_traits(&self, civ_type: &str, leader_type: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Some(c) = self.civilizations.get(civ_type) {
            for t in &c.traits {
                if seen.insert(t.clone()) {
                    out.push(t.clone());
                }
            }
        }
        let mut cur_leader = Some(leader_type.to_string());
        let mut depth = 0;
        while let Some(lt) = cur_leader {
            depth += 1;
            if depth > 8 {
                break;
            }
            if let Some(l) = self.leaders.get(&lt) {
                for t in &l.traits {
                    if seen.insert(t.clone()) {
                        out.push(t.clone());
                    }
                }
                cur_leader = l.inherit_from.clone();
            } else {
                break;
            }
        }
        out
    }

    pub fn eval_arg_f64(arg: &ModifierArg, diff_index: i32) -> f64 {
        let base = arg.value.trim().parse::<f64>().unwrap_or(0.0);
        if arg.arg_type == "LinearScaleFromDefaultHandicap" {
            let extra = arg
                .extra
                .as_deref()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            base + ((diff_index - 3) as f64) * extra
        } else {
            base
        }
    }
}
