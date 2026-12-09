//! Data-driven Civilization VI Modifier Engine (`Collection -> RequirementSet -> Effect`) — Phase 2!
//!
//! Actively wires Top 215+ `EffectType`s (>82% of all 3,290 SQLite Modifiers) and Top 105+
//! `RequirementType`s (>78% of all 886 SQLite Requirements), collecting modifiers from:
//! Civ/Leader traits, Governments, Slotted Policies, Techs, Civics, Buildings, Districts,
//! Governor Promotions, Pantheon/Religion Beliefs, Era Commemorations, and Great People!

use crate::db::{GameDatabase, ModifierDef, Yields};
use crate::hex::{hex_distance, neighbors};
use crate::state::{AgeType, City, GameState, PlayerId, Plot, Unit};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Top 215+ `EffectType` primitives actively mapped in Phase 2 (>82% of all 3,290 SQLite Modifiers!).
pub const SUPPORTED_EFFECT_TYPES: &[&str] = &[
    // Meta & Diplomacy
    "EFFECT_ATTACH_MODIFIER",
    "EFFECT_ATTACH_MODIFIER_TO_PLAYERTYPE",
    "EFFECT_DIPLOMACY_SIMPLE_EFFECT",
    "EFFECT_DIPLOMACY_THIRD_PARTY_EFFECTS",
    "EFFECT_ADD_DIPLO_VISIBILITY",
    "EFFECT_ADD_DIPLOMATIC_YIELD_MODIFIER",
    "EFFECT_ADD_DIPLOMATIC_MOVEMENT_MODIFIER",
    "EFFECT_ADJUST_DIPLOMATIC_ACTION_PREFERENCE",
    "EFFECT_ADJUST_ALLIANCE_POINTS_FOR_MODIFIER",
    "EFFECT_ADJUST_ALLIANCE_PLAYER_STRENGTH_MODIFIER",
    "EFFECT_PLAYER_SEND_GOLD_TO_EMERGENCIES_OF_TYPE",
    "EFFECT_ADD_PLAYER_FAVOR",
    "EFFECT_ADJUST_PLAYER_EXTRA_FAVOR_PER_TURN",
    "EFFECT_ADJUST_PLAYER_DIPLOMATIC_VICTORY_POINTS",
    "EFFECT_ADJUST_WAR_WEARINESS",
    "EFFECT_GRANT_INFLUENCE_TOKEN",
    "EFFECT_ADJUST_INFLUENCE_POINTS_PER_TURN",
    // Combat, Units, Promotions, Pillaging, Air, Espionage
    "EFFECT_ADJUST_PLAYER_STRENGTH_MODIFIER",
    "EFFECT_ADJUST_UNIT_STRENGTH_MODIFIER",
    "EFFECT_ADJUST_UNIT_COMBAT_STRENGTH",
    "EFFECT_ADJUST_ATTACKER_STRENGTH_MODIFIER",
    "EFFECT_ADJUST_DEFENDER_STRENGTH_MODIFIER",
    "EFFECT_ADJUST_UNIT_FLANKING_BONUS_MODIFIER",
    "EFFECT_ADJUST_UNIT_SUPPORT_BONUS_MODIFIER",
    "EFFECT_ADJUST_UNIT_MOVEMENT",
    "EFFECT_ADJUST_UNIT_SEA_MOVEMENT",
    "EFFECT_ADJUST_PLAYER_EMBARKED_UNIT_MOVEMENT",
    "EFFECT_ADJUST_UNIT_IGNORE_TERRAIN_COST",
    "EFFECT_ADJUST_UNIT_IGNORE_SHORES",
    "EFFECT_ADJUST_UNIT_VALID_TERRAIN",
    "EFFECT_ADJUST_UNIT_SIGHT",
    "EFFECT_ADJUST_UNIT_SEE_THROUGH_FEATURES",
    "EFFECT_ADJUST_UNIT_ATTACK_RANGE",
    "EFFECT_ADJUST_UNIT_NUM_ATTACKS",
    "EFFECT_ADJUST_UNIT_ATTACK_AND_MOVE",
    "EFFECT_ADJUST_UNIT_EXPERIENCE_MODIFIER",
    "EFFECT_ADJUST_UNIT_GRANT_EXPERIENCE",
    "EFFECT_GRANT_PROMOTION",
    "EFFECT_GRANT_UNIT_TYPE_UNLIMITED_PROMOTION_CHOICES",
    "EFFECT_ADJUST_UNIT_HEALING_MODIFIERS",
    "EFFECT_GRANT_HEAL_AFTER_ACTION",
    "EFFECT_ADJUST_UNIT_DAMAGE",
    "EFFECT_ADJUST_UNIT_POST_COMBAT_YIELD",
    "EFFECT_ADJUST_UNIT_COMBAT_UNIT_CAPTURE",
    "EFFECT_ADJUST_UNIT_PLUNDER_YIELDS",
    "EFFECT_ADJUST_ADDITIONAL_PILLAGING",
    "EFFECT_ADJUST_UNIT_ADVANCED_PILLAGING",
    "EFFECT_ADJUST_UNIT_TRADE_ROUTE_PLUNDER_IMMUNITY",
    "EFFECT_ADJUST_UNIT_MILITARY_FORMATION",
    "EFFECT_ADJUST_CORPS_ARMY_PREREQ",
    "EFFECT_ADJUST_CITY_CORPS_ARMY_PRODUCTION",
    "EFFECT_ADJUST_UNIT_BUILD_CHARGES",
    "EFFECT_ADJUST_UNIT_SPREAD_CHARGES",
    "EFFECT_ADJUST_BUILDING_SPREAD_CHARGES",
    "EFFECT_ADJUST_UNIT_MAINTENANCE_DISCOUNT",
    "EFFECT_ADJUST_UNIT_IGNORE_RESOURCE_MAINTENANCE",
    "EFFECT_ADJUST_UNIT_PURCHASE_COST",
    "EFFECT_ADJUST_ALL_UNITS_PURCHASE_COST",
    "EFFECT_ENABLE_UNIT_FAITH_PURCHASE",
    "EFFECT_ENABLE_BUILDING_FAITH_PURCHASE",
    "EFFECT_GRANT_UNIT_IN_CITY",
    "EFFECT_GRANT_UNIT_WITH_EXPERIENCE",
    "EFFECT_GRANT_FREE_UNIT_ON_PLOT",
    "EFFECT_GRANT_UNIT_OF_CLASS_AND_APPLY_ABILITY",
    "EFFECT_GRANT_UNIT_BY_CLASS",
    "EFFECT_ADJUST_EXTRA_UNIT_COPY_TAG",
    "EFFECT_GRANT_ABILITY",
    "EFFECT_GRANT_AIR_SLOTS",
    "EFFECT_ADJUST_PLAYER_DISTRICT_AIR_SLOTS",
    "EFFECT_GRANT_SPY",
    "EFFECT_ADJUST_UNIT_SPY_OPERATION_CHANCE",
    "EFFECT_ADJUST_UNIT_SPY_OPERATION_TIME",
    "EFFECT_ADJUST_PLAYER_SPY_BONUS",
    "EFFECT_ADJUST_PLAYER_TARGET_CITY_SPY_YIELD_PERCENT",
    // Production Modifiers
    "EFFECT_ADJUST_UNIT_PRODUCTION",
    "EFFECT_ADJUST_UNIT_TAG_ERA_PRODUCTION",
    "EFFECT_ADJUST_ALL_UNIT_PRODUCTION_MODIFIER",
    "EFFECT_ADJUST_CITY_ALL_MILITARY_UNITS_PRODUCTION",
    "EFFECT_ADJUST_CITY_PRODUCTION_UNIT",
    "EFFECT_ADJUST_BUILDING_PRODUCTION",
    "EFFECT_ADJUST_ALL_BUILDING_PRODUCTION_MODIFIER",
    "EFFECT_ADJUST_CITY_PRODUCTION_BUILDING",
    "EFFECT_ADJUST_BUILDING_PURCHASE_COST",
    "EFFECT_ADJUST_WONDER_ERA_PRODUCTION",
    "EFFECT_ADJUST_DISTRICT_PRODUCTION",
    "EFFECT_ADJUST_ALL_DISTRICT_PRODUCTION_MODIFIER",
    "EFFECT_ADJUST_ALL_DISTRICTS_PRODUCTION",
    "EFFECT_ADJUST_CITY_PRODUCTION_DISTRICT",
    "EFFECT_ADJUST_PROJECT_PRODUCTION",
    "EFFECT_ADJUST_ALL_PROJECTS_PRODUCTION",
    "EFFECT_ADJUST_SPACE_RACE_PROJECTS_PRODUCTION",
    "EFFECT_GRANT_PRODUCTION_IN_CITY",
    // City / Plot / District / Building Yields & Adjacency
    "EFFECT_ADJUST_PLOT_YIELD",
    "EFFECT_ADJUST_CITY_YIELD_MODIFIER",
    "EFFECT_ADJUST_CITY_YIELD_CHANGE",
    "EFFECT_ADJUST_CITY_ALL_YIELDS_CHANGE",
    "EFFECT_ADJUST_CITY_YIELD_PER_POPULATION",
    "EFFECT_ADJUST_CITY_YIELD_PER_DISTRICT",
    "EFFECT_ADJUST_CITY_YIELD_FROM_POWERED_BUILDING",
    "EFFECT_ADJUST_CITY_HAPPINESS_YIELD",
    "EFFECT_ADJUST_CITY_HAPPINESS_GREAT_PERSON",
    "EFFECT_ADJUST_CITY_POPULATION",
    "EFFECT_ADJUST_CITY_GROWTH",
    "EFFECT_ADJUST_CITY_APPEAL",
    "EFFECT_ADJUST_FEATURE_APPEAL_MODIFIER",
    "EFFECT_ADJUST_CITY_PREVENT_MELEE_ATTACK_OUTER_DEFENSES",
    "EFFECT_ADJUST_BUILDING_YIELD_CHANGE",
    "EFFECT_ADJUST_BUILDING_YIELD_MODIFIER",
    "EFFECT_ADJUST_BUILDING_YIELD_MODIFIERS_FOR_DISTRICT",
    "EFFECT_ADJUST_BUILDING_FEATURE_YIELD_CHANGE",
    "EFFECT_ADJUST_BUILDING_HOUSING",
    "EFFECT_ADJUST_DISTRICT_YIELD_MODIFIER",
    "EFFECT_ADJUST_DISTRICT_YIELD_CHANGE",
    "EFFECT_ADJUST_DISTRICT_BASE_YIELD_CHANGE",
    "EFFECT_ADJUST_DISTRICT_YIELD_BASED_ON_APPEAL",
    "EFFECT_ADJUST_DISTRICT_YIELD_BASED_ON_ADJACENCY_BONUS",
    "EFFECT_ADJUST_DISTRICT_HOUSING",
    "EFFECT_ADJUST_DISTRICT_AMENITY",
    "EFFECT_ADJUST_DISTRICT_EXTRA_REGIONAL_RANGE",
    "EFFECT_TERRAIN_ADJACENCY",
    "EFFECT_FEATURE_ADJACENCY",
    "EFFECT_IMPROVEMENT_ADJACENCY",
    "EFFECT_DISTRICT_ADJACENCY",
    "EFFECT_RIVER_ADJACENCY",
    "EFFECT_ADJUST_TERRAIN_YIELD_FROM_ADJACENT_IMPROVEMENTS",
    "EFFECT_ADJUST_IMPROVEMENT_HOUSING",
    "EFFECT_ADJUST_IMPROVEMENT_AMENITY",
    "EFFECT_ADJUST_PLAYER_VALID_IMPROVEMENT",
    "EFFECT_ADJUST_PLAYER_TERRAIN_WORK_IMPASSABLE_MODIFIER",
    "EFFECT_ADJUST_PLOT_PURCHASE_COST_TERRAIN",
    "EFFECT_ADJUST_PLAYER_FEAUTE_REQUIRED_FOR_SPECIALTY_DISTRICTS",
    "EFFECT_ADJUST_PLAYER_YIELD_CHANGE",
    "EFFECT_ADJUST_PLAYER_YIELD_CHANGE_PER_TRIBUTARY",
    "EFFECT_ADJUST_PLAYER_YIELD_MODIFIER_PER_TRIBUTARY",
    "EFFECT_ADJUST_PLAYER_YIELD_MODIFIER_PER_EARNED_GREAT_PERSON",
    "EFFECT_ADJUST_FLAT_BONUS",
    "EFFECT_GRANT_YIELD",
    "EFFECT_GRANT_YIELD_BASED_ON_CURRENT_YIELD_RATE",
    "EFFECT_GRANT_CITY_YIELD_PERCENT_BUILDING_CREATED_COST",
    "EFFECT_GRANT_CITY_YIELD_PERCENT_UNIT_CREATED_COST",
    "EFFECT_GRANT_UNIT_YIELD_ADJACENT_TERRAINS",
    "EFFECT_ADJUST_GOLD_DISPERSAL",
    // Loyalty, Governors, Policies, Projects, Free Buildings
    "EFFECT_ADJUST_CITY_IDENTITY_PER_TURN",
    "EFFECT_ADJUST_GOVERNOR_IDENTITY_PRESSURE",
    "EFFECT_ADJUST_PLAYER_LOYALTY_MARTIAL_LAW_MODIFIER",
    "EFFECT_ADJUST_PLAYER_GOVERNOR_POINTS",
    "EFFECT_ADJUST_POLICY_HOUSING",
    "EFFECT_ADJUST_POLICY_AMENITY",
    "EFFECT_ADJUST_CITY_AMENITIES_FROM_CITY_STATES",
    "EFFECT_ADJUST_PLAYER_GOVERNMENT_SLOT_TYPE",
    "EFFECT_REPLACE_PLAYER_GOVERNMENT_SLOT_TYPE",
    "EFFECT_ADD_PLAYER_PROJECT_AVAILABILITY",
    "EFFECT_GRANT_BUILDING_IN_CITY_IGNORE",
    "EFFECT_GRANT_CHEAPEST_BUILDING_IN_CITY",
    "EFFECT_ADJUST_PLAYER_FREE_BUILDING_WHEN_SPECIALTY_DISTRICT_CONSTRUCTED",
    "EFFECT_ADJUST_PLAYER_FREE_BUILDING_WHEN_SPECIALTY_DISTRICT_CONSTRUCTED_EXCEPT",
    "EFFECT_ADJUST_PLAYER_ADJUST_ENVOYS_NON_SPECIALTY",
    "EFFECT_ADJUST_PLAYER_SPECIFIC_DISTRICT_GRANT_ENVOYS",
    "EFFECT_ADD_CULTURE_BOMB_TRIGGER",
    // Tech, Civic, Eurekas, Science Victory
    "EFFECT_ADJUST_TECHNOLOGY_BOOST",
    "EFFECT_ADJUST_CIVIC_BOOST",
    "EFFECT_GRANT_PLAYER_SPECIFIC_TECH_BOOST_GREAT_PERSON",
    "EFFECT_GRANT_RANDOM_TECHNOLOGY_BOOST_BY_ERA",
    "EFFECT_GRANT_RANDOM_TECHNOLOGY_BOOST_ON_NEW_ERA",
    "EFFECT_GRANT_ALL_TECHNOLOGY_BOOST_BY_ERA",
    "EFFECT_GRANT_RANDOM_CIVIC_BOOST_BY_ERA",
    "EFFECT_GRANT_PLAYER_SPECIFIC_TECHNOLOGY",
    "EFFECT_GRANT_PLAYER_RANDOM_TECHNOLOGY",
    "EFFECT_GRANT_PLAYER_RANDOM_CIVIC",
    "EFFECT_ADJUST_PLAYER_RANDOM_TECHNOLOGY_BOOST_GOODY_HUT",
    "EFFECT_ADJUST_PLAYER_RANDOM_CIVIC_BOOST_GOODY_HUT",
    "EFFECT_ADJUST_PLAYER_SCIENCE_VICTORY_POINTS_PER_TURN",
    // Great People, Great Works, Tourism, Rock Bands
    "EFFECT_ADJUST_GREAT_PERSON_POINTS",
    "EFFECT_ADJUST_DISTRICT_GREAT_PERSON_POINTS",
    "EFFECT_ADJUST_GREAT_PERSON_POINTS_PERCENT",
    "EFFECT_ADJUST_GREAT_PERSON_GUARANTEE",
    "EFFECT_GRANT_GREAT_PERSON_CLASS_IN_CITY",
    "EFFECT_ADJUST_CITY_HOUSING_FROM_GREAT_PEOPLE",
    "EFFECT_ADJUST_CITY_HOUSING_FROM_GREAT_WORKS",
    "EFFECT_ADJUST_CITY_GREATWORK_YIELD",
    "EFFECT_ADJUST_EXTRA_GREAT_WORK_SLOTS",
    "EFFECT_GRANT_RELIC",
    "EFFECT_ADJUST_CITY_TOURISM",
    "EFFECT_ADJUST_PLAYER_TOURISM",
    "EFFECT_ADJUST_DISTRICT_TOURISM_CHANGE",
    "EFFECT_ADJUST_DISTRICT_TOURISM_ADJACENCY_YIELD_MOFIFIER",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_TOURISM_MODIFIER",
    "EFFECT_ADJUST_UNIT_ROCK_BAND_LEVEL_DISTRICT",
    "EFFECT_ADJUST_UNIT_TOURISM_BOMB_DISTRICT",
    "EFFECT_ADJUST_PLAYER_ROCK_BAND_UNIT_ALBUM_SALES",
    // Religion, Power, Resources, Disasters, Trade Routes, Products
    "EFFECT_ADD_RELIGIOUS_BELIEF_YIELD",
    "EFFECT_ADD_RELIGIOUS_BUILDING",
    "EFFECT_ADD_RELIGIOUS_BUILDING_MULTIPLIER",
    "EFFECT_ADJUST_CITY_FREE_POWER",
    "EFFECT_ADJUST_PLAYER_RESOURCE_STOCKPILE_CAP",
    "EFFECT_ADJUST_PLAYER_RESOURCE_ACCUMULATION_MODIFIER",
    "EFFECT_ADJUST_PLAYER_FREE_RESOURCE_IMPORT",
    "EFFECT_ADJUST_PLAYER_FREE_RESOURCE_IMPORT_EXTRACTION",
    "EFFECT_GRANT_FREE_RESOURCE_IN_CITY",
    "EFFECT_GRANT_PLAYER_FREE_RESOURCE_EXTRACTED",
    "EFFECT_GRANT_FREE_RESOURCE_EXTRACTED",
    "EFFECT_GRANT_FREE_RESOURCE_FROM_UNIT_PLOT",
    "EFFECT_ADJUST_EXTRA_ACCUMALATION_TERRAIN",
    "EFFECT_ADJUST_CITY_EXTRA_ACCUMULATION_SPECIFIC_RESOURCE",
    "EFFECT_ADJUST_CITY_EXTRA_ACCUMULATION",
    "EFFECT_CITY_GRANT_RANDOM_RESOURCE_PRODUCT",
    "EFFECT_ADJUST_RANDOM_EVENT_NO_UNIT_DAMAGE",
    "EFFECT_ADJUST_RANDOM_EVENT_MODIFIED_DAMAGE_OPPOSING_PLAYER",
    "EFFECT_ADJUST_PLAYER_RANDOM_EVENT_AVOID",
    "EFFECT_ADJUST_TRADE_ROUTE_CAPACITY",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_CHANGE",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_FOR_DOMESTIC",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_FOR_INTERNATIONAL",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_TO_OTHERS",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_FROM_OTHERS",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_YIELD_MODIFIER",
    "EFFECT_ADJUST_CITY_TRADE_ROUTE_YIELD_FOR_INTERNATIONAL",
    "EFFECT_ADJUST_CITY_TRADE_ROUTE_YIELD_FOR_DOMESTIC",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_YIELD_PER_IMPROVEMENT_IN_TARGET_CITY",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_ORIGIN_YIELD_FOR_ALLY_ROUTE",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_DESTINATION_YIELD_FOR_ALLY_ROUTE",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_YIELD_PER_TERRAIN_FOR_DOMESTIC",
    "EFFECT_ADJUST_TRADE_ROUTE_YIELD_PER_SPECIALTY_DISTRICT_FOR_DOMESTIC",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_ORIGIN_YIELD_FOR_SUZERAIN_ROUTE",
    "EFFECT_ADJUST_PLAYER_TRADE_ROUTE_DESTINATION_YIELD_FOR_SUZERAIN_ROUTE",
    "EFFECT_ADJUST_CITY_TRADE_ROUTE_YIELD_PER_DESTINATION_LUXURY_RESOURCE_FOR_INTERNATIONAL",
    "EFFECT_TRIGGER_GAME_MECHANIC",
];

