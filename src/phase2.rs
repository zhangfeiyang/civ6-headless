//! Phase 2 Subsystems (Rise & Fall + Gathering Storm):
//! - Loyalty & Free City Rebellion
//! - 8 Governors & 48 Promotions (75 SQLite GovernorPromotionModifiers)
//! - World Eras, Era Score Moments, Golden/Normal/Dark/Heroic Ages & 12 Commemorations
//! - Power Grid, Strategic Resource Consumption, CO2, Climate Phases (0..7) & Natural Disasters
//! - Pantheons, Religions, Spread & Theological Combat + Religious Victory
//! - 212 Great People Timeline Pool, 355 Great Works & Theming + Cultural Victory
//! - Espionage Operations (Siphon Funds, Steal Tech Boost, Foment Unrest, Sabotage)
//! - Diplomatic Favor, World Congress (19 Resolutions) & Diplomatic Victory (20 DVP)

use crate::actions::ActionResult;
use crate::db::GameDatabase;
use crate::hex::{hex_distance, hex_spiral, HexCoord};
use crate::modifiers::{
    collect_player_modifiers, evaluate_city_modifiers_full, evaluate_player_modifiers,
};
use crate::rules::GameEngine;
use crate::state::{
    ActiveResolution, AgeType, CityId, GovernorState, PlayerId, ReligionState, SpyMission, UnitId,
};
use rand::Rng;
use std::collections::HashMap;

/// Build era-ordered per-class Great People queues from all 212 SQLite `GreatPersonIndividuals`.
pub fn build_initial_gp_pool(db: &GameDatabase) -> HashMap<String, Vec<String>> {
    let mut by_class: HashMap<String, Vec<(i32, String)>> = HashMap::new();
    for gp in db.great_people.values() {
        by_class
            .entry(gp.class_type.clone())
            .or_default()
            .push((gp.era_index, gp.individual_type.clone()));
    }
    let mut out = HashMap::new();
    for (cls, mut list) in by_class {
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        out.insert(cls, list.into_iter().map(|(_, id)| id).collect());
    }
    out
}

impl GameEngine {
    pub fn free_city_player_id(&self) -> PlayerId {
        self.state
            .players
            .iter()
            .find(|p| p.is_free_city_faction)
            .map(|p| p.id)
            .unwrap_or_else(|| self.barb_player_id())
    }

    /// Award Era Score for a historic Moment (looks up SQLite `Moments.EraScore` if present).
    pub fn award_era_score(&mut self, pid: PlayerId, moment_key: &str, fallback_pts: i32) {
        if self.state.players[pid as usize].is_barbarian
            || self.state.players[pid as usize].is_free_city_faction
        {
            return;
        }
        let pts = self
            .db
            .moments
            .get(moment_key)
            .map(|m| m.era_score)
            .unwrap_or(fallback_pts);
        let p = &mut self.state.players[pid as usize];
        if p.moments_earned.insert(moment_key.to_string()) {
            p.era_score += pts.max(1);
        }
    }

    // ==================== 1. GOVERNORS & LOYALTY ====================

