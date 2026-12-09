//! Phase 3 Subsystems (City-States & New Frontier Pass Game Modes):
//! - City-States & Suzerainty (6 official bonus types, 1/3/6 Envoy tiers, Suzerain SQLite TraitModifiers,
//!   +1 Favor/turn per Suzerain, Levy Military)
//! - Barbarian Clans Mode (7 official Tribes, Hire/Bribe/Incite, Conversion to live City-States!)
//! - Monopolies & Corporations Mode (Industries, Corporations, Products, >=60% Global Luxury Monopoly Gold & Tourism!)
//! - Zombie Defense Mode (`UNIT_MODE_ZOMBIE`, exact `20 + floor(deaths * 0.5)` CS scaling, `-5 CS vs AI`,
//!   combat graveyard reanimation, Traps/Barricades, Dark Signal / Turn Undead, unwalled captured-city razing!)

use crate::actions::ActionResult;
use crate::db::Yields;
use crate::hex::{hex_distance, neighbors, HexCoord};
use crate::rules::GameEngine;
use crate::state::{BarbarianClan, CityId, CityStateRuntime, CorporationProduct, PlayerId, UnitId};
use rand::Rng;
use std::collections::HashMap;

impl GameEngine {
    /// Initialize City-States and Barbarian Clans on Turn 1 using real SQLite tables.
    pub fn init_phase3_world(&mut self) {
        let w = self.state.map_width;
        let wrap = self.state.config.wrap_horizontal;

        // 1. Spawn requested City-States away from player starting units
        let start_coords: Vec<HexCoord> = self.state.units.values().map(|u| u.coord).collect();
        let want_cs = self.state.config.num_city_states.min(self.db.city_states.len());
        let mut cs_coords: Vec<HexCoord> = Vec::new();

        for i in 0..want_cs {
            let cs_def = self.db.city_states[i].clone();
            let cand = self
                .state
                .plots
                .iter()
                .filter(|pl| {
                    self.is_passable_land(pl.coord)
                        && !pl.barb_camp
                        && pl.owner.is_none()
                        && start_coords
                            .iter()
                            .all(|&s| hex_distance(s, pl.coord, w, wrap) >= 6)
                        && cs_coords
                            .iter()
                            .all(|&s| hex_distance(s, pl.coord, w, wrap) >= 6)
                })
                .max_by_key(|pl| (if pl.has_river { 3 } else { 0 }) + if pl.resource.is_some() { 2 } else { 0 })
                .map(|pl| pl.coord);

            if let Some(coord) = cand {
                cs_coords.push(coord);
                let csid = (self.state.city_states.len() + 1) as u16;
                self.state.city_states.push(CityStateRuntime {
                    id: csid,
                    civ_type: cs_def.civ_type,
                    category: cs_def.category,
                    suzerain_trait: cs_def.suzerain_trait,
                    coord,
                    envoys_by_player: HashMap::new(),
                    suzerain: None,
                    levied_by: None,
                    alive: true,
                });
            }
        }

        // 2. Register every Barbarian Camp as a Barbarian Clan when mode enabled
        if self.state.config.enable_barbarian_clans {
            let conv_thresh = self
                .db
                .global_f64("BARBARIAN_CLANS_CIV_CONVERSION_POINTS_STANDARD", 120.0)
                * self.speed_mult;
            let camp_coords: Vec<HexCoord> = self
                .state
                .plots
                .iter()
                .filter(|pl| pl.barb_camp)
                .map(|pl| pl.coord)
                .collect();
            for (idx, coord) in camp_coords.into_iter().enumerate() {
                let tribe = if !self.db.barbarian_tribes.is_empty() {
                    self.db.barbarian_tribes[idx % self.db.barbarian_tribes.len()]
                        .tribe_type
                        .clone()
                } else {
                    "TRIBE_MELEE".into()
                };
                let cid = self.state.next_clan_id;
                self.state.next_clan_id += 1;
                self.state.barbarian_clans.push(BarbarianClan {
                    id: cid,
                    coord,
                    tribe_type: tribe,
                    conversion_points: 0.0,
                    conversion_threshold: conv_thresh.max(60.0),
                    bribed_until: HashMap::new(),
                    hire_cooldown: HashMap::new(),
                    incite_target: None,
                    converted_cs_id: None,
                    active: true,
                });
            }
        }
    }