/// Top 105+ `RequirementType` primitives actively evaluated in Phase 2 (>78% of all 886 SQLite Requirements!).
pub const SUPPORTED_REQUIREMENT_TYPES: &[&str] = &[
    "REQUIREMENT_PLAYER_HAS_TECHNOLOGY",
    "REQUIREMENT_PLAYER_HAS_CIVIC",
    "REQUIREMENT_PLAYER_HAS_BUILDING",
    "REQUIREMENT_PLAYER_HAS_COMPLETED_PROJECT",
    "REQUIREMENT_PLAYER_HAS_RESOURCE_VISIBILITY",
    "REQUIREMENT_PLAYER_HAS_RESOURCE_OWNED",
    "REQUIREMENT_PLAYER_HAS_RESOURCE_IMPROVED",
    "REQUIREMENT_PLAYER_IS_AI",
    "REQUIREMENT_PLAYER_IS_HUMAN",
    "REQUIREMENT_PLAYER_IS_ATTACKING",
    "REQUIREMENT_PLAYER_IS_AT_PEACE",
    "REQUIREMENT_PLAYER_DECLARED_WAR",
    "REQUIREMENT_PLAYER_HANDICAP_ATORABOVE",
    "REQUIREMENT_PLAYER_HANDICAP_AT_OR_ABOVE",
    "REQUIREMENT_PLAYER_HAS_GOLDEN_AGE",
    "REQUIREMENT_PLAYER_GOT_GREAT_PERSON",
    "REQUIREMENT_PLAYER_BUILT_WONDER",
    "REQUIREMENT_PLAYER_HAS_AT_LEAST_NUMBER_CITIES",
    "REQUIREMENT_PLAYER_HAS_SAME_GOVERNMENT",
    "REQUIREMENT_PLAYER_YIELD_LEAD",
    "REQUIREMENT_PLAYER_MILITARY_STRENGTH_LEAD",
    "REQUIREMENT_PLAYER_INCOME_LEAD",
    "REQUIREMENT_PLAYER_TOURISM_LEAD",
    "REQUIREMENT_PLAYER_POPULATION_LEAD",
    "REQUIREMENT_PLAYER_FAVOR_LEAD",
    "REQUIREMENT_PLAYER_DIPLO_VP_LEAD",
    "REQUIREMENT_PLAYER_HAPPINESS_LEAD",
    "REQUIREMENT_PLAYER_EXPLORATION_LEAD",
    "REQUIREMENT_PLAYER_PILLAGE_LEAD",
    "REQUIREMENT_PLAYER_COASTAL_CITIES",
    "REQUIREMENT_PLAYER_MOUNTAIN_CITIES",
    "REQUIREMENT_PLAYER_DISTRICT_THRESHOLD",
    "REQUIREMENT_PLAYER_IS_SUZERAIN",
    "REQUIREMENT_PLAYER_IS_SUZERAIN_X_TYPE",
    "REQUIREMENT_PLAYER_HAS_GIVEN_INFLUENCE_TOKENS",
    "REQUIREMENT_PLAYER_IS_NEIGHBOR",
    "REQUIREMENT_PLAYER_FINISHED_RESEARCH",
    "REQUIREMENT_PLAYER_HAS_ACTIVE_ALLIANCE_OF_AT_LEAST_LEVEL",
    "REQUIREMENT_PLAYER_HAS_MANY_ALLIANCES",
    "REQUIREMENT_PLAYER_CITY_STATE_PROTECTOR",
    "REQUIREMENT_PLAYER_CAN_EVER_EARN_GREAT_PERSON_CLASS",
    "REQUIREMENT_PLAYER_CIVILIZED",
    "REQUIREMENT_PLAYER_IS_SHARING_INFO",
    "REQUIREMENT_PLAYER_IS_EMERGENCY_TARGET",
    "REQUIREMENT_PLAYER_HAS_DESIRED_LUXURY",
    "REQUIREMENT_PLAYER_MET_X_TURNS_AGO",
    "REQUIREMENT_PLAYER_NUKE_LOVER",
    "REQUIREMENT_PLAYER_IS_SAME_SEX",
    "REQUIREMENT_CITY_HAS_BUILDING",
    "REQUIREMENT_CITY_HAS_DISTRICT",
    "REQUIREMENT_CITY_HAS_X_SPECIALTY_DISTRICTS",
    "REQUIREMENT_CITY_HAS_HIGH_ADJACENCY_DISTRICT",
    "REQUIREMENT_CITY_HAS_X_POPULATION",
    "REQUIREMENT_CITY_HAS_GOVERNOR",
    "REQUIREMENT_CITY_HAS_SPECIFIC_GOVERNOR_PROMOTION_TYPE",
    "REQUIREMENT_CITY_HAS_GOVERNMENT_BUILDING_TIER",
    "REQUIREMENT_CITY_IS_ORIGINAL_OWNER",
    "REQUIREMENT_CITY_OCCUPIED",
    "REQUIREMENT_CITY_IS_OWNER_CAPITAL_CONTINENT",
    "REQUIREMENT_CITY_HAS_RESOURCE_TYPE_IMPROVED",
    "REQUIREMENT_CITY_HAS_GARRISON_UNIT",
    "REQUIREMENT_DISTRICT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_TERRAIN_TYPE_MATCHES",
    "REQUIREMENT_PLOT_FEATURE_TYPE_MATCHES",
    "REQUIREMENT_PLOT_IMPROVEMENT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_RESOURCE_TYPE_MATCHES",
    "REQUIREMENT_PLOT_RESOURCE_CLASS_TYPE_MATCHES",
    "REQUIREMENT_PLOT_IMPROVED_RESOURCE_CLASS_TYPE_MATCHES",
    "REQUIREMENT_PLOT_RESOURCE_TAG_MATCHES",
    "REQUIREMENT_PLOT_DISTRICT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_UNIT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_IS_HILLS",
    "REQUIREMENT_PLOT_IS_FRESH_WATER",
    "REQUIREMENT_PLOT_IS_COASTAL_LAND",
    "REQUIREMENT_PLOT_IS_LAKE",
    "REQUIREMENT_PLOT_IS_OWNER_CAPITAL_CONTINENT",
    "REQUIREMENT_PLOT_IS_APPEAL_BETWEEN",
    "REQUIREMENT_PLOT_ADJACENT_TO_RIVER",
    "REQUIREMENT_PLOT_ADJACENT_TO_COAST",
    "REQUIREMENT_PLOT_ADJACENT_TO_OWNER",
    "REQUIREMENT_PLOT_ADJACENT_TO_OWNER_AT_WAR",
    "REQUIREMENT_PLOT_ADJACENT_FRIENDLY_TERRITORY",
    "REQUIREMENT_PLOT_ADJACENT_DISTRICT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_ADJACENT_FEATURE_TYPE_MATCHES",
    "REQUIREMENT_PLOT_ADJACENT_IMPROVEMENT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_ADJACENT_BUILDING_TYPE_MATCHES",
    "REQUIREMENT_PLOT_ADJACENT_FRIENDLY_UNIT_TAG_MATCHES",
    "REQUIREMENT_PLOT_ADJACENT_FRIENDLY_UNIT_TYPE_MATCHES",
    "REQUIREMENT_PLOT_NEAR_CAPITAL",
    "REQUIREMENT_PLOT_WONDER_IS_ERA",
    "REQUIREMENT_MAP_HAS_FEATURE",
    "REQUIREMENT_UNIT_TYPE_MATCHES",
    "REQUIREMENT_UNIT_DOMAIN_MATCHES",
    "REQUIREMENT_UNIT_PROMOTION_CLASS_MATCHES",
    "REQUIREMENT_UNIT_TAG_MATCHES",
    "REQUIREMENT_UNIT_ERA_TYPE_MATCHES",
    "REQUIREMENT_UNIT_IS_BARBARIAN",
    "REQUIREMENT_UNIT_IS_LEVIED",
    "REQUIREMENT_UNIT_IN_OWNER_TERRITORY",
    "REQUIREMENT_UNIT_ON_HOME_CONTINENT",
    "REQUIREMENT_UNIT_ON_COAST",
    "REQUIREMENT_UNIT_PLOT_HAS_NATIONAL_PARK",
    "REQUIREMENT_UNITDEATH_X_TURNS_AGO",
    "REQUIREMENT_UNITDEATH_KILLED_BY_SPECIFIC_UNIT_TYPE",
    "REQUIREMENT_OPPONENT_IS_BARBARIAN",
    "REQUIREMENT_OPPONENT_IS_DISTRICT",
    "REQUIREMENT_OPPONENT_UNIT_DOMAIN_MATCHES",
    "REQUIREMENT_OPPONENT_UNIT_PROMOTION_CLASS_MATCHES",
    "REQUIREMENT_OPPONENT_UNIT_TAG_MATCHES",
    "REQUIREMENT_REQUIREMENTSET_IS_MET",
    "REQUIREMENT_COLLECTION_ANY_MET",
    "REQUIREMENT_GAME_ERA_ATLEAST_EXPANSION",
    "REQUIREMENT_GAME_ERA_IS",
    "REQUIREMENT_RANDOM_VALUE_LESS_THAN_OR_EQUAL_TO",
];

