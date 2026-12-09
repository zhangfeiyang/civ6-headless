//! Typed Player Actions for both human text-commander play and programmatic AI / RL agents (Phase 1 + Phase 2).

use crate::hex::HexCoord;
use crate::state::{CityId, PlayerId, UnitId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    // Phase 1 Core Actions
    MoveUnit { unit_id: UnitId, target: HexCoord },
    AttackUnit { unit_id: UnitId, target: HexCoord },
    RangedAttack { unit_id: UnitId, target: HexCoord },
    CityStrike { city_id: CityId, target: HexCoord },
    FoundCity { unit_id: UnitId, name: Option<String> },
    BuildImprovement { unit_id: UnitId, improvement_type: String },
    ChopFeature { unit_id: UnitId },
    FortifyUnit { unit_id: UnitId },
    UpgradeUnit { unit_id: UnitId },
    PromoteUnit { unit_id: UnitId },
    SetProductionUnit { city_id: CityId, unit_type: String },
    SetProductionBuilding { city_id: CityId, building_type: String },
    SetProductionDistrict { city_id: CityId, district_type: String, coord: HexCoord },
    SetProductionProject { city_id: CityId, project_type: String },
    PurchaseUnit { city_id: CityId, unit_type: String },
    PurchaseBuilding { city_id: CityId, building_type: String },
    SetResearch { tech_type: String },
    SetCivic { civic_type: String },
    SetGovernment { gov_type: String },
    SetPolicies { policies: Vec<String> },
    StartTradeRoute { unit_id: UnitId, dest_city: CityId },
    DeclareWar { target_player: PlayerId },
    MakePeace { target_player: PlayerId },
    SendDelegation { target_player: PlayerId },
    // Phase 2 Actions: Governors, Religion, Great People, Commemorations, Espionage, World Congress
    AppointGovernor { governor_type: String },
    AssignGovernor { governor_type: String, city_id: CityId },
    PromoteGovernor { governor_type: String, promotion_type: String },
    ChoosePantheon { belief_type: String },
    FoundReligion { name: String, beliefs: Vec<String> },
    SpreadReligion { unit_id: UnitId, target_city: CityId },
    TheologicalCombat { unit_id: UnitId, target: HexCoord },
    RecruitGreatPerson { class_type: String },
    ChooseCommemoration { commemoration_type: String },
    AssignSpyMission { op_type: String, target_city: CityId },
    VoteWorldCongress { resolution_type: String, option: u8, favor_spend: i32 },
    // Phase 3 Actions: City-States, Barbarian Clans, Monopolies & Corporations, Zombie Defense
    SendEnvoy { city_state_id: u16 },
    LevyCityState { city_state_id: u16 },
    ClanHire { clan_id: u32 },
    ClanBribe { clan_id: u32 },
    ClanIncite { clan_id: u32, target_player: PlayerId },
    CreateIndustry { unit_id: UnitId },
    CreateCorporation { unit_id: UnitId },
    CreateProduct { city_id: CityId, resource_type: String },
    BuildZombieTrap { unit_id: UnitId, modern: bool },
    RunZombieProject { city_id: CityId, project_type: String },
    EndTurn,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
    pub events: Vec<String>,
}

impl ActionResult {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: msg.into(),
            events: Vec::new(),
        }
    }

    pub fn with_events(msg: impl Into<String>, events: Vec<String>) -> Self {
        Self {
            ok: true,
            message: msg.into(),
            events,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: msg.into(),
            events: Vec::new(),
        }
    }
}