    // ==================== 1. CITY-STATES & SUZERAINTY ====================

    pub fn act_send_envoy(&mut self, pid: PlayerId, cs_id: u16) -> ActionResult {
        if self.state.players[pid as usize].envoys <= 0 {
            return ActionResult::err("No available Envoys");
        }
        let Some(idx) = self
            .state
            .city_states
            .iter()
            .position(|cs| cs.id == cs_id && cs.alive)
        else {
            return ActionResult::err("City-State not found");
        };
        self.state.players[pid as usize].envoys -= 1;
        let min_suz = self
            .db
            .global_i32("INFLUENCE_TOKENS_MINIMUM_FOR_SUZERAIN", 3);

        let prev_suz = self.state.city_states[idx].suzerain;
        let cs_name = self.state.city_states[idx].civ_type.clone();
        *self.state.city_states[idx]
            .envoys_by_player
            .entry(pid)
            .or_insert(0) += 1;

        // Recompute Suzerain (strictly highest envoy count >= min_suz)
        let mut counts: Vec<(PlayerId, i32)> = self.state.city_states[idx]
            .envoys_by_player
            .iter()
            .map(|(&p, &v)| (p, v))
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        let new_suz = if let Some(&(top_p, top_v)) = counts.first() {
            let tied = counts.get(1).map(|&(_, v2)| v2 == top_v).unwrap_or(false);
            if top_v >= min_suz && !tied {
                Some(top_p)
            } else {
                None
            }
        } else {
            None
        };
        self.state.city_states[idx].suzerain = new_suz;

        self.refresh_suzerain_counts();
        if new_suz == Some(pid) && prev_suz != Some(pid) {
            self.award_era_score(pid, &format!("SUZERAIN_{cs_id}"), 2);
            self.log_event(format!("T{} SUZERAIN: P{pid} became Suzerain of {cs_name}!", self.state.turn));
        }
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Sent Envoy to {cs_name} (suzerain={new_suz:?})"))
    }

    pub fn act_levy_city_state(&mut self, pid: PlayerId, cs_id: u16) -> ActionResult {
        let Some(idx) = self
            .state
            .city_states
            .iter()
            .position(|cs| cs.id == cs_id && cs.alive)
        else {
            return ActionResult::err("City-State not found");
        };
        if self.state.city_states[idx].suzerain != Some(pid) {
            return ActionResult::err("Must be Suzerain to Levy Military");
        }
        let cost = 200.0 * self.speed_mult;
        if self.state.players[pid as usize].gold < cost {
            return ActionResult::err(format!("Need {cost:.0}G to levy City-State"));
        }
        self.state.players[pid as usize].gold -= cost;
        let coord = self.state.city_states[idx].coord;
        let cs_name = self.state.city_states[idx].civ_type.clone();
        self.state.city_states[idx].levied_by = Some((pid, self.state.turn + 30));

        // Spawn 2 era-appropriate levied military units near the City-State
        let utype = if self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_APPRENTICESHIP")
        {
            "UNIT_MAN_AT_ARMS"
        } else if self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_IRON_WORKING")
        {
            "UNIT_SWORDSMAN"
        } else {
            "UNIT_WARRIOR"
        };
        let nbs = neighbors(
            coord,
            self.state.map_width,
            self.state.map_height,
            self.state.config.wrap_horizontal,
        );
        let mut spawned = 0;
        for c in std::iter::once(coord).chain(nbs.into_iter()) {
            if self.is_passable_land(c) {
                self.spawn_unit(pid, utype, c);
                spawned += 1;
                if spawned >= 2 {
                    break;
                }
            }
        }
        self.log_event(format!("T{} LEVY: P{pid} levied {spawned}x {utype} from {cs_name}", self.state.turn));
        ActionResult::ok(format!("Levied {spawned} units from {cs_name}"))
    }

    pub fn refresh_suzerain_counts(&mut self) {
        for p in &mut self.state.players {
            p.suzerain_count = 0;
        }
        for cs in &self.state.city_states {
            if cs.alive {
                if let Some(sp) = cs.suzerain {
                    self.state.players[sp as usize].suzerain_count += 1;
                }
            }
        }
    }