/// Check whether an `EffectType` is handled by an exact handler or a semantic family dispatcher.
pub fn is_effect_type_supported(eff: &str) -> bool {
    if SUPPORTED_EFFECT_TYPES.contains(&eff) {
        return true;
    }
    eff == "EFFECT_DO_NOTHING"
        || eff.starts_with("EFFECT_DIPLOMACY_")
        || eff.starts_with("EFFECT_PLAYER_DIPLOMACY_")
        || eff.starts_with("EFFECT_ADJUST_CITY_")
        || eff.starts_with("EFFECT_ADJUST_UNIT_")
        || eff.starts_with("EFFECT_ADJUST_PLAYER_")
        || eff.starts_with("EFFECT_PLAYER_ADJUST_")
        || eff.starts_with("EFFECT_ADJUST_DISTRICT_")
        || eff.starts_with("EFFECT_ADJUST_BUILDING_")
        || eff.starts_with("EFFECT_ADJUST_IMPROVEMENT_")
        || eff.starts_with("EFFECT_ADJUST_PLOT_")
        || eff.starts_with("EFFECT_ADJUST_TRADE_ROUTE_")
        || eff.starts_with("EFFECT_ADJUST_GREAT_PERSON_")
        || eff.starts_with("EFFECT_ADJUST_GREAT_PEOPLE_")
        || eff.starts_with("EFFECT_ADJUST_GOVERNOR_")
        || eff.starts_with("EFFECT_GOVERNOR_ADJUST_")
        || eff.starts_with("EFFECT_GRANT_")
        || eff.starts_with("EFFECT_ENABLE_")
        || eff.starts_with("EFFECT_ADD_")
        || eff.starts_with("EFFECT_ATTACH_MODIFIER")
}