    pub fn act_appoint_governor(&mut self, pid: PlayerId, gov_type: &str) -> ActionResult {
        let Some(gdef) = self.db.governors.get(gov_type).cloned() else {
            return ActionResult::err(format!("Unknown governor {gov_type}"));
        };
        if let Some(ref tr) = gdef.trait_type {
            if !self.state.players[pid as usize].traits.contains(tr) {
                return ActionResult::err(format!("Governor {gov_type} requires trait {tr}"));
            }
        }
        let p = &mut self.state.players[pid as usize];
        if p.governors.contains_key(gov_type) {
            return ActionResult::err(format!("Governor {gov_type} already appointed"));
        }
        if p.available_governor_titles() <= 0 {
            return ActionResult::err("No available Governor Titles");
        }
        let base_promos: Vec<String> = gdef
            .promotions
            .iter()
            .filter(|pr| {
                self.db
                    .governor_promotions
                    .get(*pr)
                    .map(|d| d.base_ability)
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        p.governor_titles_spent += 1;
        p.governors.insert(
            gov_type.to_string(),
            GovernorState {
                governor_type: gov_type.to_string(),
                assigned_city: None,
                turns_to_establish: 0,
                promotions: base_promos,
            },
        );
        self.log_event(format!("T{} GOVERNOR: P{pid} appointed {gov_type}", self.state.turn));
        ActionResult::ok(format!("Appointed {gov_type}"))
    }

    pub fn act_assign_governor(
        &mut self,
        pid: PlayerId,
        gov_type: &str,
        cid: CityId,
    ) -> ActionResult {
        let Some(city) = self.state.cities.get(&cid) else {
            return ActionResult::err("City not found");
        };
        if city.owner != pid {
            return ActionResult::err("Not your city");
        }
        let est_turns = self
            .db
            .governors
            .get(gov_type)
            .map(|g| if g.transition_strength >= 150 { 3 } else { 5 })
            .unwrap_or(5);
        let Some(gs) = self.state.players[pid as usize].governors.get_mut(gov_type) else {
            return ActionResult::err(format!("Governor {gov_type} not appointed"));
        };
        gs.assigned_city = Some(cid);
        gs.turns_to_establish = est_turns;
        ActionResult::ok(format!(
            "Assigned {gov_type} to city {cid} (establishes in {est_turns}t)"
        ))
    }

    pub fn act_promote_governor(
        &mut self,
        pid: PlayerId,
        gov_type: &str,
        promo_type: &str,
    ) -> ActionResult {
        let Some(gdef) = self.db.governors.get(gov_type) else {
            return ActionResult::err("Unknown governor");
        };
        if !gdef.promotions.iter().any(|pr| pr == promo_type) {
            return ActionResult::err(format!("{promo_type} does not belong to {gov_type}"));
        }
        let p = &mut self.state.players[pid as usize];
        if p.available_governor_titles() <= 0 {
            return ActionResult::err("No available Governor Titles");
        }
        let Some(gs) = p.governors.get_mut(gov_type) else {
            return ActionResult::err("Governor not appointed");
        };
        if gs.promotions.iter().any(|pr| pr == promo_type) {
            return ActionResult::err("Promotion already unlocked");
        }
        gs.promotions.push(promo_type.to_string());
        p.governor_titles_spent += 1;
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Promoted {gov_type} with {promo_type}"))
    }

    /// Tick Governor establishment & Rise & Fall Loyalty Pressure (with Free City rebellions!).
    pub fn tick_loyalty_and_governors(&mut self) {
        // 1. Tick governor establishment timers
        for p in &mut self.state.players {
            for gs in p.governors.values_mut() {
                if gs.assigned_city.is_some() && gs.turns_to_establish > 0 {
                    gs.turns_to_establish -= 1;
                }
            }
        }

        // 2. Snapshot all cities for pressure math
        let all_cities: Vec<(CityId, PlayerId, HexCoord, i32, f64)> = self
            .state
            .cities
            .values()
            .map(|c| {
                let mult = self.state.players[c.owner as usize].age.loyalty_multiplier();
                (c.id, c.owner, c.coord, c.population, mult)
            })
            .collect();

        let city_ids: Vec<CityId> = self.state.cities.keys().copied().collect();
        let mut rebellions: Vec<(CityId, Option<PlayerId>)> = Vec::new();
        let mut updates: Vec<(CityId, f64, f64)> = Vec::new();

        for cid in city_ids {
            let city = &self.state.cities[&cid];
            let owner = city.owner;
            let p = &self.state.players[owner as usize];

            // Population pressure within 9 hexes
            let mut own_p = 0.0;
            let mut foreign_by_pid: HashMap<PlayerId, f64> = HashMap::new();
            for &(ocid, oowner, ocoord, opop, omult) in &all_cities {
                let d = hex_distance(
                    city.coord,
                    ocoord,
                    self.state.map_width,
                    self.state.config.wrap_horizontal,
                );
                if d > 9 {
                    continue;
                }
                let weight = ((10 - d).max(1) as f64) * (opop as f64) * omult;
                if ocid == cid || oowner == owner {
                    own_p += weight;
                } else {
                    *foreign_by_pid.entry(oowner).or_insert(0.0) += weight;
                }
            }
            let foreign_p: f64 = foreign_by_pid.values().sum();
            let pop_delta = if own_p + foreign_p > 0.0 {
                (20.0 * (own_p - foreign_p) / (own_p + foreign_p + 10.0)).clamp(-20.0, 20.0)
            } else {
                10.0
            };

            // Governor pressure (+8 instant upon assignment)
            let gov_delta: f64 = p
                .governors
                .values()
                .filter(|g| g.assigned_city == Some(cid))
                .map(|g| {
                    self.db
                        .governors
                        .get(&g.governor_type)
                        .map(|d| d.identity_pressure as f64)
                        .unwrap_or(8.0)
                })
                .sum();

            // Amenities loyalty
            let amen_delta = if city.amenities >= 3 {
                6.0
            } else if city.amenities >= 1 {
                3.0
            } else if city.amenities <= -3 {
                -6.0
            } else if city.amenities <= -1 {
                -3.0
            } else {
                0.0
            };

            // Occupation & garrison
            let occ_delta = if city.owner != city.original_owner && !city.is_free_city {
                let has_garrison = self
                    .state
                    .units
                    .values()
                    .any(|u| u.owner == owner && u.coord == city.coord);
                if has_garrison { 0.0 } else { -5.0 }
            } else {
                0.0
            };

            // Modifier identity per turn
            let active_mods = collect_player_modifiers(&self.db, &self.state, owner);
            let ceff =
                evaluate_city_modifiers_full(&self.db, &self.state, owner, city, &active_mods, self.diff_index);

            let free_penalty = if city.is_free_city { -4.0 } else { 0.0 };
            let cap_floor = if city.is_original_capital && city.owner == city.original_owner {
                5.0
            } else {
                0.0
            };

            let net_lpt =
                (pop_delta + gov_delta + amen_delta + occ_delta + ceff.loyalty_per_turn + free_penalty + cap_floor)
                    .clamp(-25.0, 25.0);
            let new_loyalty = if city.is_original_capital && city.owner == city.original_owner {
                (city.loyalty + net_lpt).clamp(25.0, 100.0)
            } else {
                (city.loyalty + net_lpt).clamp(0.0, 100.0)
            };

            updates.push((cid, new_loyalty, net_lpt));
            if new_loyalty <= 0.0 {
                let top_flip = foreign_by_pid
                    .into_iter()
                    .filter(|&(fp, _)| !self.state.players[fp as usize].is_free_city_faction)
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(fp, _)| fp);
                rebellions.push((cid, top_flip));
            }
        }

        for (cid, loy, lpt) in updates {
            if let Some(c) = self.state.cities.get_mut(&cid) {
                c.loyalty = (loy * 10.0).round() / 10.0;
                c.loyalty_per_turn = (lpt * 10.0).round() / 10.0;
            }
        }

        // Process Loyalty Rebellions -> Free City -> Flip to dominant neighbor
        let fc_pid = self.free_city_player_id();
        for (cid, top_flip) in rebellions {
            let Some(c) = self.state.cities.get(&cid).cloned() else {
                continue;
            };
            let new_owner = if c.is_free_city {
                top_flip.unwrap_or(fc_pid)
            } else {
                fc_pid
            };
            if new_owner == c.owner {
                continue;
            }
            if let Some(cm) = self.state.cities.get_mut(&cid) {
                cm.owner = new_owner;
                cm.is_free_city = new_owner == fc_pid;
                cm.loyalty = 50.0;
                cm.current_production = None;
            }
            for pl in &mut self.state.plots {
                if pl.owning_city == Some(cid) {
                    pl.owner = Some(new_owner);
                }
            }
            if new_owner == fc_pid {
                self.spawn_unit(fc_pid, "UNIT_WARRIOR", c.coord);
                self.log_event(format!("T{} REBELLION: {} became a Free City!", self.state.turn, c.name));
            } else {
                self.log_event(format!(
                    "T{} LOYALTY_FLIP: Free City {} joined P{}!",
                    self.state.turn, c.name, new_owner
                ));
            }
        }
    }

    // ==================== 2. WORLD ERAS, AGES & COMMEMORATIONS ====================

    pub fn tick_world_era_clock(&mut self) {
        if self.state.turn < self.state.next_era_turn {
            return;
        }
        self.state.global_era = (self.state.global_era + 1).min(8);
        let span = (45.0 * self.speed_mult).round() as i32;
        self.state.next_era_turn = self.state.turn + span.max(25);

        let dark_thresh = 10 + self.state.global_era * 12;
        let golden_thresh = 22 + self.state.global_era * 18;

        let majors = self.major_player_count();

        for pid in 0..majors {
            let p = &mut self.state.players[pid as usize];
            if !p.alive {
                continue;
            }
            let prev_dark = p.age == AgeType::Dark;
            p.age = if p.era_score >= golden_thresh {
                if prev_dark {
                    AgeType::Heroic
                } else {
                    AgeType::Golden
                }
            } else if p.era_score < dark_thresh {
                AgeType::Dark
            } else {
                AgeType::Normal
            };
            p.commemoration = None;
        }
        self.log_event(format!(
            "T{} WORLD_ERA: Entered Global Era {} (Dark<{}, Golden>={})",
            self.state.turn, self.state.global_era, dark_thresh, golden_thresh
        ));
    }

    pub fn act_choose_commemoration(&mut self, pid: PlayerId, comm_type: &str) -> ActionResult {
        if !self.db.commemorations.contains_key(comm_type) {
            return ActionResult::err(format!("Unknown commemoration {comm_type}"));
        }
        self.state.players[pid as usize].commemoration = Some(comm_type.to_string());
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Selected commemoration {comm_type}"))
    }

    // ==================== 3. POWER, STRATEGIC UPKEEP, CO2 & CLIMATE ====================

    pub fn tick_power_and_strategic_for_player(&mut self, pid: PlayerId) {
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let pmod = evaluate_player_modifiers(&active_mods, self.diff_index);

        // 1. Extract strategic resources using exact SQLite Resource_Consumption rates
        let improved_strat: Vec<String> = self
            .state
            .plots
            .iter()
            .filter(|pl| {
                pl.owner == Some(pid) && pl.improvement.is_some() && !pl.improvement_pillaged
            })
            .filter_map(|pl| pl.resource.clone())
            .filter(|r| {
                self.is_resource_visible_to(pid, r)
                    && self
                        .db
                        .resources
                        .get(r)
                        .map(|rd| rd.resource_class == "RESOURCECLASS_STRATEGIC")
                        .unwrap_or(false)
            })
            .collect();

        for r in improved_strat {
            let (rate, base_cap) = self
                .db
                .resource_consumption
                .get(&r)
                .map(|rc| (rc.improved_extraction_rate, rc.stockpile_cap))
                .unwrap_or((2, 50));
            let cap = (base_cap + pmod.stockpile_cap_bonus).max(50);
            let e = self.state.players[pid as usize]
                .strategic_stockpile
                .entry(r)
                .or_insert(0);
            *e = (*e + rate + pmod.resource_accum_bonus).min(cap);
        }

        // 2. Unit strategic maintenance consumption (Gathering Storm Units_XP2)
        let mut maint_needed: HashMap<String, i32> = HashMap::new();
        for u in self.state.units.values().filter(|u| u.owner == pid) {
            if let Some(ud) = self.db.units.get(&u.unit_type) {
                if let Some(ref rt) = ud.resource_maint_type {
                    if ud.resource_maint_amount > 0 {
                        *maint_needed.entry(rt.clone()).or_insert(0) += ud.resource_maint_amount;
                    }
                }
            }
        }
        self.state.players[pid as usize].strategic_shortage.clear();
        for (rt, need) in maint_needed {
            let entry = self.state.players[pid as usize]
                .strategic_stockpile
                .entry(rt.clone())
                .or_insert(0);
            if *entry >= need {
                *entry -= need;
            } else {
                *entry = 0;
                self.state.players[pid as usize]
                    .strategic_shortage
                    .insert(rt);
            }
        }

        // 3. City Power Grid & Fossil Fuel CO2 Emissions
        let city_ids: Vec<CityId> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.id)
            .collect();

        let mut co2_this_turn = 0.0;
        for cid in city_ids {
            let city = self.state.cities[&cid].clone();
            let ceff =
                evaluate_city_modifiers_full(&self.db, &self.state, pid, &city, &active_mods, self.diff_index);
            let needed: i32 = city
                .buildings
                .iter()
                .filter_map(|b| self.db.buildings.get(b))
                .map(|bd| bd.required_power)
                .sum();
            let mut supplied = ceff.free_power;

            // Check power plants (Coal / Oil / Nuclear)
            if supplied < needed {
                for b in &city.buildings {
                    if let Some(bd) = self.db.buildings.get(b) {
                        if let Some(ref fuel) = bd.power_resource_converted {
                            if let Some(rc) = self.db.resource_consumption.get(fuel) {
                                let deficit = (needed - supplied).max(0);
                                if deficit > 0 && rc.power_provided > 0 {
                                    let units_fuel =
                                        ((deficit + rc.power_provided - 1) / rc.power_provided).max(1);
                                    let have = *self.state.players[pid as usize]
                                        .strategic_stockpile
                                        .get(fuel)
                                        .unwrap_or(&0);
                                    let burn = have.min(units_fuel);
                                    if burn > 0 {
                                        *self.state.players[pid as usize]
                                            .strategic_stockpile
                                            .get_mut(fuel)
                                            .unwrap() -= burn;
                                        let pwr = burn * rc.power_provided;
                                        supplied += pwr;
                                        co2_this_turn += (burn * rc.co2_per_kwh) as f64 * 0.05;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some(cm) = self.state.cities.get_mut(&cid) {
                cm.power_needed = needed;
                cm.power_supplied = supplied;
                cm.is_powered = needed == 0 || supplied >= needed;
            }
        }

        if co2_this_turn > 0.0 {
            self.state.players[pid as usize].co2_emitted += co2_this_turn;
            self.state.climate.total_co2 += co2_this_turn;
        }
    }

    /// Advance global Climate Phase (0..7), coastal flooding, and Gathering Storm Natural Disasters!
    pub fn tick_climate_and_disasters(&mut self) {
        let new_phase = ((self.state.climate.total_co2 / (1200.0 * self.speed_mult)).floor() as i32)
            .clamp(0, 7);
        if new_phase > self.state.climate.phase {
            self.state.climate.phase = new_phase;
            self.log_event(format!(
                "T{} CLIMATE_PHASE: Global warming reached Phase {new_phase}/7 (CO2={:.0})",
                self.state.turn, self.state.climate.total_co2
            ));
            // Coastal flooding at Phase >= 2 on unprotected coastal lowlands
            if new_phase >= 2 {
                let mut flooded_now = 0usize;
                for idx in 0..self.state.plots.len() {
                    let pl = &self.state.plots[idx];
                    if !pl.is_coastal_land || pl.district.as_deref() == Some("DISTRICT_CITY_CENTER") {
                        continue;
                    }
                    let protected = pl
                        .owning_city
                        .and_then(|cid| self.state.cities.get(&cid))
                        .map(|c| c.buildings.contains("BUILDING_FLOOD_BARRIER"))
                        .unwrap_or(false);
                    if !protected && self.rng.gen_bool(0.08 * (new_phase as f64)) {
                        let plm = &mut self.state.plots[idx];
                        plm.flooded_level = (plm.flooded_level + 1).min(2);
                        plm.improvement_pillaged = true;
                        flooded_now += 1;
                    }
                }
                self.state.climate.flooded_plots += flooded_now;
            }
        }

        if !self.state.config.enable_disasters || self.db.random_events.is_empty() {
            return;
        }
        // Trigger disaster chance scales with Climate Phase
        let prob = (0.04 + 0.025 * (self.state.climate.phase as f64)).min(0.25);
        if self.rng.gen_bool(prob) {
            let ev_idx = self.rng.gen_range(0..self.db.random_events.len());
            let ev = self.db.random_events[ev_idx].clone();
            let center_idx = self.rng.gen_range(0..self.state.plots.len());
            let center = self.state.plots[center_idx].coord;
            let affected = hex_spiral(
                center,
                1,
                self.state.map_width,
                self.state.map_height,
                self.state.config.wrap_horizontal,
            );
            for c in affected {
                let pl = self.state.plot_mut(c);
                if pl.terrain.contains("OCEAN") || pl.terrain.contains("MOUNTAIN") {
                    continue;
                }
                // Enrich tile fertility (Gathering Storm flood/volcano/storm soil yields!)
                if !ev.yield_bonuses.is_empty() {
                    let (ref yt, amt) = ev.yield_bonuses[0];
                    pl.fertility_bonus.add_yield(yt, (amt.max(1) as f64).min(2.0));
                } else {
                    pl.fertility_bonus.food += 1.0;
                }
                if pl.improvement.is_some() && self.rng.gen_bool(0.35) {
                    pl.improvement_pillaged = true;
                }
                // Damage exposed units in disaster zone
                for u in self.state.units.values_mut().filter(|u| u.coord == c) {
                    u.hp = (u.hp - (15 * ev.severity.max(1)).min(40)).max(10);
                }
            }
            self.state.climate.disasters_triggered += 1;
            self.log_event(format!(
                "T{} DISASTER: {} struck near ({},{})",
                self.state.turn, ev.event_type, center.x, center.y
            ));
        }
    }

    // ==================== 4. PANTHEON, RELIGION & THEOLOGICAL COMBAT ====================

    pub fn act_choose_pantheon(&mut self, pid: PlayerId, belief_type: &str) -> ActionResult {
        if self.state.players[pid as usize].pantheon.is_some() {
            return ActionResult::err("Pantheon already chosen");
        }
        let cost = 25.0 * self.speed_mult;
        if self.state.players[pid as usize].faith < cost {
            return ActionResult::err(format!("Need {cost:.0} Faith for Pantheon"));
        }
        let Some(bdef) = self.db.beliefs.get(belief_type) else {
            return ActionResult::err(format!("Unknown belief {belief_type}"));
        };
        if bdef.belief_class != "BELIEF_CLASS_PANTHEON" {
            return ActionResult::err(format!("{belief_type} is not a Pantheon belief"));
        }
        if self
            .state
            .players
            .iter()
            .any(|p| p.pantheon.as_deref() == Some(belief_type))
        {
            return ActionResult::err("Pantheon already claimed by another civ");
        }
        self.state.players[pid as usize].pantheon = Some(belief_type.to_string());
        self.award_era_score(pid, "MOMENT_PANTHEON_FOUNDED", 1);
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} PANTHEON: P{pid} adopted {belief_type}", self.state.turn));
        ActionResult::ok(format!("Adopted Pantheon {belief_type}"))
    }

    pub fn act_found_religion(
        &mut self,
        pid: PlayerId,
        name: String,
        beliefs: Vec<String>,
    ) -> ActionResult {
        if self.state.players[pid as usize].founded_religion.is_some() {
            return ActionResult::err("Religion already founded");
        }
        let has_prophet = self.state.players[pid as usize]
            .recruited_gp
            .iter()
            .any(|g| {
                self.db
                    .great_people
                    .get(g)
                    .map(|d| d.class_type == "GREAT_PERSON_CLASS_PROPHET")
                    .unwrap_or(false)
            });
        if !has_prophet {
            return ActionResult::err("Must recruit a Great Prophet first");
        }
        let rid = (self.state.religions.len() + 1) as u8;
        self.state.religions.push(ReligionState {
            id: rid,
            founder: pid,
            name: name.clone(),
            beliefs,
        });
        self.state.players[pid as usize].founded_religion = Some(rid);

        // Convert all player's cities with a Holy Site (or capital)
        for c in self.state.cities.values_mut().filter(|c| c.owner == pid) {
            if c.has_district("DISTRICT_HOLY_SITE") || c.is_original_capital {
                *c.religion_pressure.entry(rid).or_insert(0.0) += 400.0;
                c.majority_religion = Some(rid);
            }
        }
        self.award_era_score(pid, "MOMENT_RELIGION_FOUNDED", 2);
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} RELIGION: P{pid} founded {name} (id={rid})", self.state.turn));
        ActionResult::ok(format!("Founded religion {name}"))
    }

    pub fn act_spread_religion(
        &mut self,
        pid: PlayerId,
        uid: UnitId,
        target_cid: CityId,
    ) -> ActionResult {
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid || u.moves <= 0.0 || u.spread_charges <= 0 {
            return ActionResult::err("Unit cannot spread religion");
        }
        let Some(rid) = u.religion_id.or(self.state.players[pid as usize].founded_religion) else {
            return ActionResult::err("No religion associated with unit");
        };
        let Some(city) = self.state.cities.get(&target_cid).cloned() else {
            return ActionResult::err("City not found");
        };
        if hex_distance(
            u.coord,
            city.coord,
            self.state.map_width,
            self.state.config.wrap_horizontal,
        ) > 1
        {
            return ActionResult::err("Must be adjacent to or in target city");
        }
        if let Some(cm) = self.state.cities.get_mut(&target_cid) {
            *cm.religion_pressure.entry(rid).or_insert(0.0) += 220.0;
            update_city_majority_religion(cm);
        }
        let consumed = {
            let um = self.state.units.get_mut(&uid).unwrap();
            um.spread_charges -= 1;
            um.moves = 0.0;
            um.acted_this_turn = true;
            um.spread_charges <= 0
        };
        if consumed {
            self.state.units.remove(&uid);
        }
        self.check_victory();
        ActionResult::ok(format!("Spread religion {rid} to {}", city.name))
    }

    pub fn act_theological_combat(
        &mut self,
        pid: PlayerId,
        uid: UnitId,
        target: HexCoord,
    ) -> ActionResult {
        let Some(atk) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Religious unit not found");
        };
        if atk.owner != pid || atk.moves <= 0.0 {
            return ActionResult::err("Cannot initiate theological combat");
        }
        let atk_rs = self
            .db
            .units
            .get(&atk.unit_type)
            .map(|d| d.religious_strength)
            .unwrap_or(0);
        if atk_rs <= 0 {
            return ActionResult::err("Unit has no Religious Strength");
        }
        let Some(def) = self
            .state
            .units
            .values()
            .find(|u| u.coord == target && u.owner != pid)
            .cloned()
        else {
            return ActionResult::err("No rival religious unit at target");
        };
        let def_rs = self
            .db
            .units
            .get(&def.unit_type)
            .map(|d| d.religious_strength)
            .unwrap_or(0);
        if def_rs <= 0 {
            return ActionResult::err("Target is not a religious unit");
        }
        let diff = (atk_rs - def_rs) as f64;
        let dmg_def = (30.0 * (0.04 * diff).exp()).round().clamp(5.0, 100.0) as i32;
        let dmg_atk = (30.0 * (0.04 * -diff).exp()).round().clamp(5.0, 100.0) as i32;

        let def_dead = def.hp <= dmg_def;
        let atk_dead = atk.hp <= dmg_atk;
        if def_dead {
            self.state.units.remove(&def.id);
            if let Some(rid) = atk.religion_id.or(self.state.players[pid as usize].founded_religion) {
                for c in self.state.cities.values_mut() {
                    if hex_distance(
                        c.coord,
                        target,
                        self.state.map_width,
                        self.state.config.wrap_horizontal,
                    ) <= 10
                    {
                        *c.religion_pressure.entry(rid).or_insert(0.0) += 250.0;
                        update_city_majority_religion(c);
                    }
                }
            }
        } else if let Some(dm) = self.state.units.get_mut(&def.id) {
            dm.hp -= dmg_def;
        }
        if atk_dead {
            self.state.units.remove(&uid);
        } else if let Some(um) = self.state.units.get_mut(&uid) {
            um.hp -= dmg_atk;
            um.moves = 0.0;
            um.acted_this_turn = true;
        }
        self.check_victory();
        ActionResult::ok(format!(
            "Theological combat: dealt {dmg_def} (killed={def_dead}), took {dmg_atk}"
        ))
    }

    pub fn tick_religion_pressure(&mut self) {
        if self.state.religions.is_empty() {
            return;
        }
        let sources: Vec<(HexCoord, u8, f64)> = self
            .state
            .cities
            .values()
            .filter_map(|c| {
                let rid = c.majority_religion?;
                let strength = if c.has_district("DISTRICT_HOLY_SITE") { 4.0 } else { 2.0 };
                Some((c.coord, rid, strength))
            })
            .collect();
        let w = self.state.map_width;
        let wrap = self.state.config.wrap_horizontal;
        for c in self.state.cities.values_mut() {
            for &(sc, rid, str_val) in &sources {
                if hex_distance(c.coord, sc, w, wrap) <= 10 {
                    *c.religion_pressure.entry(rid).or_insert(0.0) += str_val;
                }
            }
            update_city_majority_religion(c);
        }
    }

    // ==================== 5. GREAT PEOPLE (212), GREAT WORKS (355) & CULTURAL VICTORY ====================

    pub fn gp_recruit_cost(&self, class_type: &str) -> Option<(String, f64)> {
        let next_id = self.state.gp_pool.get(class_type)?.first()?.clone();
        let era_idx = self
            .db
            .great_people
            .get(&next_id)
            .map(|g| g.era_index)
            .unwrap_or(1);
        let base_cost = (60.0 + (era_idx as f64) * 60.0) * self.speed_mult;
        Some((next_id, base_cost))
    }

    pub fn tick_great_people_for_player(&mut self, pid: PlayerId) {
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let mut pts_per_class: HashMap<String, f64> = HashMap::new();
        let mut pct_bonus: f64 = 0.0;

        for city in self.state.cities.values().filter(|c| c.owner == pid) {
            for d in &city.districts {
                if d.completed && !d.pillaged {
                    if let Some(dd) = self.db.districts.get(&d.district_type) {
                        for (cls, amt) in &dd.gp_points {
                            *pts_per_class.entry(cls.clone()).or_insert(0.0) += *amt as f64;
                        }
                    }
                }
            }
            for b in &city.buildings {
                if let Some(bd) = self.db.buildings.get(b) {
                    for (cls, amt) in &bd.gp_points {
                        *pts_per_class.entry(cls.clone()).or_insert(0.0) += *amt as f64;
                    }
                }
            }
            let ceff =
                evaluate_city_modifiers_full(&self.db, &self.state, pid, city, &active_mods, self.diff_index);
            for (cls, amt) in ceff.gp_points {
                *pts_per_class.entry(cls).or_insert(0.0) += amt;
            }
            pct_bonus = pct_bonus.max(ceff.gp_points_pct);
        }

        let p = &mut self.state.players[pid as usize];
        for (cls, amt) in pts_per_class {
            *p.gp_points.entry(cls).or_insert(0.0) += amt * (1.0 + pct_bonus / 100.0);
        }
    }

    pub fn act_recruit_great_person(&mut self, pid: PlayerId, class_type: &str) -> ActionResult {
        let Some((gp_id, cost)) = self.gp_recruit_cost(class_type) else {
            return ActionResult::err(format!("No Great People remaining in {class_type}"));
        };
        let have = *self.state.players[pid as usize]
            .gp_points
            .get(class_type)
            .unwrap_or(&0.0);
        if have < cost {
            return ActionResult::err(format!("Need {cost:.0} {class_type} pts (have {have:.1})"));
        }
        *self.state.players[pid as usize]
            .gp_points
            .entry(class_type.to_string())
            .or_insert(0.0) -= cost;

        if let Some(pool) = self.state.gp_pool.get_mut(class_type) {
            if !pool.is_empty() {
                pool.remove(0);
            }
        }
        self.state.gp_claimed.insert(gp_id.clone());
        self.state.players[pid as usize].recruited_gp.push(gp_id.clone());

        // Spawn Great Works into cities with available slots + trigger one-shot GP action effects
        if let Some(gpdef) = self.db.great_people.get(&gp_id).cloned() {
            for gw in &gpdef.great_works {
                let target_cid = self
                    .state
                    .cities
                    .values()
                    .filter(|c| c.owner == pid)
                    .find(|c| {
                        let cap: i32 = c
                            .buildings
                            .iter()
                            .filter_map(|b| self.db.buildings.get(b))
                            .map(|bd| bd.great_work_slots)
                            .sum::<i32>()
                            + if c.is_original_capital { 1 } else { 0 };
                        (c.great_works.len() as i32) < cap
                    })
                    .map(|c| c.id);
                if let Some(cid) = target_cid {
                    if let Some(cm) = self.state.cities.get_mut(&cid) {
                        cm.great_works.push(gw.clone());
                    }
                }
            }

            // Apply instant GP action modifiers (Eureka boosts, Gold, Production, Envoys, Free Tech)
            for mid in &gpdef.action_modifiers {
                if let Some(md) = self.db.modifiers.get(mid).cloned() {
                    match md.effect_type.as_str() {
                        "EFFECT_GRANT_PLAYER_SPECIFIC_TECH_BOOST_GREAT_PERSON" => {
                            if let Some(t) = md.args.get("TechType") {
                                self.apply_tech_boost(pid, &t.value, 40);
                            }
                        }
                        "EFFECT_GRANT_RANDOM_TECHNOLOGY_BOOST_BY_ERA" => {
                            if let Some(t) = self.available_techs(pid).into_iter().next() {
                                self.apply_tech_boost(pid, &t, 40);
                            }
                        }
                        "EFFECT_GRANT_PRODUCTION_IN_CITY" => {
                            let amt = md
                                .args
                                .get("Amount")
                                .map(|a| GameDatabase::eval_arg_f64(a, self.diff_index))
                                .unwrap_or(200.0)
                                * self.speed_mult;
                            if let Some(c) =
                                self.state.cities.values_mut().find(|c| c.owner == pid)
                            {
                                c.prod_overflow += amt;
                            }
                        }
                        "EFFECT_GRANT_YIELD" => {
                            let amt = md
                                .args
                                .get("Amount")
                                .map(|a| GameDatabase::eval_arg_f64(a, self.diff_index))
                                .unwrap_or(100.0);
                            if md.args.get("YieldType").map(|a| a.value.as_str())
                                == Some("YIELD_GOLD")
                            {
                                self.state.players[pid as usize].gold += amt;
                            } else if md.args.get("YieldType").map(|a| a.value.as_str())
                                == Some("YIELD_FAITH")
                            {
                                self.state.players[pid as usize].faith += amt;
                            }
                        }
                        "EFFECT_GRANT_INFLUENCE_TOKEN" => {
                            self.state.players[pid as usize].envoys += 1;
                        }
                        _ => {}
                    }
                }
            }
        }

        self.award_era_score(pid, "MOMENT_GREAT_PERSON_RECRUITED", 1);
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} GREAT_PERSON: P{pid} recruited {gp_id}", self.state.turn));
        ActionResult::ok(format!("Recruited {gp_id}"))
    }

    /// Official Civ 6 Cultural Victory math (Tourism + Building Theming -> Visiting vs Domestic Tourists).
    pub fn tick_tourism_and_culture_for_player(&mut self, pid: PlayerId) {
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let city_ids: Vec<CityId> = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .map(|c| c.id)
            .collect();

        let mut total_tourism = 0.0;
        for cid in city_ids {
            let city = self.state.cities[&cid].clone();
            let ceff =
                evaluate_city_modifiers_full(&self.db, &self.state, pid, &city, &active_mods, self.diff_index);

            // Great Works Tourism (with Theming multiplier if building full!)
            let mut gw_tourism = 0.0;
            for gw in &city.great_works {
                let base_t = self
                    .db
                    .great_works
                    .get(gw)
                    .map(|g| g.tourism as f64)
                    .unwrap_or(2.0);
                gw_tourism += base_t;
            }
            if city.great_works.len() >= 3 {
                gw_tourism *= 2.0; // Theming bonus!
            }
            // Wonders Tourism (+2 + eras since built)
            let wonder_t: f64 = city
                .buildings
                .iter()
                .filter(|b| {
                    self.db
                        .buildings
                        .get(*b)
                        .map(|bd| bd.is_wonder)
                        .unwrap_or(false)
                })
                .count() as f64
                * (2.0 + (self.state.global_era as f64));
            // Walls Tourism (after Conservation)
            let wall_t = if city.max_wall_hp > 0
                && self.state.players[pid as usize]
                    .civics_unlocked
                    .contains("CIVIC_CONSERVATION")
            {
                (city.max_wall_hp as f64 / 50.0).min(6.0)
            } else {
                0.0
            };

            let city_t = (gw_tourism + wonder_t + wall_t + ceff.tourism_flat)
                * (1.0 + ceff.tourism_pct / 100.0);
            if let Some(cm) = self.state.cities.get_mut(&cid) {
                cm.tourism_per_turn = (city_t * 10.0).round() / 10.0;
            }
            total_tourism += city_t;
        }

        let (_, mono_tourism_pct) = self.compute_monopoly_bonuses(pid);
        total_tourism *= 1.0 + mono_tourism_pct / 100.0;

        let majors = self.major_player_count();
        let denom = (200.0 * (majors.max(1) as f64)) * self.speed_mult;
        let cul_turn = self.state.players[pid as usize].last_yields.culture;

        let mut visiting = 0i32;
        for other in 0..majors {
            if other == pid || !self.state.players[other as usize].alive {
                continue;
            }
            let rel = self.state.players[pid as usize]
                .diplo
                .get(&other)
                .cloned()
                .unwrap_or_default();
            if !rel.met {
                continue;
            }
            let mut mult = 1.0;
            if rel.open_borders {
                mult += 0.25;
            }
            let has_trade = self.state.trade_routes.iter().any(|tr| {
                tr.owner == pid
                    && self
                        .state
                        .cities
                        .get(&tr.dest_city)
                        .map(|c| c.owner == other)
                        .unwrap_or(false)
            });
            if has_trade {
                mult += 0.25;
            }
            let entry = self.state.players[pid as usize]
                .lifetime_tourism_by_target
                .entry(other)
                .or_insert(0.0);
            *entry += total_tourism * mult;
            visiting += (*entry / denom).floor() as i32;
        }

        let p = &mut self.state.players[pid as usize];
        p.lifetime_culture += cul_turn;
        p.tourism_per_turn = (total_tourism * 10.0).round() / 10.0;
        p.domestic_tourists = (p.lifetime_culture / (100.0 * self.speed_mult)).floor() as i32;
        p.visiting_tourists = visiting;
    }

    // ==================== 6. ESPIONAGE ====================

    pub fn act_assign_spy_mission(
        &mut self,
        pid: PlayerId,
        op_type: &str,
        target_cid: CityId,
    ) -> ActionResult {
        let p = &self.state.players[pid as usize];
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let pmod = evaluate_player_modifiers(&active_mods, self.diff_index);
        let cap = p.spy_cap + pmod.spy_cap_bonus;
        if (p.spy_missions.len() as i32) >= cap {
            return ActionResult::err(format!("No free Spy slots (cap={cap})"));
        }
        let Some(city) = self.state.cities.get(&target_cid) else {
            return ActionResult::err("Target city not found");
        };
        if city.owner == pid {
            return ActionResult::err("Offensive spy mission requires foreign city");
        }
        let turns = self
            .db
            .spy_ops
            .get(op_type)
            .map(|o| o.turns)
            .unwrap_or(8);
        let eff_turns = ((turns as f64) * (1.0 + pmod.spy_time_pct / 100.0)).round().max(3.0) as i32;
        let sid = self.state.next_spy_id;
        self.state.next_spy_id += 1;
        self.state.players[pid as usize].spy_missions.push(SpyMission {
            spy_id: sid,
            owner: pid,
            op_type: op_type.to_string(),
            target_city: target_cid,
            turns_remaining: eff_turns,
            level: 1,
        });
        ActionResult::ok(format!("Spy #{sid} started {op_type} on city {target_cid} ({eff_turns}t)"))
    }

    pub fn tick_spies_for_player(&mut self, pid: PlayerId) {
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let pmod = evaluate_player_modifiers(&active_mods, self.diff_index);

        let mut completed: Vec<SpyMission> = Vec::new();
        self.state.players[pid as usize].spy_missions.retain_mut(|m| {
            m.turns_remaining -= 1;
            if m.turns_remaining <= 0 {
                completed.push(m.clone());
                false
            } else {
                true
            }
        });

        for m in completed {
            let base_prob = self
                .db
                .spy_ops
                .get(&m.op_type)
                .map(|o| o.base_prob + (m.level - 1) * o.level_prob_change)
                .unwrap_or(14);
            // Civ 6 spy roll out of 24 (14/24 ~ 58% base, improved by promotions/policies)
            let success_pct = (((base_prob + pmod.spy_chance_bonus) as f64) / 24.0).clamp(0.15, 0.92);
            if self.rng.gen_bool(success_pct) {
                if m.op_type.contains("SIPHON") {
                    let stolen = 150.0 * self.speed_mult;
                    self.state.players[pid as usize].gold += stolen;
                    self.log_event(format!("T{} SPY: P{pid} siphoned {stolen:.0}G!", self.state.turn));
                } else if m.op_type.contains("STEAL_TECH") {
                    if let Some(t) = self.available_techs(pid).into_iter().next() {
                        self.apply_tech_boost(pid, &t, 40);
                        self.log_event(format!("T{} SPY: P{pid} stole Eureka for {t}!", self.state.turn));
                    }
                } else if m.op_type.contains("FOMENT") {
                    let cname = if let Some(c) = self.state.cities.get_mut(&m.target_city) {
                        c.loyalty = (c.loyalty - 20.0).max(0.0);
                        Some(c.name.clone())
                    } else {
                        None
                    };
                    if let Some(name) = cname {
                        self.log_event(format!("T{} SPY: P{pid} fomented unrest in {name} (-20 loyalty)", self.state.turn));
                    }
                } else {
                    let cname = if let Some(c) = self.state.cities.get_mut(&m.target_city) {
                        c.prod_progress.clear();
                        Some(c.name.clone())
                    } else {
                        None
                    };
                    if let Some(name) = cname {
                        self.log_event(format!("T{} SPY: P{pid} sabotaged production in {name}", self.state.turn));
                    }
                }
            } else {
                self.log_event(format!("T{} SPY_FAILED: P{pid} mission {} failed", self.state.turn, m.op_type));
            }
        }
    }

    // ==================== 7. DIPLOMATIC FAVOR, WORLD CONGRESS & DIPLOMATIC VICTORY ====================

    pub fn tick_diplomatic_favor_for_player(&mut self, pid: PlayerId) {
        let active_mods = collect_player_modifiers(&self.db, &self.state, pid);
        let pmod = evaluate_player_modifiers(&active_mods, self.diff_index);
        let gov_tier_favor = self
            .db
            .governments
            .get(&self.state.players[pid as usize].government)
            .map(|g| match g.tier.as_str() {
                "Tier1" => 1.0,
                "Tier2" => 2.0,
                "Tier3" => 3.0,
                "Tier4" => 4.0,
                _ => 0.5,
            })
            .unwrap_or(1.0);
        let co2_penalty = (self.state.players[pid as usize].co2_emitted / 250.0).floor();
        let net = (gov_tier_favor + pmod.extra_favor_per_turn - co2_penalty).max(0.0);
        let p = &mut self.state.players[pid as usize];
        p.diplomatic_favor += net;
        if pmod.science_vp_per_turn > 0.0 {
            p.science_vp_per_turn = 1.0 + pmod.science_vp_per_turn;
        }
        if p.space_projects_done >= 3 {
            p.science_victory_points += p.science_vp_per_turn.max(1.0);
        }
    }

    pub fn act_vote_world_congress(
        &mut self,
        pid: PlayerId,
        resolution_type: &str,
        option: u8,
        favor_spend: i32,
    ) -> ActionResult {
        let spend = favor_spend.max(0);
        if self.state.players[pid as usize].diplomatic_favor < spend as f64 {
            return ActionResult::err("Not enough Diplomatic Favor");
        }
        self.state.world_congress.pending_votes.insert(
            pid,
            (resolution_type.to_string(), option.min(1), spend),
        );
        ActionResult::ok(format!("Queued WC vote on {resolution_type} opt={option} favor={spend}"))
    }

    pub fn tick_world_congress(&mut self) {
        // Expire old resolutions
        let turn = self.state.turn;
        self.state
            .world_congress
            .active_resolutions
            .retain(|r| r.expires_turn > turn);

        if self.state.global_era < 2 || turn < self.state.world_congress.next_session_turn {
            return;
        }
        let span = (30.0 * self.speed_mult).round() as i32;
        self.state.world_congress.next_session_turn = turn + span.max(20);
        self.state.world_congress.session_count += 1;

        // Pick a real SQLite Resolution eligible for the current era
        let res_type = if self.state.global_era >= 4 {
            "WC_RES_DIPLOVICTORY".to_string()
        } else if !self.db.resolutions.is_empty() {
            let idx = (self.state.world_congress.session_count as usize) % self.db.resolutions.len();
            self.db.resolutions[idx].resolution_type.clone()
        } else {
            "WC_RES_URBAN_DEVELOPMENT".to_string()
        };

        let majors = self.major_player_count();
        let mut votes_opt: [i32; 2] = [0, 0];
        let mut player_choice: Vec<(PlayerId, u8)> = Vec::new();

        for pid in 0..majors {
            if !self.state.players[pid as usize].alive {
                continue;
            }
            let (opt, spend) = if let Some((_, o, sp)) =
                self.state.world_congress.pending_votes.remove(&pid)
            {
                (o, sp)
            } else {
                // AI auto-vote: spend up to 30% favor on option 0
                let fav = self.state.players[pid as usize].diplomatic_favor;
                let sp = (fav * 0.3).floor() as i32;
                let o = if self.rng.gen_bool(0.65) { 0 } else { 1 };
                (o, sp)
            };
            let actual_spend = spend.min(self.state.players[pid as usize].diplomatic_favor as i32);
            self.state.players[pid as usize].diplomatic_favor -= actual_spend as f64;
            let vote_weight = 1 + (actual_spend / 10);
            votes_opt[opt as usize] += vote_weight;
            player_choice.push((pid, opt));
        }

        let winning_opt: u8 = if votes_opt[0] >= votes_opt[1] { 0 } else { 1 };
        for (pid, opt) in player_choice {
            if opt == winning_opt {
                self.state.players[pid as usize].diplo_vp += if res_type == "WC_RES_DIPLOVICTORY" {
                    2
                } else {
                    1
                };
            }
        }

        self.state.world_congress.active_resolutions.push(ActiveResolution {
            resolution_type: res_type.clone(),
            target_param: "GLOBAL".into(),
            option_idx: winning_opt,
            expires_turn: turn + span.max(20),
        });
        self.log_event(format!(
            "T{turn} WORLD_CONGRESS #{}: {res_type} passed Option {winning_opt} (votes={:?})",
            self.state.world_congress.session_count, votes_opt
        ));
    }

    /// Grant Governor Titles & Spy Capacity when specific Civics unlock!
    pub fn on_civic_unlocked_phase2(&mut self, pid: PlayerId, civic_type: &str) {
        let p = &mut self.state.players[pid as usize];
        // Real Civ 6 Civics granting Governor Titles (from CivicModifiers: EFFECT_ADJUST_PLAYER_GOVERNOR_POINTS)
        if let Some(cd) = self.db.civics.get(civic_type) {
            for mid in &cd.modifiers {
                if let Some(md) = self.db.modifiers.get(mid) {
                    if md.effect_type == "EFFECT_ADJUST_PLAYER_GOVERNOR_POINTS" {
                        let d = md
                            .args
                            .get("Delta")
                            .or_else(|| md.args.get("Amount"))
                            .map(|a| GameDatabase::eval_arg_f64(a, self.diff_index) as i32)
                            .unwrap_or(1);
                        p.governor_titles_earned += d.max(1);
                    } else if md.effect_type == "EFFECT_GRANT_SPY" {
                        p.spy_cap += 1;
                    }
                }
            }
        }
    }
}

fn update_city_majority_religion(city: &mut crate::state::City) {
    let total: f64 = city.religion_pressure.values().sum();
    if total < 100.0 {
        return;
    }
    if let Some((&best_r, &best_p)) = city
        .religion_pressure
        .iter()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
    {
        if best_p / total >= 0.5 {
            city.majority_religion = Some(best_r);
        }
    }
}