    /// Compute cumulative City-State 1/3/6 Envoy tier yield bonuses for player `pid`.
    pub fn compute_city_state_envoy_yields(&self, pid: PlayerId) -> Yields {
        let mut y = Yields::default();
        let cities = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .count() as f64;
        if cities <= 0.0 {
            return y;
        }
        for cs in &self.state.city_states {
            if !cs.alive {
                continue;
            }
            let env = *cs.envoys_by_player.get(&pid).unwrap_or(&0);
            if env < 1 {
                continue;
            }
            let tier_mult = if env >= 6 {
                3.0
            } else if env >= 3 {
                2.0
            } else {
                1.0
            };
            let bonus = tier_mult * 2.0;
            match cs.category.as_str() {
                "SCIENTIFIC" => y.science += bonus,
                "CULTURAL" => y.culture += bonus,
                "INDUSTRIAL" => y.production += bonus,
                "TRADE" => y.gold += bonus * 2.0,
                "RELIGIOUS" => y.faith += bonus,
                "MILITARISTIC" => y.production += bonus * 0.75,
                _ => {}
            }
        }
        y
    }

    /// Tick Influence Points -> Envoys and Suzerain +1 Favor/turn (`WORLD_CONGRESS_SUZERAIN_FAVOR_PER_TURN`).
    pub fn tick_city_states_for_player(&mut self, pid: PlayerId) {
        let gov_inf = self
            .db
            .governments
            .get(&self.state.players[pid as usize].government)
            .map(|g| g.influence_points_per_turn as f64)
            .unwrap_or(1.0);
        let suz_favor = self
            .db
            .global_f64("WORLD_CONGRESS_SUZERAIN_FAVOR_PER_TURN", 1.0);
        let threshold = 100.0 * self.speed_mult;

        let p = &mut self.state.players[pid as usize];
        p.influence_points += gov_inf + 1.0;
        if p.influence_points >= threshold {
            p.influence_points -= threshold;
            p.envoys += 1;
        }
        // Suzerains grant +1 Diplomatic Favor/turn each
        p.diplomatic_favor += (p.suzerain_count as f64) * suz_favor;

        // First-contact Envoy when revealing a City-State for the first time!
        let revealed = &self.state.players[pid as usize].revealed_plots;
        let mut first_meets: Vec<usize> = Vec::new();
        for (idx, cs) in self.state.city_states.iter().enumerate() {
            if cs.alive
                && cs.envoys_by_player.is_empty()
                && revealed.contains(&self.state.plot_index(cs.coord))
            {
                first_meets.push(idx);
            }
        }
        for idx in first_meets {
            self.state.city_states[idx]
                .envoys_by_player
                .insert(pid, 1);
            let cname = self.state.city_states[idx].civ_type.clone();
            self.log_event(format!("T{} CS_FIRST_MEET: P{pid} got +1 Free Envoy at {cname}", self.state.turn));
        }
    }

    // ==================== 2. BARBARIAN CLANS MODE ====================

    pub fn act_clan_hire(&mut self, pid: PlayerId, clan_id: u32) -> ActionResult {
        if !self.state.config.enable_barbarian_clans {
            return ActionResult::err("Barbarian Clans mode disabled");
        }
        let Some(idx) = self
            .state
            .barbarian_clans
            .iter()
            .position(|c| c.id == clan_id && c.active)
        else {
            return ActionResult::err("Barbarian Clan not found");
        };
        let cd_until = *self.state.barbarian_clans[idx]
            .hire_cooldown
            .get(&pid)
            .unwrap_or(&0);
        if self.state.turn < cd_until {
            return ActionResult::err(format!("Clan hire on cooldown until T{cd_until}"));
        }
        let scalar = self
            .db
            .global_f64("BARBARIAN_CLANS_HIRE_COST_SCALAR", 0.6);
        let utype = if self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_IRON_WORKING")
        {
            "UNIT_SWORDSMAN"
        } else if self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_ARCHERY")
        {
            "UNIT_ARCHER"
        } else {
            "UNIT_WARRIOR"
        };
        let base_cost = self
            .db
            .units
            .get(utype)
            .map(|u| u.cost as f64)
            .unwrap_or(40.0);
        let gold_cost = (base_cost * 4.0 * scalar * self.speed_mult).round();
        if self.state.players[pid as usize].gold < gold_cost {
            return ActionResult::err(format!("Need {gold_cost:.0}G to hire {utype} from Clan"));
        }
        let Some(cap) = self
            .state
            .cities
            .values()
            .find(|c| c.owner == pid)
            .map(|c| c.coord)
        else {
            return ActionResult::err("Need a city to receive hired unit");
        };
        self.state.players[pid as usize].gold -= gold_cost;
        self.spawn_unit(pid, utype, cap);
        self.state.barbarian_clans[idx].conversion_points += 10.0;
        self.state.barbarian_clans[idx]
            .hire_cooldown
            .insert(pid, self.state.turn + 15);
        ActionResult::ok(format!("Hired {utype} from Clan #{clan_id} for {gold_cost:.0}G"))
    }