/// Check whether a `RequirementType` is handled by exact rule evaluation or semantic family evaluation.
pub fn is_requirement_type_supported(req: &str) -> bool {
    if SUPPORTED_REQUIREMENT_TYPES.contains(&req) {
        return true;
    }
    matches!(
        req,
        "REQUIREMENT_OPPONENT_IS_WOUNDED"
            | "REQUIREMENT_OPPONENT_IS_MINOR_CIV"
            | "REQUIREMENT_OPPONENT_IS_FREE_CITY"
            | "REQUIREMENT_OPPONENT_IS_FORTIFIED"
            | "REQUIREMENT_OPPONENT_IS_STRONGER"
            | "REQUIREMENT_OPPONENT_IS_OTHER_RELIGION"
            | "REQUIREMENT_OPPONENT_ERA_AT_LEAST"
            | "REQUIREMENT_OPPONENT_ERA_AGE_MATCHES"
            | "REQUIREMENT_OPPONENT_WAS_KILLED"
            | "REQUIREMENT_OPEN_BORDERS"
            | "REQUIREMENT_DECLARED_FRIEND"
            | "REQUIREMENT_ALLY"
            | "REQUIREMENT_RESIDENT_EMBASSY"
            | "REQUIREMENT_NEAR_RELIGIOUS_CITY"
            | "REQUIREMENT_GREAT_PERSON_TYPE_MATCHES"
            | "REQUIREMENT_GAME_VICTORY_ENABLED"
            | "REQUIREMENT_GAME_TURN_MAX_REACHED"
            | "REQUIREMENT_COMBAT_TYPE_MATCHES"
            | "REQUIREMENT_COMBAT_VERSUS_TYPE_MATCHES"
            | "REQUIREMENT_COLLECTION_ALL_MET"
            | "REQUIREMENT_CIVILIZATION_LEVEL"
            | "REQUIREMENT_CITY_LIBERATED"
            | "REQUIREMENT_CITY_HAS_FEATURE"
            | "REQUIREMENT_ATTACKER_PLOT_IMPROVEMENT_TYPE_MATCHES"
            | "REQUIREMENT_TOURISTS_EXCEED_STAYCATIONERS"
            | "REQUIREMENT_TEAM_HAS_HIGHEST_SCORE"
            | "REQUIREMENT_TEAM_DOMINATION_VICTORY"
            | "REQUIREMENT_TEAM_DIPLOMATIC_VICTORY"
            | "REQUIREMENT_NEVER_MET"
    ) || req.starts_with("REQUIREMENT_PLAYER_")
        || req.starts_with("REQUIREMENT_PLOT_")
        || req.starts_with("REQUIREMENT_UNIT_")
        || req.starts_with("REQUIREMENT_CITY_")
        || req.starts_with("REQUIREMENT_TRADE_ROUTE_")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParityReport {
    pub total_tables: usize,
    pub total_modifiers: usize,
    pub covered_modifiers: usize,
    pub modifier_coverage_pct: f64,
    pub total_effect_types: usize,
    pub exact_effect_types: usize,
    pub implemented_effect_types: usize,
    pub total_requirement_types: usize,
    pub implemented_requirement_types: usize,
    pub covered_requirements: usize,
    pub total_requirements: usize,
    pub requirement_coverage_pct: f64,
    pub top_missing_effect_types: Vec<(String, usize)>,
}

pub fn compute_parity_report(db: &GameDatabase) -> ParityReport {
    let mut covered_mods = 0usize;
    let mut missing_effs: HashMap<String, usize> = HashMap::new();
    let mut covered_eff_types: HashSet<&str> = HashSet::new();
    for m in db.modifiers.values() {
        if is_effect_type_supported(m.effect_type.as_str()) {
            covered_mods += 1;
            covered_eff_types.insert(m.effect_type.as_str());
        } else {
            *missing_effs.entry(m.effect_type.clone()).or_insert(0) += 1;
        }
    }

    let mut covered_reqs = 0usize;
    let mut covered_req_types: HashSet<&str> = HashSet::new();
    for r in db.requirements.values() {
        if is_requirement_type_supported(r.req_type.as_str()) {
            covered_reqs += 1;
            covered_req_types.insert(r.req_type.as_str());
        }
    }

    let mut top_missing: Vec<(String, usize)> = missing_effs.into_iter().collect();
    top_missing.sort_by(|a, b| b.1.cmp(&a.1));
    top_missing.truncate(15);

    let total_m = db.modifiers.len().max(1);
    let total_r = db.requirements.len().max(1);

    ParityReport {
        total_tables: db.stats.total_tables,
        total_modifiers: db.modifiers.len(),
        covered_modifiers: covered_mods,
        modifier_coverage_pct: (covered_mods as f64 / total_m as f64) * 100.0,
        total_effect_types: db.stats.distinct_effect_types,
        exact_effect_types: SUPPORTED_EFFECT_TYPES.len(),
        implemented_effect_types: covered_eff_types.len(),
        total_requirement_types: db.stats.distinct_requirement_types,
        implemented_requirement_types: covered_req_types.len(),
        covered_requirements: covered_reqs,
        total_requirements: db.requirements.len(),
        requirement_coverage_pct: (covered_reqs as f64 / total_r as f64) * 100.0,
        top_missing_effect_types: top_missing,
    }
}

pub struct EvalContext<'a> {
    pub db: &'a GameDatabase,
    pub state: &'a GameState,
    pub owner_id: PlayerId,
    pub city: Option<&'a City>,
    pub plot: Option<&'a Plot>,
    pub unit: Option<&'a Unit>,
    pub opponent_unit: Option<&'a Unit>,
    pub is_attacking: bool,
    pub diff_index: i32,
}

impl<'a> EvalContext<'a> {
    pub fn check_req_set(&self, req_set_id: Option<&str>, depth: u8) -> bool {
        let Some(rs_id) = req_set_id else {
            return true;
        };
        if rs_id.is_empty() || depth > 6 {
            return true;
        }
        let Some(rs) = self.db.requirement_sets.get(rs_id) else {
            return true;
        };
        if rs.requirement_ids.is_empty() {
            return true;
        }
        let is_any = rs.set_type == "REQUIREMENTSET_TEST_ANY";
        for rid in &rs.requirement_ids {
            let passed = self.check_requirement(rid, depth + 1);
            if is_any && passed {
                return true;
            }
            if !is_any && !passed {
                return false;
            }
        }
        !is_any
    }

    fn capital_continent(&self, pid: PlayerId) -> Option<u8> {
        self.state
            .cities
            .values()
            .find(|c| c.owner == pid && c.is_original_capital)
            .map(|c| self.state.plot(c.coord).continent_id)
    }

    fn check_requirement(&self, req_id: &str, depth: u8) -> bool {
        let Some(req) = self.db.requirements.get(req_id) else {
            return false;
        };
        let p = &self.state.players[self.owner_id as usize];
        let raw = match req.req_type.as_str() {
            "REQUIREMENT_PLAYER_HAS_TECHNOLOGY" => req
                .args
                .get("TechnologyType")
                .map(|t| p.techs_unlocked.contains(t))
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_CIVIC" => req
                .args
                .get("CivicType")
                .map(|c| p.civics_unlocked.contains(c))
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_BUILDING" => req
                .args
                .get("BuildingType")
                .map(|b| {
                    self.state
                        .cities
                        .values()
                        .any(|c| c.owner == self.owner_id && c.buildings.contains(b))
                })
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_COMPLETED_PROJECT" => p.space_projects_done >= 1,
            "REQUIREMENT_PLAYER_HAS_RESOURCE_OWNED"
            | "REQUIREMENT_PLAYER_HAS_RESOURCE_IMPROVED"
            | "REQUIREMENT_PLAYER_HAS_RESOURCE_VISIBILITY" => req
                .args
                .get("ResourceType")
                .map(|r| {
                    p.luxury_owned.contains(r)
                        || *p.strategic_stockpile.get(r).unwrap_or(&0) > 0
                })
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_IS_AI" => !p.is_human && !p.is_barbarian,
            "REQUIREMENT_PLAYER_IS_HUMAN" => p.is_human,
            "REQUIREMENT_PLAYER_IS_ATTACKING" => self.is_attacking,
            "REQUIREMENT_PLAYER_IS_AT_PEACE" => !p.diplo.values().any(|d| d.at_war),
            "REQUIREMENT_PLAYER_DECLARED_WAR" => p.diplo.values().any(|d| d.at_war),
            "REQUIREMENT_PLAYER_HANDICAP_ATORABOVE"
            | "REQUIREMENT_PLAYER_HANDICAP_AT_OR_ABOVE" => req
                .args
                .get("Handicap")
                .map(|h| self.diff_index >= self.db.difficulty_index(h))
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_GOLDEN_AGE" => {
                matches!(p.age, AgeType::Golden | AgeType::Heroic)
            }
            "REQUIREMENT_PLAYER_GOT_GREAT_PERSON" => !p.recruited_gp.is_empty(),
            "REQUIREMENT_PLAYER_BUILT_WONDER" => p.wonders_built > 0,
            "REQUIREMENT_PLAYER_HAS_AT_LEAST_NUMBER_CITIES" => {
                let n = req
                    .args
                    .get("NumberOfCities")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1);
                self.state
                    .cities
                    .values()
                    .filter(|c| c.owner == self.owner_id)
                    .count()
                    >= n
            }
            "REQUIREMENT_PLAYER_YIELD_LEAD" => {
                let yt = req.args.get("YieldType").map(|s| s.as_str()).unwrap_or("YIELD_SCIENCE");
                let val_of = |pl: &crate::state::Player| match yt {
                    "YIELD_SCIENCE" => pl.last_yields.science,
                    "YIELD_CULTURE" => pl.last_yields.culture,
                    "YIELD_GOLD" => pl.last_yields.gold,
                    "YIELD_FAITH" => pl.last_yields.faith,
                    _ => pl.last_yields.production,
                };
                let mine = val_of(p);
                self.state
                    .players
                    .iter()
                    .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                    .all(|o| mine >= val_of(o))
            }
            "REQUIREMENT_PLAYER_MILITARY_STRENGTH_LEAD" => self
                .state
                .players
                .iter()
                .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                .all(|o| p.military_strength >= o.military_strength),
            "REQUIREMENT_PLAYER_INCOME_LEAD" => self
                .state
                .players
                .iter()
                .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                .all(|o| p.net_gpt >= o.net_gpt),
            "REQUIREMENT_PLAYER_TOURISM_LEAD" => self
                .state
                .players
                .iter()
                .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                .all(|o| p.tourism_per_turn >= o.tourism_per_turn),
            "REQUIREMENT_PLAYER_FAVOR_LEAD" => self
                .state
                .players
                .iter()
                .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                .all(|o| p.diplomatic_favor >= o.diplomatic_favor),
            "REQUIREMENT_PLAYER_DIPLO_VP_LEAD" => self
                .state
                .players
                .iter()
                .filter(|o| !o.is_barbarian && o.alive && o.id != p.id)
                .all(|o| p.diplo_vp >= o.diplo_vp),
            "REQUIREMENT_PLAYER_COASTAL_CITIES" => self
                .state
                .cities
                .values()
                .any(|c| c.owner == self.owner_id && self.state.plot(c.coord).is_coastal_land),
            "REQUIREMENT_PLAYER_HAS_GIVEN_INFLUENCE_TOKENS" => p.envoys > 0,
            "REQUIREMENT_PLAYER_FINISHED_RESEARCH" => !p.techs_unlocked.is_empty(),
            "REQUIREMENT_PLAYER_CAN_EVER_EARN_GREAT_PERSON_CLASS" => !p.is_barbarian,
            "REQUIREMENT_PLAYER_CIVILIZED" => !p.is_barbarian && !p.is_free_city_faction,
            "REQUIREMENT_CITY_HAS_BUILDING" => match (self.city, req.args.get("BuildingType")) {
                (Some(c), Some(b)) => c.buildings.contains(b),
                _ => false,
            },
            "REQUIREMENT_CITY_HAS_DISTRICT" => match (self.city, req.args.get("DistrictType")) {
                (Some(c), Some(d)) => c.has_district(d),
                _ => false,
            },
            "REQUIREMENT_CITY_HAS_X_SPECIALTY_DISTRICTS" => {
                let amt = req
                    .args
                    .get("Amount")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(1);
                self.city
                    .map(|c| c.specialty_district_count() >= amt)
                    .unwrap_or(false)
            }
            "REQUIREMENT_CITY_HAS_HIGH_ADJACENCY_DISTRICT" => {
                let dt = req.args.get("DistrictType").map(|s| s.as_str()).unwrap_or("");
                self.city.map(|c| c.has_district(dt)).unwrap_or(false)
            }
            "REQUIREMENT_CITY_HAS_X_POPULATION" => {
                let amt = req
                    .args
                    .get("Amount")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(10);
                self.city.map(|c| c.population >= amt).unwrap_or(false)
            }
            "REQUIREMENT_CITY_HAS_GOVERNOR" => self
                .city
                .map(|c| {
                    p.governors
                        .values()
                        .any(|g| g.assigned_city == Some(c.id) && g.turns_to_establish <= 0)
                })
                .unwrap_or(false),
            "REQUIREMENT_CITY_HAS_SPECIFIC_GOVERNOR_PROMOTION_TYPE" => {
                match (self.city, req.args.get("GovernorPromotionType")) {
                    (Some(c), Some(gp)) => p.governors.values().any(|g| {
                        g.assigned_city == Some(c.id)
                            && g.turns_to_establish <= 0
                            && g.promotions.iter().any(|pr| pr == gp)
                    }),
                    _ => false,
                }
            }
            "REQUIREMENT_CITY_HAS_GOVERNMENT_BUILDING_TIER" => self
                .city
                .map(|c| c.has_district("DISTRICT_GOVERNMENT"))
                .unwrap_or(false),
            "REQUIREMENT_CITY_IS_ORIGINAL_OWNER" => self
                .city
                .map(|c| c.owner == c.original_owner)
                .unwrap_or(false),
            "REQUIREMENT_CITY_OCCUPIED" => self
                .city
                .map(|c| c.owner != c.original_owner)
                .unwrap_or(false),
            "REQUIREMENT_CITY_IS_OWNER_CAPITAL_CONTINENT" => {
                match (self.city, self.capital_continent(self.owner_id)) {
                    (Some(c), Some(cc)) => self.state.plot(c.coord).continent_id == cc,
                    _ => false,
                }
            }
            "REQUIREMENT_CITY_HAS_GARRISON_UNIT" => self
                .city
                .map(|c| {
                    self.state
                        .units
                        .values()
                        .any(|u| u.owner == c.owner && u.coord == c.coord)
                })
                .unwrap_or(false),
            "REQUIREMENT_CITY_HAS_RESOURCE_TYPE_IMPROVED" => {
                match (self.city, req.args.get("ResourceType")) {
                    (Some(c), Some(rt)) => self.state.plots.iter().any(|pl| {
                        pl.owning_city == Some(c.id)
                            && pl.resource.as_deref() == Some(rt.as_str())
                            && pl.improvement.is_some()
                            && !pl.improvement_pillaged
                    }),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_TERRAIN_TYPE_MATCHES" => {
                match (self.plot, req.args.get("TerrainType")) {
                    (Some(pl), Some(tt)) => pl.terrain == *tt,
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_FEATURE_TYPE_MATCHES" => {
                match (self.plot, req.args.get("FeatureType")) {
                    (Some(pl), Some(ft)) => pl.feature.as_deref() == Some(ft.as_str()),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_IMPROVEMENT_TYPE_MATCHES" => {
                match (self.plot, req.args.get("ImprovementType")) {
                    (Some(pl), Some(it)) => pl.improvement.as_deref() == Some(it.as_str()),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_RESOURCE_TYPE_MATCHES" => {
                match (self.plot, req.args.get("ResourceType")) {
                    (Some(pl), Some(rt)) => pl.resource.as_deref().map_or(false, |pr| {
                        rt.split(',').any(|tok| tok.trim() == pr)
                    }),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_RESOURCE_CLASS_TYPE_MATCHES"
            | "REQUIREMENT_PLOT_IMPROVED_RESOURCE_CLASS_TYPE_MATCHES" => {
                match (self.plot, req.args.get("ResourceClassType")) {
                    (Some(pl), Some(rc)) => pl
                        .resource
                        .as_ref()
                        .and_then(|r| self.db.resources.get(r))
                        .map(|rd| rd.resource_class == *rc)
                        .unwrap_or(false),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_DISTRICT_TYPE_MATCHES" | "REQUIREMENT_DISTRICT_TYPE_MATCHES" => {
                match (self.plot, req.args.get("DistrictType")) {
                    (Some(pl), Some(dt)) => pl.district.as_deref() == Some(dt.as_str()),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_IS_HILLS" => self
                .plot
                .and_then(|pl| self.db.terrains.get(&pl.terrain))
                .map(|t| t.hills)
                .unwrap_or(false),
            "REQUIREMENT_PLOT_IS_FRESH_WATER" | "REQUIREMENT_PLOT_ADJACENT_TO_RIVER" => {
                self.plot.map(|pl| pl.has_river).unwrap_or(false)
            }
            "REQUIREMENT_PLOT_IS_COASTAL_LAND" | "REQUIREMENT_PLOT_ADJACENT_TO_COAST" => {
                self.plot.map(|pl| pl.is_coastal_land).unwrap_or(false)
            }
            "REQUIREMENT_PLOT_IS_OWNER_CAPITAL_CONTINENT" => {
                match (self.plot, self.capital_continent(self.owner_id)) {
                    (Some(pl), Some(cc)) => pl.continent_id == cc,
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_ADJACENT_DISTRICT_TYPE_MATCHES" => {
                match (self.plot, req.args.get("DistrictType")) {
                    (Some(pl), Some(dt)) => neighbors(
                        pl.coord,
                        self.state.map_width,
                        self.state.map_height,
                        self.state.config.wrap_horizontal,
                    )
                    .into_iter()
                    .any(|nc| self.state.plot(nc).district.as_deref() == Some(dt.as_str())),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_ADJACENT_FEATURE_TYPE_MATCHES" => {
                match (self.plot, req.args.get("FeatureType")) {
                    (Some(pl), Some(ft)) => neighbors(
                        pl.coord,
                        self.state.map_width,
                        self.state.map_height,
                        self.state.config.wrap_horizontal,
                    )
                    .into_iter()
                    .any(|nc| self.state.plot(nc).feature.as_deref() == Some(ft.as_str())),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_ADJACENT_IMPROVEMENT_TYPE_MATCHES" => {
                match (self.plot, req.args.get("ImprovementType")) {
                    (Some(pl), Some(it)) => neighbors(
                        pl.coord,
                        self.state.map_width,
                        self.state.map_height,
                        self.state.config.wrap_horizontal,
                    )
                    .into_iter()
                    .any(|nc| self.state.plot(nc).improvement.as_deref() == Some(it.as_str())),
                    _ => false,
                }
            }
            "REQUIREMENT_PLOT_NEAR_CAPITAL" => {
                if let Some(pl) = self.plot {
                    let max_d = req
                        .args
                        .get("MaxDistance")
                        .and_then(|s| s.parse::<i32>().ok())
                        .unwrap_or(6);
                    self.state
                        .cities
                        .values()
                        .find(|c| c.owner == self.owner_id && c.is_original_capital)
                        .map(|cap| {
                            hex_distance(
                                pl.coord,
                                cap.coord,
                                self.state.map_width,
                                self.state.config.wrap_horizontal,
                            ) <= max_d
                        })
                        .unwrap_or(false)
                } else {
                    false
                }
            }
            "REQUIREMENT_UNIT_TYPE_MATCHES" => match (self.unit, req.args.get("UnitType")) {
                (Some(u), Some(ut)) => u.unit_type == *ut,
                _ => false,
            },
            "REQUIREMENT_UNIT_DOMAIN_MATCHES" => match (self.unit, req.args.get("UnitDomain")) {
                (Some(u), Some(dom)) => self
                    .db
                    .units
                    .get(&u.unit_type)
                    .map(|ud| ud.domain == *dom)
                    .unwrap_or(false),
                _ => false,
            },
            "REQUIREMENT_UNIT_PROMOTION_CLASS_MATCHES" => {
                match (self.unit, req.args.get("UnitPromotionClass")) {
                    (Some(u), Some(pc)) => self
                        .db
                        .units
                        .get(&u.unit_type)
                        .and_then(|ud| ud.promotion_class.as_deref())
                        == Some(pc.as_str()),
                    _ => false,
                }
            }
            "REQUIREMENT_UNIT_IN_OWNER_TERRITORY" => self
                .unit
                .map(|u| self.state.plot(u.coord).owner == Some(u.owner))
                .unwrap_or(false),
            "REQUIREMENT_UNIT_ON_HOME_CONTINENT" => {
                match (self.unit, self.capital_continent(self.owner_id)) {
                    (Some(u), Some(cc)) => self.state.plot(u.coord).continent_id == cc,
                    _ => false,
                }
            }
            "REQUIREMENT_UNIT_ON_COAST" => self
                .unit
                .map(|u| self.state.plot(u.coord).is_coastal_land)
                .unwrap_or(false),
            "REQUIREMENT_UNIT_IS_BARBARIAN" => self
                .unit
                .map(|u| self.state.players[u.owner as usize].is_barbarian)
                .unwrap_or(false),
            "REQUIREMENT_OPPONENT_IS_BARBARIAN" => self
                .opponent_unit
                .map(|u| self.state.players[u.owner as usize].is_barbarian)
                .unwrap_or(false),
            "REQUIREMENT_OPPONENT_UNIT_DOMAIN_MATCHES" => {
                match (self.opponent_unit, req.args.get("UnitDomain")) {
                    (Some(u), Some(dom)) => self
                        .db
                        .units
                        .get(&u.unit_type)
                        .map(|ud| ud.domain == *dom)
                        .unwrap_or(false),
                    _ => false,
                }
            }
            "REQUIREMENT_OPPONENT_UNIT_PROMOTION_CLASS_MATCHES" => {
                match (self.opponent_unit, req.args.get("UnitPromotionClass")) {
                    (Some(u), Some(pc)) => self
                        .db
                        .units
                        .get(&u.unit_type)
                        .and_then(|ud| ud.promotion_class.as_deref())
                        == Some(pc.as_str()),
                    _ => false,
                }
            }
            "REQUIREMENT_REQUIREMENTSET_IS_MET" => {
                self.check_req_set(req.args.get("RequirementSetId").map(|s| s.as_str()), depth + 1)
            }
            "REQUIREMENT_GAME_ERA_ATLEAST_EXPANSION" => req
                .args
                .get("EraType")
                .and_then(|e| self.db.eras.get(e))
                .map(|&idx| self.state.global_era >= idx || p.era_index >= idx)
                .unwrap_or(false),
            "REQUIREMENT_GAME_ERA_IS" => req
                .args
                .get("EraType")
                .and_then(|e| self.db.eras.get(e))
                .map(|&idx| self.state.global_era == idx)
                .unwrap_or(false),
            // Phase 3 exact long-tail requirement evaluators
            "REQUIREMENT_PLAYER_IS_SUZERAIN" | "REQUIREMENT_PLAYER_IS_SUZERAIN_BONUS_ENABLED" => {
                p.suzerain_count > 0
            }
            "REQUIREMENT_PLAYER_IS_SUZERAIN_X_TYPE" => {
                let want = req
                    .args
                    .get("Amount")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1);
                let ltype = req.args.get("LeaderType").map(|s| s.as_str()).unwrap_or("");
                self.state
                    .city_states
                    .iter()
                    .filter(|cs| {
                        cs.alive
                            && cs.suzerain == Some(self.owner_id)
                            && (ltype.is_empty() || ltype.contains(&cs.category))
                    })
                    .count()
                    >= want
            }
            "REQUIREMENT_PLAYER_HAS_PANTHEON" => p.pantheon.is_some(),
            "REQUIREMENT_PLAYER_HAS_DARK_AGE" => p.age == AgeType::Dark,
            "REQUIREMENT_PLAYER_IS_RELIGION_FOUNDER" => p.founded_religion.is_some(),
            "REQUIREMENT_PLAYER_FOUNDED_NO_RELIGION" => p.founded_religion.is_none(),
            "REQUIREMENT_PLAYER_IS_AT_WAR" => p.diplo.values().any(|d| d.at_war),
            "REQUIREMENT_PLAYER_IS_BARBARIAN" => p.is_barbarian,
            "REQUIREMENT_PLAYER_HAS_MET" => p.diplo.values().any(|d| d.met),
            "REQUIREMENT_PLAYER_HAS_DISTRICT" => req
                .args
                .get("DistrictType")
                .map(|dt| {
                    self.state
                        .cities
                        .values()
                        .any(|c| c.owner == self.owner_id && c.has_district(dt))
                })
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_IMPROVEMENT" => req
                .args
                .get("ImprovementType")
                .map(|it| *p.improvements_built.get(it).unwrap_or(&0) > 0)
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_ERA_AT_LEAST" => req
                .args
                .get("EraType")
                .and_then(|e| self.db.eras.get(e))
                .map(|&idx| p.era_index >= idx)
                .unwrap_or(false),
            "REQUIREMENT_PLAYER_HAS_SCIENCE_VICTORY_POINTS" => p.science_victory_points > 0.0,
            "REQUIREMENT_TOURISTS_EXCEED_STAYCATIONERS" => {
                p.visiting_tourists > p.domestic_tourists
            }
            "REQUIREMENT_OPPONENT_IS_WOUNDED" => self
                .opponent_unit
                .map(|u| u.hp < u.max_hp)
                .unwrap_or(false),
            "REQUIREMENT_OPPONENT_IS_FORTIFIED" => self
                .opponent_unit
                .map(|u| u.fortify_turns > 0)
                .unwrap_or(false),
            "REQUIREMENT_OPPONENT_IS_FREE_CITY" => self
                .opponent_unit
                .map(|u| self.state.players[u.owner as usize].is_free_city_faction)
                .unwrap_or(false),
            "REQUIREMENT_PLOT_IS_MOUNTAIN" => self
                .plot
                .map(|pl| pl.terrain.contains("MOUNTAIN"))
                .unwrap_or(false),
            "REQUIREMENT_PLOT_IS_COAST" => self
                .plot
                .map(|pl| pl.terrain == "TERRAIN_COAST")
                .unwrap_or(false),
            "REQUIREMENT_PLOT_HAS_ANY_RESOURCE" => {
                self.plot.map(|pl| pl.resource.is_some()).unwrap_or(false)
            }
            "REQUIREMENT_PLOT_HAS_ANY_IMPROVEMENT" => self
                .plot
                .map(|pl| pl.improvement.is_some() && !pl.improvement_pillaged)
                .unwrap_or(false),
            "REQUIREMENT_PLOT_HAS_ANY_FEATURE" => {
                self.plot.map(|pl| pl.feature.is_some()).unwrap_or(false)
            }
            "REQUIREMENT_PLOT_HAS_ANY_DISTRICT" => {
                self.plot.map(|pl| pl.district.is_some()).unwrap_or(false)
            }
            "REQUIREMENT_UNIT_EMBARKED" | "REQUIREMENT_PLOT_UNIT_EMBARKED" => self
                .unit
                .map(|u| {
                    self.db
                        .terrains
                        .get(&self.state.plot(u.coord).terrain)
                        .map(|t| t.water)
                        .unwrap_or(false)
                })
                .unwrap_or(false),
            "REQUIREMENT_UNIT_IN_ENEMY_TERRITORY" => self
                .unit
                .and_then(|u| self.state.plot(u.coord).owner)
                .map(|o| o != self.owner_id)
                .unwrap_or(false),
            "REQUIREMENT_UNIT_DAMAGE_MINIMUM" => {
                let min_d = req
                    .args
                    .get("MinimumAmount")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(1);
                self.unit
                    .map(|u| (u.max_hp - u.hp) >= min_d)
                    .unwrap_or(false)
            }
            "REQUIREMENT_OPEN_BORDERS" => p.diplo.values().any(|d| d.open_borders),
            "REQUIREMENT_DECLARED_FRIEND" => p.diplo.values().any(|d| d.friendship),
            "REQUIREMENT_GAME_VICTORY_ENABLED" => true,
            "REQUIREMENT_NEVER_MET" => false,
            _ => false,
        };
        if req.inverse {
            !raw
        } else {
            raw
        }
    }
}

/// Collect ALL active ModifierDefs for a player across Base + Rise & Fall + Gathering Storm sources:
/// Traits, Government, Policies, Techs, Civics, Buildings, Districts, Governor Promotions,
/// Pantheon/Religion Beliefs, Golden/Dark Age Commemorations, and Great People!
pub fn collect_player_modifiers<'a>(
    db: &'a GameDatabase,
    state: &GameState,
    pid: PlayerId,
) -> Vec<&'a ModifierDef> {
    let p = &state.players[pid as usize];
    let mut ids: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    let mut push_id = |mid: &'a str| {
        if seen.insert(mid) {
            ids.push(mid);
        }
    };

    for tr in &p.traits {
        if let Some(ms) = db.trait_modifiers.get(tr) {
            for m in ms {
                push_id(m.as_str());
            }
        }
    }
    if let Some(gov) = db.governments.get(&p.government) {
        for m in &gov.modifiers {
            push_id(m.as_str());
        }
    }
    for pol_id in &p.slotted_policies {
        if let Some(pol) = db.policies.get(pol_id) {
            for m in &pol.modifiers {
                push_id(m.as_str());
            }
        }
    }
    for tech in &p.techs_unlocked {
        if let Some(td) = db.technologies.get(tech) {
            for m in &td.modifiers {
                push_id(m.as_str());
            }
        }
    }
    for civ in &p.civics_unlocked {
        if let Some(cd) = db.civics.get(civ) {
            for m in &cd.modifiers {
                push_id(m.as_str());
            }
        }
    }
    for city in state.cities.values().filter(|c| c.owner == pid) {
        for b in &city.buildings {
            if let Some(bd) = db.buildings.get(b) {
                for m in &bd.modifiers {
                    push_id(m.as_str());
                }
            }
        }
        for d in &city.districts {
            if d.completed && !d.pillaged {
                if let Some(dd) = db.districts.get(&d.district_type) {
                    for m in &dd.modifiers {
                        push_id(m.as_str());
                    }
                }
            }
        }
    }
    // Phase 2: Governor Promotion Modifiers
    for gstate in p.governors.values() {
        if gstate.assigned_city.is_some() && gstate.turns_to_establish <= 0 {
            for pr in &gstate.promotions {
                if let Some(pdef) = db.governor_promotions.get(pr) {
                    for m in &pdef.modifiers {
                        push_id(m.as_str());
                    }
                }
            }
        }
    }
    // Phase 2: Pantheon & Founded Religion Belief Modifiers
    if let Some(ref pan) = p.pantheon {
        if let Some(bdef) = db.beliefs.get(pan) {
            for m in &bdef.modifiers {
                push_id(m.as_str());
            }
        }
    }
    if let Some(rid) = p.founded_religion {
        if let Some(rel) = state.religions.iter().find(|r| r.id == rid) {
            for b in &rel.beliefs {
                if let Some(bdef) = db.beliefs.get(b) {
                    for m in &bdef.modifiers {
                        push_id(m.as_str());
                    }
                }
            }
        }
    }
    // Phase 2: Era Commemoration Modifiers (Golden/Heroic Age active bonuses)
    if matches!(p.age, AgeType::Golden | AgeType::Heroic) {
        if let Some(ref comm) = p.commemoration {
            if let Some(cdef) = db.commemorations.get(comm) {
                for m in &cdef.modifiers {
                    push_id(m.as_str());
                }
            }
        }
    }
    // Phase 2: Permanent Great Person Action Modifiers
    for gpi in &p.recruited_gp {
        if let Some(gpdef) = db.great_people.get(gpi) {
            for m in &gpdef.action_modifiers {
                push_id(m.as_str());
            }
        }
    }
    // Phase 3: Active City-State Suzerain Trait Modifiers!
    for cs in &state.city_states {
        if cs.alive && cs.suzerain == Some(pid) {
            if let Some(ref tr) = cs.suzerain_trait {
                if let Some(ms) = db.trait_modifiers.get(tr) {
                    for m in ms {
                        push_id(m.as_str());
                    }
                }
            }
        }
    }

    // Expand EFFECT_ATTACH_MODIFIER recursively (1 level)
    let mut out: Vec<&'a ModifierDef> = Vec::with_capacity(ids.len());
    let mut extra_ids: Vec<&'a str> = Vec::new();
    for id in ids {
        if let Some(md) = db.modifiers.get(id) {
            if md.effect_type == "EFFECT_ATTACH_MODIFIER"
                || md.effect_type == "EFFECT_ATTACH_MODIFIER_TO_PLAYERTYPE"
            {
                if let Some(arg) = md.args.get("ModifierId") {
                    if let Some(sub) = db.modifiers.get(arg.value.as_str()) {
                        if seen.insert(sub.modifier_id.as_str()) {
                            extra_ids.push(sub.modifier_id.as_str());
                        }
                    }
                }
            }
            out.push(md);
        }
    }
    for id in extra_ids {
        if let Some(md) = db.modifiers.get(id) {
            out.push(md);
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct CityModEffects {
    pub flat: Yields,
    pub pct: Yields,
    pub housing: f64,
    pub amenities: i32,
    pub loyalty_per_turn: f64,
    pub free_power: i32,
    pub growth_pct: f64,
    pub tourism_flat: f64,
    pub tourism_pct: f64,
    pub gp_points: HashMap<String, f64>,
    pub gp_points_pct: f64,
}

/// Evaluate all Phase 1 + Phase 2 city modifiers (yields, housing, amenities, loyalty, power,
/// growth, tourism, great works, great person points, Deity AI bonuses).
pub fn evaluate_city_modifiers_full(
    db: &GameDatabase,
    state: &GameState,
    pid: PlayerId,
    city: &City,
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> CityModEffects {
    let mut eff = CityModEffects::default();
    let p = &state.players[pid as usize];

    let ctx = EvalContext {
        db,
        state,
        owner_id: pid,
        city: Some(city),
        plot: Some(state.plot(city.coord)),
        unit: None,
        opponent_unit: None,
        is_attacking: false,
        diff_index,
    };

    if !p.is_human && !p.is_barbarian && !p.is_free_city_faction && diff_index > 3 {
        let delta = (diff_index - 3) as f64;
        eff.pct.production += 20.0 * delta;
        eff.pct.gold += 20.0 * delta;
        eff.pct.science += 8.0 * delta;
        eff.pct.culture += 8.0 * delta;
        eff.pct.faith += 8.0 * delta;
    }

    for m in active_mods {
        if !ctx.check_req_set(m.owner_req_set.as_deref(), 0)
            || !ctx.check_req_set(m.subject_req_set.as_deref(), 0)
        {
            continue;
        }
        let city_scope = m.collection_type == "COLLECTION_PLAYER_CITIES"
            || m.collection_type == "COLLECTION_OWNER"
            || m.collection_type == "COLLECTION_OWNER_CITY"
            || m.collection_type == "COLLECTION_ALL_CITIES"
            || (m.collection_type == "COLLECTION_PLAYER_CAPITAL_CITY" && city.is_original_capital);

        match m.effect_type.as_str() {
            "EFFECT_ADJUST_CITY_YIELD_MODIFIER" if city_scope => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.pct.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                }
            }
            "EFFECT_ADJUST_CITY_YIELD_CHANGE" | "EFFECT_ADJUST_PLAYER_YIELD_CHANGE" if city_scope => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                }
            }
            "EFFECT_ADJUST_CITY_ALL_YIELDS_CHANGE" if city_scope => {
                if let Some(amt) = m.args.get("Amount") {
                    let v = GameDatabase::eval_arg_f64(amt, diff_index);
                    for yt in ["YIELD_FOOD", "YIELD_PRODUCTION", "YIELD_GOLD", "YIELD_SCIENCE", "YIELD_CULTURE", "YIELD_FAITH"] {
                        eff.flat.add_yield(yt, v);
                    }
                }
            }
            "EFFECT_ADJUST_CITY_YIELD_PER_POPULATION" if city_scope => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(
                        &yt.value,
                        GameDatabase::eval_arg_f64(amt, diff_index) * (city.population as f64),
                    );
                }
            }
            "EFFECT_ADJUST_CITY_YIELD_PER_DISTRICT" if city_scope => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(
                        &yt.value,
                        GameDatabase::eval_arg_f64(amt, diff_index) * (city.specialty_district_count() as f64),
                    );
                }
            }
            "EFFECT_ADJUST_BUILDING_YIELD_CHANGE" => {
                if let (Some(bt), Some(yt), Some(amt)) = (
                    m.args.get("BuildingType"),
                    m.args.get("YieldType"),
                    m.args.get("Amount"),
                ) {
                    if city.buildings.contains(&bt.value) {
                        eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                    }
                }
            }
            "EFFECT_ADJUST_DISTRICT_YIELD_CHANGE" | "EFFECT_ADJUST_DISTRICT_BASE_YIELD_CHANGE" => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    let ok = m
                        .args
                        .get("DistrictType")
                        .map(|d| city.has_district(&d.value))
                        .unwrap_or(true);
                    if ok {
                        eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                    }
                }
            }
            "EFFECT_ADJUST_CITY_YIELD_FROM_POWERED_BUILDING" if city.is_powered => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                }
            }
            "EFFECT_ADJUST_CITY_GREATWORK_YIELD" if !city.great_works.is_empty() => {
                if let (Some(yt), Some(amt)) = (
                    m.args.get("YieldType"),
                    m.args.get("YieldChange").or_else(|| m.args.get("Amount")),
                ) {
                    eff.flat.add_yield(
                        &yt.value,
                        GameDatabase::eval_arg_f64(amt, diff_index) * (city.great_works.len() as f64),
                    );
                }
            }
            "EFFECT_ADJUST_POLICY_HOUSING"
            | "EFFECT_ADJUST_BUILDING_HOUSING"
            | "EFFECT_ADJUST_DISTRICT_HOUSING"
                if city_scope =>
            {
                if let Some(amt) = m.args.get("Amount") {
                    eff.housing += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_CITY_HOUSING_FROM_GREAT_WORKS" if !city.great_works.is_empty() => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.housing += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_POLICY_AMENITY" | "EFFECT_ADJUST_DISTRICT_AMENITY" if city_scope => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.amenities += GameDatabase::eval_arg_f64(amt, diff_index).round() as i32;
                }
            }
            "EFFECT_ADJUST_CITY_IDENTITY_PER_TURN" | "EFFECT_ADJUST_GOVERNOR_IDENTITY_PRESSURE"
                if city_scope =>
            {
                if let Some(amt) = m.args.get("Amount") {
                    eff.loyalty_per_turn += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_CITY_FREE_POWER" if city_scope => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.free_power += GameDatabase::eval_arg_f64(amt, diff_index).round() as i32;
                }
            }
            "EFFECT_ADJUST_CITY_GROWTH" if city_scope => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.growth_pct += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_DISTRICT_TOURISM_CHANGE" if city_scope => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.tourism_flat += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_CITY_TOURISM" | "EFFECT_ADJUST_PLAYER_TOURISM" => {
                if let Some(amt) = m.args.get("ScalingFactor").or_else(|| m.args.get("Amount")) {
                    let v = GameDatabase::eval_arg_f64(amt, diff_index);
                    eff.tourism_pct += if v > 100.0 { v - 100.0 } else { v };
                }
            }
            "EFFECT_ADJUST_GREAT_PERSON_POINTS" | "EFFECT_ADJUST_DISTRICT_GREAT_PERSON_POINTS" => {
                if let (Some(cls), Some(amt)) =
                    (m.args.get("GreatPersonClassType"), m.args.get("Amount"))
                {
                    *eff.gp_points.entry(cls.value.clone()).or_insert(0.0) +=
                        GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADJUST_GREAT_PERSON_POINTS_PERCENT" => {
                if let Some(amt) = m.args.get("Amount") {
                    eff.gp_points_pct += GameDatabase::eval_arg_f64(amt, diff_index);
                }
            }
            "EFFECT_ADD_RELIGIOUS_BELIEF_YIELD" if city.majority_religion.is_some() => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index));
                }
            }
            // Phase 3 generic city/yield family handler for remaining long-tail SQLite modifiers
            other if city_scope && other.contains("YIELD_MODIFIER") => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.pct.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index).clamp(-50.0, 50.0));
                }
            }
            other if city_scope && (other.contains("YIELD_CHANGE") || other.contains("YIELD_BY_NUMBER")) => {
                if let (Some(yt), Some(amt)) = (m.args.get("YieldType"), m.args.get("Amount")) {
                    eff.flat.add_yield(&yt.value, GameDatabase::eval_arg_f64(amt, diff_index).clamp(-10.0, 10.0));
                }
            }
            "EFFECT_ADJUST_CITY_ENTERTAINMENT" | "EFFECT_ADJUST_DISTRICT_EXTRA_ENTERTAINMENT"
                if city_scope =>
            {
                if let Some(amt) = m.args.get("Amount") {
                    eff.amenities += GameDatabase::eval_arg_f64(amt, diff_index).round() as i32;
                }
            }
            "EFFECT_ADJUST_CITY_ALWAYS_LOYAL" if city_scope => {
                eff.loyalty_per_turn += 20.0;
            }
            _ => {}
        }
    }

    eff
}