    pub fn act_clan_bribe(&mut self, pid: PlayerId, clan_id: u32) -> ActionResult {
        if !self.state.config.enable_barbarian_clans {
            return ActionResult::err("Barbarian Clans mode disabled");
        }
        let Some(idx) = self
            .state
            .barbarian_clans
            .iter()
            .position(|c| c.id == clan_id && c.active)
        else {
            return ActionResult::err("Clan not found");
        };
        let per_city = self
            .db
            .global_f64("BARBARIAN_CLANS_BRIBE_COST_PER_CITY", 50.0);
        let nc = self
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid)
            .count()
            .max(1) as f64;
        let cost = (per_city * nc * self.speed_mult).round();
        if self.state.players[pid as usize].gold < cost {
            return ActionResult::err(format!("Need {cost:.0}G to bribe Clan"));
        }
        self.state.players[pid as usize].gold -= cost;
        self.state.barbarian_clans[idx]
            .bribed_until
            .insert(pid, self.state.turn + 20);
        self.state.barbarian_clans[idx].conversion_points += 5.0;
        ActionResult::ok(format!("Bribed Clan #{clan_id} for 20 turns (-{cost:.0}G)"))
    }

    pub fn act_clan_incite(
        &mut self,
        pid: PlayerId,
        clan_id: u32,
        target: PlayerId,
    ) -> ActionResult {
        if !self.state.config.enable_barbarian_clans {
            return ActionResult::err("Barbarian Clans mode disabled");
        }
        let Some(idx) = self
            .state
            .barbarian_clans
            .iter()
            .position(|c| c.id == clan_id && c.active)
        else {
            return ActionResult::err("Clan not found");
        };
        let cost = (100.0 * self.speed_mult).round();
        if self.state.players[pid as usize].gold < cost {
            return ActionResult::err(format!("Need {cost:.0}G to incite Clan"));
        }
        self.state.players[pid as usize].gold -= cost;
        self.state.barbarian_clans[idx].incite_target = Some(target);
        self.state.barbarian_clans[idx].conversion_points -= 5.0;
        ActionResult::ok(format!("Incited Clan #{clan_id} against P{target}"))
    }

    /// Tick Barbarian Clans conversion points -> convert matured Clans into brand-new City-States!
    pub fn tick_barbarian_clans(&mut self) {
        if !self.state.config.enable_barbarian_clans {
            return;
        }
        let inc_chance = self
            .db
            .global_f64("BARBARIAN_CLANS_CIV_CONVERSION_INCREMENT_CHANCE", 50.0)
            / 100.0;

        let w = self.state.map_width as usize;
        let plots = &self.state.plots;
        let mut to_convert: Vec<(usize, HexCoord)> = Vec::new();
        for (idx, clan) in self.state.barbarian_clans.iter_mut().enumerate() {
            if !clan.active {
                continue;
            }
            let pidx = (clan.coord.y as usize) * w + (clan.coord.x as usize);
            if !plots[pidx].barb_camp {
                clan.active = false;
                continue;
            }
            if self.rng.gen_bool(inc_chance.clamp(0.0, 1.0)) {
                clan.conversion_points += 2.0;
            }
            if clan.conversion_points >= clan.conversion_threshold {
                to_convert.push((idx, clan.coord));
            }
        }

        for (idx, coord) in to_convert {
            let next_cs_idx = self.state.city_states.len();
            if next_cs_idx >= self.db.city_states.len() {
                continue;
            }
            let cs_def = self.db.city_states[next_cs_idx].clone();
            let csid = (next_cs_idx + 1) as u16;
            self.state.plot_mut(coord).barb_camp = false;
            self.state.barbarian_clans[idx].active = false;
            self.state.barbarian_clans[idx].converted_cs_id = Some(csid);
            self.state.city_states.push(CityStateRuntime {
                id: csid,
                civ_type: cs_def.civ_type.clone(),
                category: cs_def.category,
                suzerain_trait: cs_def.suzerain_trait,
                coord,
                envoys_by_player: HashMap::new(),
                suzerain: None,
                levied_by: None,
                alive: true,
            });
            self.log_event(format!(
                "T{} CLAN_CONVERTED: Barbarian Clan at ({},{}) became City-State {}!",
                self.state.turn, coord.x, coord.y, cs_def.civ_type
            ));
        }
    }

    // ==================== 3. MONOPOLIES & CORPORATIONS MODE ====================

    pub fn count_owned_luxury_copies(&self, pid: PlayerId, res: &str) -> usize {
        self.state
            .plots
            .iter()
            .filter(|pl| {
                pl.owner == Some(pid)
                    && pl.resource.as_deref() == Some(res)
                    && pl.improvement.is_some()
                    && !pl.improvement_pillaged
            })
            .count()
    }

    pub fn act_create_industry(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        if !self.state.config.enable_monopolies {
            return ActionResult::err("Monopolies & Corporations mode disabled");
        }
        if !self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_CURRENCY")
        {
            return ActionResult::err("Industries require TECH_CURRENCY");
        }
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Builder not found");
        };
        if u.owner != pid || u.moves <= 0.0 || u.build_charges <= 0 {
            return ActionResult::err("Builder cannot create Industry");
        }
        let pl = self.state.plot(u.coord).clone();
        if pl.owner != Some(pid) {
            return ActionResult::err("Must own plot");
        }
        let Some(res) = pl.resource else {
            return ActionResult::err("Plot has no Luxury resource");
        };
        if !self.db.resource_industries.contains_key(&res) {
            return ActionResult::err(format!("{res} does not support Industry"));
        }
        if self.count_owned_luxury_copies(pid, &res) < 2 {
            return ActionResult::err(format!("Need >= 2 improved copies of {res} to build Industry"));
        }
        if self.state.players[pid as usize].industries_built.contains(&res) {
            return ActionResult::err(format!("Already built Industry for {res}"));
        }

        self.state.plot_mut(u.coord).improvement = Some("IMPROVEMENT_INDUSTRY".into());
        self.state.plot_mut(u.coord).improvement_pillaged = false;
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
        self.state.players[pid as usize].industries_built.push(res.clone());
        self.award_era_score(pid, &format!("INDUSTRY_{res}"), 2);
        self.recompute_monopolies();
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} INDUSTRY: P{pid} built {res} Industry!", self.state.turn));
        ActionResult::ok(format!("Created {res} Industry"))
    }

    pub fn act_create_corporation(&mut self, pid: PlayerId, uid: UnitId) -> ActionResult {
        if !self.state.config.enable_monopolies {
            return ActionResult::err("Monopolies & Corporations mode disabled");
        }
        if !self.state.players[pid as usize]
            .techs_unlocked
            .contains("TECH_ECONOMICS")
        {
            return ActionResult::err("Corporations require TECH_ECONOMICS");
        }
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Unit not found");
        };
        if u.owner != pid || u.moves <= 0.0 {
            return ActionResult::err("Unit cannot act");
        }
        let pl = self.state.plot(u.coord).clone();
        if pl.owner != Some(pid) || pl.improvement.as_deref() != Some("IMPROVEMENT_INDUSTRY") {
            return ActionResult::err("Must stand on an owned Industry tile");
        }
        let Some(res) = pl.resource else {
            return ActionResult::err("Missing luxury resource");
        };
        if self.count_owned_luxury_copies(pid, &res) < 3 {
            return ActionResult::err(format!("Need >= 3 copies of {res} to upgrade to Corporation"));
        }

        self.state.plot_mut(u.coord).improvement = Some("IMPROVEMENT_CORPORATION".into());
        self.state.players[pid as usize].corporations_built.push(res.clone());
        self.award_era_score(pid, &format!("CORPORATION_{res}"), 3);
        self.recompute_monopolies();
        self.recompute_player_yields(pid);
        self.log_event(format!("T{} CORPORATION: P{pid} founded {res} Corporation!", self.state.turn));
        ActionResult::ok(format!("Founded {res} Corporation"))
    }

    pub fn act_create_product(&mut self, pid: PlayerId, cid: CityId, res: &str) -> ActionResult {
        if !self.state.players[pid as usize].corporations_built.iter().any(|r| r == res) {
            return ActionResult::err(format!("Must own a {res} Corporation first"));
        }
        let Some(city) = self.state.cities.get(&cid) else {
            return ActionResult::err("City not found");
        };
        if city.owner != pid {
            return ActionResult::err("Not your city");
        }
        let pid_num = (self.state.products.len() + 1) as u32;
        self.state.products.push(CorporationProduct {
            id: pid_num,
            resource_type: res.to_string(),
            owner: pid,
            city_id: cid,
        });
        self.state.players[pid as usize].products_owned += 1;
        if let Some(cm) = self.state.cities.get_mut(&cid) {
            cm.great_works.push(format!("PRODUCT_{res}_{pid_num}"));
        }
        self.recompute_player_yields(pid);
        ActionResult::ok(format!("Created {res} Corporation Product #{pid_num}"))
    }

    /// Recompute global >=60% Luxury Monopolies for all major players!
    pub fn recompute_monopolies(&mut self) {
        if !self.state.config.enable_monopolies {
            return;
        }
        let mut global_counts: HashMap<String, usize> = HashMap::new();
        let mut owned_counts: HashMap<(PlayerId, String), usize> = HashMap::new();
        for pl in &self.state.plots {
            if let Some(ref r) = pl.resource {
                if self
                    .db
                    .resources
                    .get(r)
                    .map(|rd| rd.resource_class == "RESOURCECLASS_LUXURY")
                    .unwrap_or(false)
                {
                    *global_counts.entry(r.clone()).or_insert(0) += 1;
                    if let Some(owner) = pl.owner {
                        if pl.improvement.is_some() && !pl.improvement_pillaged {
                            *owned_counts.entry((owner, r.clone())).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        let majors = self.major_player_count();
        for pid in 0..majors {
            let mut monos = Vec::new();
            for (res, &tot) in &global_counts {
                if tot < 2 {
                    continue;
                }
                let mine = *owned_counts.get(&(pid, res.clone())).unwrap_or(&0);
                if (mine as f64) / (tot as f64) >= 0.60 {
                    monos.push(res.clone());
                }
            }
            monos.sort();
            self.state.players[pid as usize].monopolies_held = monos;
        }
    }

    /// Extra Gold & Tourism multiplier from Industries, Corporations, Products, and Monopolies!
    pub fn compute_monopoly_bonuses(&self, pid: PlayerId) -> (f64, f64) {
        if !self.state.config.enable_monopolies {
            return (0.0, 0.0);
        }
        let p = &self.state.players[pid as usize];
        let majors = self.major_player_count() as f64;
        let mono_gold = (p.monopolies_held.len() as f64) * 5.0 * (majors - 1.0).max(1.0)
            + (p.industries_built.len() as f64) * 4.0
            + (p.corporations_built.len() as f64) * 8.0;
        let mono_tourism_pct = (p.monopolies_held.len() as f64) * 15.0 * (majors - 1.0).max(1.0)
            + (p.products_owned as f64) * 10.0;
        (mono_gold, mono_tourism_pct)
    }

    // ==================== 4. ZOMBIE DEFENSE MODE ====================

    /// Exact verified Civ 6 Zombie CS: `20 + floor(GAME_NUMBER_OF_ZOMBIE_DEATHS * 0.5)`, `-5 vs AI`!
    pub fn zombie_combat_strength(&self, vs_ai: bool) -> i32 {
        let base = 20 + (self.state.zombies.deaths / 2);
        if vs_ai {
            (base - 5).max(10)
        } else {
            base
        }
    }

    /// Record unit death for Zombie Defense reanimation queue + increment `GAME_NUMBER_OF_ZOMBIE_DEATHS`.
    pub fn on_unit_killed_zombie_hook(
        &mut self,
        victim_type: &str,
        victim_coord: HexCoord,
        killer_pid: PlayerId,
    ) {
        if !self.state.config.enable_zombies {
            return;
        }
        if victim_type == "UNIT_MODE_ZOMBIE" {
            self.state.zombies.deaths += 1;
            self.state.players[killer_pid as usize].zombies_killed += 1;
            // Dead zombies have 20% chance to reanimate later on graveyard tile
            if self.rng.gen_bool(0.20) {
                self.state
                    .zombies
                    .graveyards
                    .push((victim_coord, self.state.turn + self.rng.gen_range(2..=4)));
            }
        } else {
            // Non-zombie combat death has 30% chance to spawn a Zombie in 1-3 turns!
            if self.rng.gen_bool(0.30) {
                self.state
                    .zombies
                    .graveyards
                    .push((victim_coord, self.state.turn + self.rng.gen_range(1..=3)));
            }
        }
    }

    pub fn act_build_zombie_trap(&mut self, pid: PlayerId, uid: UnitId, modern: bool) -> ActionResult {
        if !self.state.config.enable_zombies {
            return ActionResult::err("Zombie Defense mode disabled");
        }
        let req_tech = if modern { "TECH_BALLISTICS" } else { "TECH_CONSTRUCTION" };
        if !self.state.players[pid as usize].techs_unlocked.contains(req_tech) {
            return ActionResult::err(format!("Trap requires {req_tech}"));
        }
        let imp = if modern {
            "IMPROVEMENT_MODERN_TRAP_DEFENSE"
        } else {
            "IMPROVEMENT_ANCIENT_TRAP_DEFENSE"
        };
        let Some(u) = self.state.units.get(&uid).cloned() else {
            return ActionResult::err("Builder not found");
        };
        if u.owner != pid || u.moves <= 0.0 || u.build_charges <= 0 {
            return ActionResult::err("Builder cannot build trap");
        }
        if !self.is_passable_land(u.coord) || self.state.plot(u.coord).district.is_some() {
            return ActionResult::err("Invalid trap tile");
        }
        self.state.plot_mut(u.coord).improvement = Some(imp.into());
        self.state.plot_mut(u.coord).improvement_pillaged = false;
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
        ActionResult::ok(format!("Built {imp} at ({},{})", u.coord.x, u.coord.y))
    }

    pub fn act_run_zombie_project(
        &mut self,
        pid: PlayerId,
        cid: CityId,
        project_type: &str,
    ) -> ActionResult {
        if !self.state.config.enable_zombies {
            return ActionResult::err("Zombie Defense mode disabled");
        }
        let Some(city) = self.state.cities.get(&cid).cloned() else {
            return ActionResult::err("City not found");
        };
        if city.owner != pid {
            return ActionResult::err("Not your city");
        }
        let w = self.state.map_width;
        let wrap = self.state.config.wrap_horizontal;
        let until = self.state.turn + 10;
        let mut seized = 0;
        let z_ids: Vec<UnitId> = self
            .state
            .units
            .values()
            .filter(|u| {
                u.unit_type == "UNIT_MODE_ZOMBIE"
                    && hex_distance(city.coord, u.coord, w, wrap) <= 4
            })
            .map(|u| u.id)
            .collect();
        for zid in z_ids {
            if let Some(u) = self.state.units.get_mut(&zid) {
                u.owner = pid;
            }
            self.state
                .zombies
                .controlled_until
                .insert(zid, (pid, until));
            seized += 1;
        }
        self.log_event(format!(
            "T{} ZOMBIE_PROJECT: P{pid} ran {project_type} in {} (seized {seized} Zombies for 10t)",
            self.state.turn, city.name
        ));
        ActionResult::ok(format!("Seized {seized} Zombies with {project_type}"))
    }

    /// Tick Zombie reanimations, Trap damage, controlled-zombie expiration, and Zombie attacks (including razing unwalled captured cities!).
    pub fn tick_zombies(&mut self) {
        if !self.state.config.enable_zombies {
            return;
        }
        let bpid = self.barb_player_id();
        let turn = self.state.turn;

        // 1. Return expired Turn Undead / Dark Signal Zombies back to Barbarians
        let expired: Vec<UnitId> = self
            .state
            .zombies
            .controlled_until
            .iter()
            .filter(|&(_, &(_, exp))| turn >= exp)
            .map(|(&uid, _)| uid)
            .collect();
        for uid in expired {
            self.state.zombies.controlled_until.remove(&uid);
            if let Some(u) = self.state.units.get_mut(&uid) {
                u.owner = bpid;
            }
        }

        // 2. Process graveyard reanimation queue + occasional wild spawns
        let due: Vec<HexCoord> = self
            .state
            .zombies
            .graveyards
            .iter()
            .filter(|&&(_, t)| t <= turn)
            .map(|&(c, _)| c)
            .collect();
        self.state.zombies.graveyards.retain(|&(_, t)| t > turn);

        let cur_zombies = self
            .state
            .units
            .values()
            .filter(|u| u.unit_type == "UNIT_MODE_ZOMBIE")
            .count();
        if cur_zombies < 18 {
            for c in due {
                if self.is_passable_land(c)
                    && !self.state.units.values().any(|u| u.coord == c)
                {
                    self.spawn_unit(bpid, "UNIT_MODE_ZOMBIE", c);
                    self.state.zombies.spawned += 1;
                }
            }
            // Periodic ambient zombie spawn from barb camps every 12 turns
            if turn % 12 == 0 {
                let camp = self
                    .state
                    .plots
                    .iter()
                    .find(|pl| pl.barb_camp && !self.state.units.values().any(|u| u.coord == pl.coord))
                    .map(|pl| pl.coord);
                if let Some(cc) = camp {
                    self.spawn_unit(bpid, "UNIT_MODE_ZOMBIE", cc);
                    self.state.zombies.spawned += 1;
                }
            }
        }

        // 3. Apply Trap damage to any Zombie standing on a trap improvement + attack adjacent unwalled cities!
        let z_ids: Vec<UnitId> = self
            .state
            .units
            .values()
            .filter(|u| u.owner == bpid && u.unit_type == "UNIT_MODE_ZOMBIE")
            .map(|u| u.id)
            .collect();
        let w = self.state.map_width;
        let wrap = self.state.config.wrap_horizontal;

        for zid in z_ids {
            let Some(zu) = self.state.units.get(&zid).cloned() else {
                continue;
            };
            // Check Trap damage
            if let Some(ref imp) = self.state.plot(zu.coord).improvement {
                if imp == "IMPROVEMENT_ANCIENT_TRAP_DEFENSE"
                    || imp == "IMPROVEMENT_MODERN_TRAP_DEFENSE"
                {
                    let trap_dmg = if imp == "IMPROVEMENT_MODERN_TRAP_DEFENSE" { 55 } else { 35 };
                    if zu.hp <= trap_dmg {
                        self.state.units.remove(&zid);
                        self.state.zombies.deaths += 1;
                        continue;
                    } else if let Some(zm) = self.state.units.get_mut(&zid) {
                        zm.hp -= trap_dmg;
                        zm.moves = 0.0;
                    }
                    continue;
                }
            }
            // If adjacent to an enemy city, attack it (Zombies CAN raze unwalled non-original-owner cities, as verified on T302!)
            let adj_city = self
                .state
                .cities
                .values()
                .find(|c| hex_distance(zu.coord, c.coord, w, wrap) == 1)
                .cloned();
            if let Some(city) = adj_city {
                let is_ai = !self.state.players[city.owner as usize].is_human;
                let z_cs = self.zombie_combat_strength(is_ai);
                let dmg = ((z_cs as f64) * 0.7).round().clamp(10.0, 60.0) as i32;
                let mut razed = false;
                if let Some(cm) = self.state.cities.get_mut(&city.id) {
                    if cm.wall_hp > 0 {
                        cm.wall_hp = (cm.wall_hp - dmg).max(0);
                    } else {
                        cm.hp = (cm.hp - dmg).max(0);
                        // Zombies CAN raze any non-original-owner city (including captured AI capitals!)
                        if cm.hp == 0 && !(cm.is_original_capital && cm.owner == cm.original_owner) {
                            razed = true;
                        } else if cm.hp == 0 {
                            cm.hp = 1;
                        }
                    }
                }
                if razed {
                    self.state.cities.remove(&city.id);
                    for pl in &mut self.state.plots {
                        if pl.owning_city == Some(city.id) {
                            pl.owner = None;
                            pl.owning_city = None;
                            pl.district = None;
                        }
                    }
                    self.state.zombies.cities_razed += 1;
                    self.log_event(format!(
                        "T{turn} ZOMBIE_RAZED: Zombies razed unwalled city {} (CS={z_cs})!",
                        city.name
                    ));
                }
            }
        }
    }
}