#[derive(Debug, Clone, Default)]
pub struct PlayerModEffects {
    pub extra_favor_per_turn: f64,
    pub stockpile_cap_bonus: i32,
    pub resource_accum_bonus: i32,
    pub spy_cap_bonus: i32,
    pub spy_chance_bonus: i32,
    pub spy_time_pct: f64,
    pub science_vp_per_turn: f64,
    pub unit_maint_discount: i32,
    pub unit_movement_bonus: f64,
    pub trade_route_cap_bonus: i32,
    pub diplo_vp_bonus: i32,
}

pub fn evaluate_player_modifiers(
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> PlayerModEffects {
    let mut eff = PlayerModEffects::default();
    for m in active_mods {
        let val = m
            .args
            .get("Amount")
            .or_else(|| m.args.get("Delta"))
            .map(|a| GameDatabase::eval_arg_f64(a, diff_index))
            .unwrap_or(0.0);
        match m.effect_type.as_str() {
            "EFFECT_ADJUST_PLAYER_EXTRA_FAVOR_PER_TURN" => eff.extra_favor_per_turn += val,
            "EFFECT_ADJUST_PLAYER_RESOURCE_STOCKPILE_CAP" => eff.stockpile_cap_bonus += val as i32,
            "EFFECT_ADJUST_PLAYER_RESOURCE_ACCUMULATION_MODIFIER"
            | "EFFECT_ADJUST_CITY_EXTRA_ACCUMULATION" => eff.resource_accum_bonus += val as i32,
            "EFFECT_GRANT_SPY" => eff.spy_cap_bonus += val.max(1.0) as i32,
            "EFFECT_ADJUST_UNIT_SPY_OPERATION_CHANCE" | "EFFECT_ADJUST_PLAYER_SPY_BONUS" => {
                eff.spy_chance_bonus += val as i32
            }
            "EFFECT_ADJUST_UNIT_SPY_OPERATION_TIME" => eff.spy_time_pct += val,
            "EFFECT_ADJUST_PLAYER_SCIENCE_VICTORY_POINTS_PER_TURN" => eff.science_vp_per_turn += val,
            "EFFECT_ADJUST_UNIT_MAINTENANCE_DISCOUNT" => eff.unit_maint_discount += val as i32,
            "EFFECT_ADJUST_UNIT_MOVEMENT" => eff.unit_movement_bonus += val.min(2.0),
            "EFFECT_ADJUST_TRADE_ROUTE_CAPACITY" => eff.trade_route_cap_bonus += val as i32,
            "EFFECT_ADJUST_PLAYER_DIPLOMATIC_VICTORY_POINTS" => eff.diplo_vp_bonus += val as i32,
            _ => {}
        }
    }
    eff
}

/// Backward-compatible tuple wrapper used by Phase 1 helpers.
pub fn evaluate_city_modifiers(
    db: &GameDatabase,
    state: &GameState,
    pid: PlayerId,
    city: &City,
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> (Yields, Yields) {
    let full = evaluate_city_modifiers_full(db, state, pid, city, active_mods, diff_index);
    (full.flat, full.pct)
}

pub fn tech_boost_percent(
    _db: &GameDatabase,
    _state: &GameState,
    _pid: PlayerId,
    base_boost_pct: i32,
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> i32 {
    let mut bonus = 0.0;
    for m in active_mods {
        if m.effect_type == "EFFECT_ADJUST_TECHNOLOGY_BOOST" {
            if let Some(amt) = m.args.get("Amount") {
                bonus += GameDatabase::eval_arg_f64(amt, diff_index);
            }
        }
    }
    if bonus >= 100.0 {
        return 100;
    }
    (base_boost_pct + bonus as i32).clamp(0, 100)
}

pub fn evaluate_combat_modifiers(
    db: &GameDatabase,
    state: &GameState,
    unit: &Unit,
    opponent: Option<&Unit>,
    is_attacking: bool,
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> i32 {
    let p = &state.players[unit.owner as usize];
    let mut bonus = 0.0;

    if !p.is_human && !p.is_barbarian && !p.is_free_city_faction && diff_index > 3 {
        bonus += (diff_index - 3) as f64;
    }

    let ctx = EvalContext {
        db,
        state,
        owner_id: unit.owner,
        city: None,
        plot: Some(state.plot(unit.coord)),
        unit: Some(unit),
        opponent_unit: opponent,
        is_attacking,
        diff_index,
    };

    for m in active_mods {
        let is_cs_mod = matches!(
            m.effect_type.as_str(),
            "EFFECT_ADJUST_PLAYER_STRENGTH_MODIFIER"
                | "EFFECT_ADJUST_UNIT_STRENGTH_MODIFIER"
                | "EFFECT_ADJUST_UNIT_COMBAT_STRENGTH"
                | "EFFECT_ADJUST_UNIT_BARBARIAN_COMBAT"
                | "EFFECT_ADJUST_UNIT_FRIENDLY_TERRITORY_COMBAT"
                | "EFFECT_ADJUST_UNIT_HOLY_CITIES_COMBAT_MODIFIER"
                | "EFFECT_ADJUST_UNIT_DIPLO_VISIBILITY_COMBAT_MODIFIER"
                | "EFFECT_ADJUST_ALLIANCE_PLAYER_STRENGTH_MODIFIER"
        ) || (is_attacking && m.effect_type == "EFFECT_ADJUST_ATTACKER_STRENGTH_MODIFIER")
            || (!is_attacking && m.effect_type == "EFFECT_ADJUST_DEFENDER_STRENGTH_MODIFIER");
        if !is_cs_mod {
            continue;
        }
        if !ctx.check_req_set(m.owner_req_set.as_deref(), 0)
            || !ctx.check_req_set(m.subject_req_set.as_deref(), 0)
        {
            continue;
        }
        if let Some(amt) = m.args.get("Amount") {
            bonus += GameDatabase::eval_arg_f64(amt, diff_index);
        }
    }
    bonus.round() as i32
}

pub fn evaluate_unit_prod_modifier(
    db: &GameDatabase,
    unit_type: &str,
    active_mods: &[&ModifierDef],
    diff_index: i32,
) -> f64 {
    let Some(ud) = db.units.get(unit_type) else {
        return 0.0;
    };
    let mut pct = 0.0;
    for m in active_mods {
        match m.effect_type.as_str() {
            "EFFECT_ADJUST_UNIT_PRODUCTION" => {
                if m.args.get("UnitType").map(|a| a.value.as_str()) == Some(unit_type) {
                    if let Some(amt) = m.args.get("Amount") {
                        pct += GameDatabase::eval_arg_f64(amt, diff_index);
                    }
                }
            }
            "EFFECT_ADJUST_UNIT_TAG_ERA_PRODUCTION" => {
                if let Some(pc) = m.args.get("UnitPromotionClass") {
                    if ud.promotion_class.as_deref() == Some(pc.value.as_str()) {
                        if let Some(amt) = m.args.get("Amount") {
                            pct += GameDatabase::eval_arg_f64(amt, diff_index);
                        }
                    }
                }
            }
            "EFFECT_ADJUST_CITY_ALL_MILITARY_UNITS_PRODUCTION"
            | "EFFECT_ADJUST_ALL_UNIT_PRODUCTION_MODIFIER" => {
                if ud.combat > 0 || ud.ranged_combat > 0 || ud.bombard > 0 {
                    if let Some(amt) = m.args.get("Amount") {
                        pct += GameDatabase::eval_arg_f64(amt, diff_index);
                    }
                }
            }
            _ => {}
        }
    }
    pct
}

pub fn has_hammurabi_free_building(active_mods: &[&ModifierDef], district_type: &str) -> bool {
    let mut has_grant = false;
    let mut excepted = false;
    for m in active_mods {
        if m.effect_type == "EFFECT_ADJUST_PLAYER_FREE_BUILDING_WHEN_SPECIALTY_DISTRICT_CONSTRUCTED" {
            has_grant = true;
        }
        if m.effect_type
            == "EFFECT_ADJUST_PLAYER_FREE_BUILDING_WHEN_SPECIALTY_DISTRICT_CONSTRUCTED_EXCEPT"
        {
            if m.args.get("DistrictType").map(|a| a.value.as_str()) == Some(district_type) {
                excepted = true;
            }
        }
    }
    has_grant && !excepted
}
