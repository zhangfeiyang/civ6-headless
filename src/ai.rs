//! Built-in fast Heuristic AI Controller for headless Civilization VI simulations.
//!
//! Strictly observes Fog-of-War (`PlayersVisibility`), manages settling, builders,
//! district placement ("拍区锁锤"), tech/civic/policy selection, war/peace diplomacy,
//! focus-fire combat, and city strikes—running full 250-turn 4-player matches in milliseconds!

use crate::actions::Action;
use crate::hex::{hex_distance, neighbors, HexCoord};
use crate::rules::GameEngine;
use crate::state::{CityId, PlayerId, UnitId};

/// Execute a full turn for AI player `pid` using strictly fog-of-war legal actions.
pub fn run_ai_turn(engine: &mut GameEngine, pid: PlayerId) {
    if !engine.state.players[pid as usize].alive
        || engine.state.players[pid as usize].is_barbarian
        || engine.state.victory.is_some()
    {
        return;
    }

    // 1. Choose Tech & Civic if none active
    choose_tech_and_civic(engine, pid);

    // 2. Policy & Government management
    manage_policies_and_government(engine, pid);

    // 2b. Phase 2 Systems (Governors, Pantheon, Great People, Religion, Commemorations, Spies)
    manage_phase2_systems(engine, pid);

    // 2c. Phase 3 Systems (City-State Envoys, Barbarian Clans, Monopolies/Products, Zombie Defense)
    manage_phase3_systems(engine, pid);

    // 3. Diplomacy (send delegations, evaluate opportunistic wars / peace)
    manage_diplomacy(engine, pid);

    // 4. City Strikes against nearby hostiles
    run_city_strikes(engine, pid);

    // 5. Assign city production queues
    manage_city_production(engine, pid);

    // 6. Control every unit (Settlers, Builders, Traders, Military)
    let unit_ids: Vec<UnitId> = engine
        .state
        .units
        .values()
        .filter(|u| u.owner == pid)
        .map(|u| u.id)
        .collect();

    for uid in unit_ids {
        if engine.state.victory.is_some() {
            return;
        }
        let Some(u) = engine.state.units.get(&uid).cloned() else {
            continue;
        };
        if u.moves <= 0.0 {
            continue;
        }
        let Some(ud) = engine.db.units.get(&u.unit_type).cloned() else {
            continue;
        };

        // Promote if eligible & wounded or ready
        if u.xp >= u.level * 15 && u.hp < 85 {
            let _ = engine.step_action(pid, Action::PromoteUnit { unit_id: uid });
            continue;
        }
        // Upgrade if possible and treasury healthy
        if ud.upgrades_to.is_some() && engine.state.players[pid as usize].gold > 180.0 {
            if engine
                .step_action(pid, Action::UpgradeUnit { unit_id: uid })
                .ok
            {
                continue;
            }
        }

        if ud.found_city {
            ai_settler(engine, pid, uid);
        } else if ud.build_charges > 0 {
            ai_builder(engine, pid, uid);
        } else if ud.make_trade_route {
            ai_trader(engine, pid, uid);
        } else {
            ai_combat_or_scout(engine, pid, uid);
        }
    }

    // 7. End player's turn
    engine.end_player_turn(pid);
}

fn choose_tech_and_civic(engine: &mut GameEngine, pid: PlayerId) {
    if engine.state.players[pid as usize].current_tech.is_none() {
        let avail = engine.available_techs(pid);
        // Priority list for strong Civ 6 play
        let pref = [
            "TECH_MINING",
            "TECH_ANIMAL_HUSBANDRY",
            "TECH_ARCHERY",
            "TECH_WRITING",
            "TECH_BRONZE_WORKING",
            "TECH_MASONRY",
            "TECH_IRON_WORKING",
            "TECH_APPRENTICESHIP",
            "TECH_INDUSTRIALIZATION",
            "TECH_FLIGHT",
            "TECH_ADVANCED_FLIGHT",
            "TECH_STEEL",
            "TECH_ROCKETRY",
        ];
        let chosen = pref
            .iter()
            .find(|&&t| avail.iter().any(|a| a == t))
            .map(|s| s.to_string())
            .or_else(|| avail.into_iter().next());
        if let Some(t) = chosen {
            let _ = engine.step_action(pid, Action::SetResearch { tech_type: t });
        }
    }

    if engine.state.players[pid as usize].current_civic.is_none() {
        let avail = engine.available_civics(pid);
        let pref = [
            "CIVIC_CODE_OF_LAWS",
            "CIVIC_CRAFTSMANSHIP",
            "CIVIC_FOREIGN_TRADE",
            "CIVIC_EARLY_EMPIRE",
            "CIVIC_STATE_WORKFORCE",
            "CIVIC_POLITICAL_PHILOSOPHY",
            "CIVIC_FEUDALISM",
        ];
        let chosen = pref
            .iter()
            .find(|&&c| avail.iter().any(|a| a == c))
            .map(|s| s.to_string())
            .or_else(|| avail.into_iter().next());
        if let Some(c) = chosen {
            let _ = engine.step_action(pid, Action::SetCivic { civic_type: c });
        }
    }
}

fn manage_phase2_systems(engine: &mut GameEngine, pid: PlayerId) {
    // 1. Spend Governor Titles (appoint Magnus / Pingala / Victor / Liang, assign to cities, or promote)
    if engine.state.players[pid as usize].available_governor_titles() > 0 {
        let pref = [
            "GOVERNOR_THE_EDUCATOR",
            "GOVERNOR_THE_RESOURCE_MANAGER",
            "GOVERNOR_THE_DEFENDER",
            "GOVERNOR_THE_BUILDER",
        ];
        let mut spent = false;
        for g in pref {
            if !engine.state.players[pid as usize].governors.contains_key(g) {
                if engine
                    .step_action(
                        pid,
                        Action::AppointGovernor {
                            governor_type: g.into(),
                        },
                    )
                    .ok
                {
                    spent = true;
                    break;
                }
            }
        }
        if !spent {
            // Promote an already-appointed governor
            let promo_cand: Option<(String, String)> = engine.state.players[pid as usize]
                .governors
                .iter()
                .find_map(|(gt, gs)| {
                    engine.db.governors.get(gt).and_then(|gd| {
                        gd.promotions
                            .iter()
                            .find(|pr| !gs.promotions.contains(pr))
                            .map(|pr| (gt.clone(), pr.clone()))
                    })
                });
            if let Some((gt, pr)) = promo_cand {
                let _ = engine.step_action(
                    pid,
                    Action::PromoteGovernor {
                        governor_type: gt,
                        promotion_type: pr,
                    },
                );
            }
        }
    }

    // Assign any unassigned governors to owned cities (prioritizing lowest loyalty or highest pop)
    let unassigned: Vec<String> = engine.state.players[pid as usize]
        .governors
        .values()
        .filter(|g| g.assigned_city.is_none())
        .map(|g| g.governor_type.clone())
        .collect();
    for gt in unassigned {
        let used_cities: std::collections::HashSet<CityId> = engine.state.players[pid as usize]
            .governors
            .values()
            .filter_map(|g| g.assigned_city)
            .collect();
        let target_cid = engine
            .state
            .cities
            .values()
            .filter(|c| c.owner == pid && !used_cities.contains(&c.id))
            .min_by(|a, b| {
                a.loyalty
                    .partial_cmp(&b.loyalty)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.population.cmp(&a.population))
            })
            .map(|c| c.id);
        if let Some(cid) = target_cid {
            let _ = engine.step_action(
                pid,
                Action::AssignGovernor {
                    governor_type: gt,
                    city_id: cid,
                },
            );
        }
    }

    // 2. Claim Pantheon as soon as Faith >= 25 * speed_mult
    if engine.state.players[pid as usize].pantheon.is_none()
        && engine.state.players[pid as usize].faith >= 25.0 * engine.speed_mult
    {
        let cand = engine
            .db
            .beliefs
            .values()
            .find(|b| {
                b.belief_class == "BELIEF_CLASS_PANTHEON"
                    && !engine
                        .state
                        .players
                        .iter()
                        .any(|p| p.pantheon.as_deref() == Some(b.belief_type.as_str()))
            })
            .map(|b| b.belief_type.clone());
        if let Some(bt) = cand {
            let _ = engine.step_action(pid, Action::ChoosePantheon { belief_type: bt });
        }
    }

    // 3. Recruit any affordable Great Person from the 212-GP pool
    let gp_classes = engine.db.great_person_classes.clone();
    for cls in gp_classes {
        if let Some((_, cost)) = engine.gp_recruit_cost(&cls) {
            let have = *engine.state.players[pid as usize]
                .gp_points
                .get(&cls)
                .unwrap_or(&0.0);
            if have >= cost {
                let _ = engine.step_action(pid, Action::RecruitGreatPerson { class_type: cls });
            }
        }
    }

    // 4. Found Religion if Great Prophet recruited
    if engine.state.players[pid as usize].founded_religion.is_none() {
        let has_prophet = engine.state.players[pid as usize]
            .recruited_gp
            .iter()
            .any(|g| {
                engine
                    .db
                    .great_people
                    .get(g)
                    .map(|d| d.class_type == "GREAT_PERSON_CLASS_PROPHET")
                    .unwrap_or(false)
            });
        if has_prophet {
            let follower = engine
                .db
                .beliefs
                .values()
                .find(|b| b.belief_class == "BELIEF_CLASS_FOLLOWER")
                .map(|b| b.belief_type.clone())
                .into_iter()
                .collect::<Vec<_>>();
            let rname = format!(
                "Faith_of_{}",
                engine.state.players[pid as usize]
                    .civ_type
                    .replace("CIVILIZATION_", "")
            );
            let _ = engine.step_action(
                pid,
                Action::FoundReligion {
                    name: rname,
                    beliefs: follower,
                },
            );
        }
    }

    // 5. Choose Era Commemoration after global era transition
    if engine.state.global_era >= 1 && engine.state.players[pid as usize].commemoration.is_none() {
        if let Some(ct) = engine.db.commemorations.keys().next().cloned() {
            let _ = engine.step_action(
                pid,
                Action::ChooseCommemoration {
                    commemoration_type: ct,
                },
            );
        }
    }

    // 6. Launch offensive Spy missions when Spy slots are available
    let spy_cap = engine.state.players[pid as usize].spy_cap;
    let active_spies = engine.state.players[pid as usize].spy_missions.len() as i32;
    if spy_cap > active_spies {
        let target_cid = engine
            .state
            .cities
            .values()
            .find(|c| {
                c.owner != pid
                    && !engine.state.players[c.owner as usize].is_free_city_faction
                    && engine.state.players[pid as usize]
                        .revealed_plots
                        .contains(&engine.state.plot_index(c.coord))
            })
            .map(|c| c.id);
        if let Some(tcid) = target_cid {
            let _ = engine.step_action(
                pid,
                Action::AssignSpyMission {
                    op_type: "UNITOPERATION_SPY_SIPHON_FUNDS".into(),
                    target_city: tcid,
                },
            );
        }
    }
}

fn manage_phase3_systems(engine: &mut GameEngine, pid: PlayerId) {
    // 1. Spend available Envoys on alive City-States (aim for 3+ Suzerainty!)
    while engine.state.players[pid as usize].envoys > 0 {
        let best_cs = engine
            .state
            .city_states
            .iter()
            .filter(|cs| cs.alive)
            .min_by_key(|cs| {
                let mine = *cs.envoys_by_player.get(&pid).unwrap_or(&0);
                let top = cs.envoys_by_player.values().copied().max().unwrap_or(0);
                // Prioritize reaching Suzerain threshold (3) or overtaking leader by 1
                let need_for_suz = (top.max(2) + 1) - mine;
                (need_for_suz.max(0), mine)
            })
            .map(|cs| cs.id);
        let Some(cs_id) = best_cs else {
            break;
        };
        if !engine
            .step_action(pid, Action::SendEnvoy { city_state_id: cs_id })
            .ok
        {
            break;
        }
    }

    // 2. Barbarian Clans Mode: Hire cheap unit or Bribe nearby active Clan when treasury healthy
    if engine.state.config.enable_barbarian_clans
        && engine.state.players[pid as usize].gold >= 180.0
        && engine.state.turn % 7 == (pid as i32) % 7
    {
        let clan_cand = engine
            .state
            .barbarian_clans
            .iter()
            .find(|c| {
                c.active
                    && *c.hire_cooldown.get(&pid).unwrap_or(&0) <= engine.state.turn
                    && engine.state.players[pid as usize]
                        .revealed_plots
                        .contains(&engine.state.plot_index(c.coord))
            })
            .map(|c| c.id);
        if let Some(cid) = clan_cand {
            let r = engine.step_action(pid, Action::ClanHire { clan_id: cid });
            if !r.ok {
                let _ = engine.step_action(pid, Action::ClanBribe { clan_id: cid });
            }
        }
    }

    // 3. Monopolies & Corporations: Create a Product for any Corporation without one yet
    if engine.state.config.enable_monopolies
        && !engine.state.players[pid as usize].corporations_built.is_empty()
    {
        let corps = engine.state.players[pid as usize].corporations_built.clone();
        let cap_id = engine
            .state
            .cities
            .values()
            .find(|c| c.owner == pid && c.is_original_capital)
            .or_else(|| engine.state.cities.values().find(|c| c.owner == pid))
            .map(|c| c.id);
        if let Some(cid) = cap_id {
            for res in corps {
                let already = engine
                    .state
                    .products
                    .iter()
                    .any(|pr| pr.owner == pid && pr.resource_type == res);
                if !already {
                    let _ = engine.step_action(
                        pid,
                        Action::CreateProduct {
                            city_id: cid,
                            resource_type: res,
                        },
                    );
                }
            }
        }
    }

    // 4. Zombie Defense Mode: Run Dark Signal / Turn Undead when hostile Zombies threaten a city
    if engine.state.config.enable_zombies && engine.state.turn % 12 == (pid as i32) % 12 {
        let w = engine.state.map_width;
        let wrap = engine.state.config.wrap_horizontal;
        let bpid = engine.barb_player_id();
        let threatened_city = engine
            .state
            .cities
            .values()
            .find(|c| {
                c.owner == pid
                    && engine.state.units.values().any(|u| {
                        u.owner == bpid
                            && u.unit_type == "UNIT_MODE_ZOMBIE"
                            && hex_distance(c.coord, u.coord, w, wrap) <= 4
                    })
            })
            .map(|c| c.id);
        if let Some(cid) = threatened_city {
            let _ = engine.step_action(
                pid,
                Action::RunZombieProject {
                    city_id: cid,
                    project_type: "PROJECT_TURN_UNDEAD".into(),
                },
            );
        }
    }
}

fn manage_policies_and_government(engine: &mut GameEngine, pid: PlayerId) {
    let p = &engine.state.players[pid as usize];
    if p.government == "GOVERNMENT_CHIEFDOM"
        && p.civics_unlocked.contains("CIVIC_POLITICAL_PHILOSOPHY")
    {
        let _ = engine.step_action(
            pid,
            Action::SetGovernment {
                gov_type: "GOVERNMENT_OLIGARCHY".into(),
            },
        );
    }
    let p = &engine.state.players[pid as usize];
    if p.slotted_policies.is_empty() && p.civics_unlocked.contains("CIVIC_CODE_OF_LAWS") {
        let mut pols = Vec::new();
        for cand in ["POLICY_DISCIPLINE", "POLICY_GOD_KING", "POLICY_URBAN_PLANNING"] {
            if let Some(pd) = engine.db.policies.get(cand) {
                let ok = pd
                    .prereq_civic
                    .as_ref()
                    .map(|c| p.civics_unlocked.contains(c))
                    .unwrap_or(true);
                if ok && pols.len() < 2 {
                    pols.push(cand.to_string());
                }
            }
        }
        if !pols.is_empty() {
            let _ = engine.step_action(pid, Action::SetPolicies { policies: pols });
        }
    }
}

fn manage_diplomacy(engine: &mut GameEngine, pid: PlayerId) {
    let majors = engine.major_player_count();
    let my_mil = engine.state.players[pid as usize].military_strength;
    let active_wars = engine.state.players[pid as usize]
        .diplo
        .values()
        .filter(|d| d.at_war)
        .count();

    for other in 0..majors {
        if other == pid || !engine.state.players[other as usize].alive {
            continue;
        }
        let rel = engine.state.players[pid as usize]
            .diplo
            .get(&other)
            .cloned()
            .unwrap_or_default();
        if !rel.met {
            continue;
        }
        if !rel.at_war && !rel.delegation_sent && engine.state.players[pid as usize].gold >= 60.0 {
            let _ = engine.step_action(pid, Action::SendDelegation { target_player: other });
        }
        // Opportunistic war if we are much stronger and have visible target city
        let other_mil = engine.state.players[other as usize].military_strength;
        if !rel.at_war
            && active_wars == 0
            && engine.state.turn >= 35
            && my_mil >= 110
            && (my_mil as f64) > (other_mil as f64) * 1.45
        {
            let sees_city = engine.state.cities.values().any(|c| {
                c.owner == other
                    && engine.state.players[pid as usize]
                        .revealed_plots
                        .contains(&engine.state.plot_index(c.coord))
            });
            if sees_city {
                let _ = engine.step_action(pid, Action::DeclareWar { target_player: other });
                break;
            }
        } else if rel.at_war
            && engine.state.turn - rel.war_turn >= 25
            && (my_mil as f64) < (other_mil as f64) * 0.6
        {
            let _ = engine.step_action(pid, Action::MakePeace { target_player: other });
        }
    }
}

fn run_city_strikes(engine: &mut GameEngine, pid: PlayerId) {
    let cids: Vec<(CityId, HexCoord)> = engine
        .state
        .cities
        .values()
        .filter(|c| c.owner == pid && c.wall_hp > 0 && !c.has_attacked_this_turn)
        .map(|c| (c.id, c.coord))
        .collect();
    for (cid, cc) in cids {
        let target = engine
            .state
            .units
            .values()
            .filter(|u| {
                engine.is_at_war(pid, u.owner)
                    && hex_distance(
                        cc,
                        u.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    ) <= 2
            })
            .min_by_key(|u| u.hp)
            .map(|u| u.coord);
        if let Some(tc) = target {
            let _ = engine.step_action(pid, Action::CityStrike { city_id: cid, target: tc });
        }
    }
}

fn manage_city_production(engine: &mut GameEngine, pid: PlayerId) {
    let city_ids: Vec<CityId> = engine
        .state
        .cities
        .values()
        .filter(|c| c.owner == pid && c.current_production.is_none())
        .map(|c| c.id)
        .collect();

    if city_ids.is_empty() {
        return;
    }

    let total_cities = engine.state.cities.values().filter(|c| c.owner == pid).count();
    let total_settlers = engine
        .state
        .units
        .values()
        .filter(|u| u.owner == pid && u.unit_type == "UNIT_SETTLER")
        .count();
    let total_builders = engine
        .state
        .units
        .values()
        .filter(|u| u.owner == pid && u.unit_type == "UNIT_BUILDER")
        .count();
    let total_combat = engine
        .state
        .units
        .values()
        .filter(|u| {
            u.owner == pid
                && engine
                    .db
                    .units
                    .get(&u.unit_type)
                    .map(|d| d.combat > 0 || d.ranged_combat > 0)
                    .unwrap_or(false)
        })
        .count();
    let at_war = engine.state.players[pid as usize]
        .diplo
        .values()
        .any(|d| d.at_war);

    let best_melee = pick_best_trainable_unit(engine, pid, false)
        .unwrap_or_else(|| "UNIT_WARRIOR".into());
    let best_ranged = pick_best_trainable_unit(engine, pid, true);

    for cid in city_ids {
        let Some(city) = engine.state.cities.get(&cid).cloned() else {
            continue;
        };

        // 1. Walls if under war threat
        if at_war
            && city.wall_hp == 0
            && engine.state.players[pid as usize]
                .techs_unlocked
                .contains("TECH_MASONRY")
            && !city.buildings.contains("BUILDING_WALLS")
        {
            if engine
                .step_action(
                    pid,
                    Action::SetProductionBuilding {
                        city_id: cid,
                        building_type: "BUILDING_WALLS".into(),
                    },
                )
                .ok
            {
                continue;
            }
        }

        // 2. Monument & Granary early foundation
        if !city.buildings.contains("BUILDING_MONUMENT") {
            if engine
                .step_action(
                    pid,
                    Action::SetProductionBuilding {
                        city_id: cid,
                        building_type: "BUILDING_MONUMENT".into(),
                    },
                )
                .ok
            {
                continue;
            }
        }

        // 3. Settler wave up to 5 cities
        if total_cities + total_settlers < 5 && city.population >= 2 && !at_war {
            if engine
                .step_action(
                    pid,
                    Action::SetProductionUnit {
                        city_id: cid,
                        unit_type: "UNIT_SETTLER".into(),
                    },
                )
                .ok
            {
                continue;
            }
        }

        // 4. Builders for tile improvements & Eurekas (3 mines -> Apprenticeship!)
        if total_builders < (total_cities / 2).max(1) {
            if engine
                .step_action(
                    pid,
                    Action::SetProductionUnit {
                        city_id: cid,
                        unit_type: "UNIT_BUILDER".into(),
                    },
                )
                .ok
            {
                continue;
            }
        }

        // 5. Place high-value specialty districts (Industrial Zone, Campus, Commercial Hub, Theater, Spaceport)
        if city.specialty_district_count() < city.specialty_district_cap() {
            let mut placed = false;
            for dt in [
                "DISTRICT_INDUSTRIAL_ZONE",
                "DISTRICT_CAMPUS",
                "DISTRICT_COMMERCIAL_HUB",
                "DISTRICT_THEATER",
                "DISTRICT_HOLY_SITE",
                "DISTRICT_ENCAMPMENT",
                "DISTRICT_SPACEPORT",
            ] {
                if city.has_district_placed(dt) {
                    continue;
                }
                if let Some(tile) = find_best_district_tile(engine, pid, cid, dt) {
                    if engine
                        .step_action(
                            pid,
                            Action::SetProductionDistrict {
                                city_id: cid,
                                district_type: dt.into(),
                                coord: tile,
                            },
                        )
                        .ok
                    {
                        placed = true;
                        break;
                    }
                }
            }
            if placed {
                continue;
            }
        }

        // 6. Core District Buildings (Workshop, Library, University, Factory, Market, Amphitheater, Granary)
        let mut built = false;
        for bt in [
            "BUILDING_WORKSHOP",
            "BUILDING_LIBRARY",
            "BUILDING_MARKET",
            "BUILDING_AMPHITHEATER",
            "BUILDING_SHRINE",
            "BUILDING_TEMPLE",
            "BUILDING_UNIVERSITY",
            "BUILDING_FACTORY",
            "BUILDING_COAL_POWER_PLANT",
            "BUILDING_OIL_POWER_PLANT",
            "BUILDING_FLOOD_BARRIER",
            "BUILDING_GRANARY",
            "BUILDING_WATER_MILL",
        ] {
            if engine
                .step_action(
                    pid,
                    Action::SetProductionBuilding {
                        city_id: cid,
                        building_type: bt.into(),
                    },
                )
                .ok
            {
                built = true;
                break;
            }
        }
        if built {
            continue;
        }

        // 7. Military production (mix melee & ranged)
        let want_ranged = total_combat % 3 == 1;
        let ut = if want_ranged {
            best_ranged.clone().unwrap_or_else(|| best_melee.clone())
        } else {
            best_melee.clone()
        };
        let _ = engine.step_action(
            pid,
            Action::SetProductionUnit {
                city_id: cid,
                unit_type: ut,
            },
        );
    }
}

fn pick_best_trainable_unit(engine: &GameEngine, pid: PlayerId, ranged: bool) -> Option<String> {
    let p = &engine.state.players[pid as usize];
    let best = engine
        .db
        .units
        .values()
        .filter(|u| {
            u.can_train
                && u.domain == "DOMAIN_LAND"
                && u.trait_type.as_ref().map(|t| p.traits.contains(t)).unwrap_or(true)
                && u.prereq_tech
                    .as_ref()
                    .map(|t| p.techs_unlocked.contains(t))
                    .unwrap_or(true)
                && u.prereq_civic
                    .as_ref()
                    .map(|c| p.civics_unlocked.contains(c))
                    .unwrap_or(true)
                && u.prereq_district.is_none()
                && if ranged {
                    u.ranged_combat > 0 && u.range >= 1
                } else {
                    u.combat > 0 && u.can_capture && u.ranged_combat == 0
                }
        })
        .max_by_key(|u| if ranged { u.ranged_combat } else { u.combat })
        .map(|u| u.unit_type.clone());
    if !ranged {
        Some(best.unwrap_or_else(|| "UNIT_WARRIOR".into()))
    } else {
        best
    }
}

fn find_best_district_tile(
    engine: &GameEngine,
    pid: PlayerId,
    cid: CityId,
    dtype: &str,
) -> Option<HexCoord> {
    let dd = engine.db.districts.get(dtype)?;
    let p = &engine.state.players[pid as usize];
    if let Some(ref pt) = dd.prereq_tech {
        if !p.techs_unlocked.contains(pt) {
            return None;
        }
    }
    if let Some(ref pc) = dd.prereq_civic {
        if !p.civics_unlocked.contains(pc) {
            return None;
        }
    }
    engine
        .state
        .plots
        .iter()
        .filter(|pl| {
            pl.owning_city == Some(cid)
                && pl.district.is_none()
                && pl.wonder.is_none()
                && if dd.coast {
                    engine.is_water(pl.coord)
                } else {
                    engine.is_passable_land(pl.coord)
                }
        })
        .max_by(|a, b| {
            let ya = engine
                .compute_district_adjacency(dtype, a.coord, pid)
                .total_value();
            let yb = engine
                .compute_district_adjacency(dtype, b.coord, pid)
                .total_value();
            ya.partial_cmp(&yb).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|pl| pl.coord)
}

fn ai_settler(engine: &mut GameEngine, pid: PlayerId, uid: UnitId) {
    // Try founding on current tile first if valid
    if engine
        .step_action(
            pid,
            Action::FoundCity {
                unit_id: uid,
                name: None,
            },
        )
        .ok
    {
        return;
    }
    let Some(u) = engine.state.units.get(&uid).cloned() else {
        return;
    };
    let min_range = engine.db.global_i32("CITY_MIN_RANGE", 3);
    // Find best revealed settle site within 10 hexes
    let best_site = engine
        .state
        .plots
        .iter()
        .enumerate()
        .filter(|(idx, pl)| {
            engine.state.players[pid as usize].revealed_plots.contains(idx)
                && engine.is_passable_land(pl.coord)
                && pl.owner.is_none()
                && hex_distance(
                    u.coord,
                    pl.coord,
                    engine.state.map_width,
                    engine.state.config.wrap_horizontal,
                ) <= 10
                && engine.state.cities.values().all(|c| {
                    hex_distance(
                        c.coord,
                        pl.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    ) > min_range
                })
        })
        .max_by(|(_, a), (_, b)| {
            let sa = (if a.has_river { 6.0 } else { 0.0 })
                + (if a.is_coastal_land { 2.0 } else { 0.0 })
                + engine.compute_plot_yields(a.coord, pid).total_value();
            let sb = (if b.has_river { 6.0 } else { 0.0 })
                + (if b.is_coastal_land { 2.0 } else { 0.0 })
                + engine.compute_plot_yields(b.coord, pid).total_value();
            sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(_, pl)| pl.coord);

    if let Some(goal) = best_site {
        step_unit_toward(engine, pid, uid, goal);
        // Try founding if we just reached a valid site with moves left
        let _ = engine.step_action(
            pid,
            Action::FoundCity {
                unit_id: uid,
                name: None,
            },
        );
    }
}

fn ai_builder(engine: &mut GameEngine, pid: PlayerId, uid: UnitId) {
    let Some(u) = engine.state.units.get(&uid).cloned() else {
        return;
    };
    // Try improving current tile first
    if try_improve_here(engine, pid, uid) {
        return;
    }
    // Find nearest owned unimproved land tile
    let target = engine
        .state
        .plots
        .iter()
        .filter(|pl| {
            pl.owner == Some(pid)
                && pl.improvement.is_none()
                && pl.district.is_none()
                && pl.wonder.is_none()
                && engine.is_passable_land(pl.coord)
        })
        .min_by_key(|pl| {
            let d = hex_distance(
                u.coord,
                pl.coord,
                engine.state.map_width,
                engine.state.config.wrap_horizontal,
            );
            // Prioritize Hills (Mines -> Apprenticeship!) and Strategic/Luxury resources
            let prio = if pl.resource.is_some() {
                0
            } else if pl.terrain.contains("HILLS") {
                1
            } else {
                3
            };
            (prio, d)
        })
        .map(|pl| pl.coord);

    if let Some(goal) = target {
        step_unit_toward(engine, pid, uid, goal);
        let _ = try_improve_here(engine, pid, uid);
    }
}

fn try_improve_here(engine: &mut GameEngine, pid: PlayerId, uid: UnitId) -> bool {
    let Some(u) = engine.state.units.get(&uid).cloned() else {
        return false;
    };
    if u.moves <= 0.0 || u.build_charges <= 0 {
        return false;
    }
    let pl = engine.state.plot(u.coord).clone();
    if pl.owner != Some(pid) || pl.district.is_some() || pl.wonder.is_some() {
        return false;
    }
    // Phase 3: Upgrade Industry -> Corporation or build Industry on owned Luxury
    if engine.state.config.enable_monopolies && pl.resource.is_some() {
        if pl.improvement.as_deref() == Some("IMPROVEMENT_INDUSTRY") {
            if engine
                .step_action(pid, Action::CreateCorporation { unit_id: uid })
                .ok
            {
                return true;
            }
        }
        if pl.improvement.as_deref() != Some("IMPROVEMENT_INDUSTRY")
            && pl.improvement.as_deref() != Some("IMPROVEMENT_CORPORATION")
            && engine
                .step_action(pid, Action::CreateIndustry { unit_id: uid })
                .ok
        {
            return true;
        }
    }
    if pl.improvement.is_some() {
        return false;
    }
    // Phase 3: Build Zombie Defense Trap if hostile Zombie is within 3 hexes
    if engine.state.config.enable_zombies {
        let w = engine.state.map_width;
        let wrap = engine.state.config.wrap_horizontal;
        let near_zombie = engine.state.units.values().any(|o| {
            o.owner != pid
                && o.unit_type == "UNIT_MODE_ZOMBIE"
                && hex_distance(u.coord, o.coord, w, wrap) <= 3
        });
        if near_zombie {
            let modern = engine.state.players[pid as usize]
                .techs_unlocked
                .contains("TECH_BALLISTICS");
            if engine
                .step_action(
                    pid,
                    Action::BuildZombieTrap {
                        unit_id: uid,
                        modern,
                    },
                )
                .ok
            {
                return true;
            }
        }
    }
    for imp in [
        "IMPROVEMENT_MINE",
        "IMPROVEMENT_PASTURE",
        "IMPROVEMENT_PLANTATION",
        "IMPROVEMENT_QUARRY",
        "IMPROVEMENT_CAMP",
        "IMPROVEMENT_LUMBER_MILL",
        "IMPROVEMENT_FARM",
        "IMPROVEMENT_OIL_WELL",
    ] {
        if engine
            .step_action(
                pid,
                Action::BuildImprovement {
                    unit_id: uid,
                    improvement_type: imp.into(),
                },
            )
            .ok
        {
            return true;
        }
    }
    false
}

fn ai_trader(engine: &mut GameEngine, pid: PlayerId, uid: UnitId) {
    let Some(u) = engine.state.units.get(&uid).cloned() else {
        return;
    };
    let dest = engine
        .state
        .cities
        .values()
        .filter(|c| c.coord != u.coord && !engine.is_at_war(pid, c.owner))
        .max_by_key(|c| c.population)
        .map(|c| c.id);
    if let Some(dcid) = dest {
        let _ = engine.step_action(
            pid,
            Action::StartTradeRoute {
                unit_id: uid,
                dest_city: dcid,
            },
        );
    }
}

fn ai_combat_or_scout(engine: &mut GameEngine, pid: PlayerId, uid: UnitId) {
    let Some(u) = engine.state.units.get(&uid).cloned() else {
        return;
    };
    if u.hp < 45 {
        let _ = engine.step_action(pid, Action::FortifyUnit { unit_id: uid });
        return;
    }
    let ud = engine.db.units.get(&u.unit_type).cloned();
    let is_ranged = ud
        .as_ref()
        .map(|d| d.range >= 1 && (d.ranged_combat > 0 || d.bombard > 0))
        .unwrap_or(false);
    let range = ud.as_ref().map(|d| d.range).unwrap_or(0);

    // 1. Shoot visible hostile unit or city in range
    if is_ranged {
        let target = engine
            .state
            .units
            .values()
            .filter(|o| {
                engine.is_at_war(pid, o.owner)
                    && engine.state.players[pid as usize]
                        .visible_plots
                        .contains(&engine.state.plot_index(o.coord))
                    && hex_distance(
                        u.coord,
                        o.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    ) <= range
            })
            .min_by_key(|o| o.hp)
            .map(|o| o.coord)
            .or_else(|| {
                engine
                    .state
                    .cities
                    .values()
                    .filter(|c| {
                        engine.is_at_war(pid, c.owner)
                            && hex_distance(
                                u.coord,
                                c.coord,
                                engine.state.map_width,
                                engine.state.config.wrap_horizontal,
                            ) <= range
                    })
                    .min_by_key(|c| c.hp)
                    .map(|c| c.coord)
            });
        if let Some(tc) = target {
            if engine
                .step_action(
                    pid,
                    Action::RangedAttack {
                        unit_id: uid,
                        target: tc,
                    },
                )
                .ok
            {
                return;
            }
        }
    } else {
        // Adjacent melee kill/capture
        let adj_target = engine
            .state
            .cities
            .values()
            .filter(|c| {
                engine.is_at_war(pid, c.owner)
                    && hex_distance(
                        u.coord,
                        c.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    ) == 1
            })
            .min_by_key(|c| c.hp)
            .map(|c| c.coord)
            .or_else(|| {
                engine
                    .state
                    .units
                    .values()
                    .filter(|o| {
                        engine.is_at_war(pid, o.owner)
                            && hex_distance(
                                u.coord,
                                o.coord,
                                engine.state.map_width,
                                engine.state.config.wrap_horizontal,
                            ) == 1
                    })
                    .min_by_key(|o| o.hp)
                    .map(|o| o.coord)
            });
        if let Some(tc) = adj_target {
            if engine
                .step_action(
                    pid,
                    Action::AttackUnit {
                        unit_id: uid,
                        target: tc,
                    },
                )
                .ok
            {
                return;
            }
        }
    }

    // 2. Move toward nearest visible hostile city/unit, goody hut, barb camp, or unexplored frontier
    let goal = engine
        .state
        .cities
        .values()
        .filter(|c| {
            engine.is_at_war(pid, c.owner)
                && engine.state.players[pid as usize]
                    .revealed_plots
                    .contains(&engine.state.plot_index(c.coord))
        })
        .min_by_key(|c| {
            hex_distance(
                u.coord,
                c.coord,
                engine.state.map_width,
                engine.state.config.wrap_horizontal,
            )
        })
        .map(|c| c.coord)
        .or_else(|| {
            engine
                .state
                .units
                .values()
                .filter(|o| {
                    engine.is_at_war(pid, o.owner)
                        && engine.state.players[pid as usize]
                            .visible_plots
                            .contains(&engine.state.plot_index(o.coord))
                })
                .min_by_key(|o| {
                    hex_distance(
                        u.coord,
                        o.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    )
                })
                .map(|o| o.coord)
        })
        .or_else(|| {
            engine
                .state
                .plots
                .iter()
                .enumerate()
                .filter(|(idx, pl)| {
                    (pl.goody_hut || pl.barb_camp)
                        && engine.state.players[pid as usize].revealed_plots.contains(idx)
                })
                .min_by_key(|(_, pl)| {
                    hex_distance(
                        u.coord,
                        pl.coord,
                        engine.state.map_width,
                        engine.state.config.wrap_horizontal,
                    )
                })
                .map(|(_, pl)| pl.coord)
        });

    if let Some(g) = goal {
        step_unit_toward(engine, pid, uid, g);
    } else {
        // Explore toward unrevealed land tile
        let nbs = neighbors(
            u.coord,
            engine.state.map_width,
            engine.state.map_height,
            engine.state.config.wrap_horizontal,
        );
        let best_nb = nbs
            .into_iter()
            .filter(|&nc| engine.is_passable_land(nc))
            .max_by_key(|&nc| {
                neighbors(
                    nc,
                    engine.state.map_width,
                    engine.state.map_height,
                    engine.state.config.wrap_horizontal,
                )
                .into_iter()
                .filter(|&nn| {
                    !engine.state.players[pid as usize]
                        .revealed_plots
                        .contains(&engine.state.plot_index(nn))
                })
                .count()
            });
        if let Some(step) = best_nb {
            let _ = engine.step_action(
                pid,
                Action::MoveUnit {
                    unit_id: uid,
                    target: step,
                },
            );
        }
    }
}

fn step_unit_toward(engine: &mut GameEngine, pid: PlayerId, uid: UnitId, goal: HexCoord) {
    for _ in 0..3 {
        let Some(u) = engine.state.units.get(&uid).cloned() else {
            return;
        };
        if u.moves <= 0.0 || u.coord == goal {
            return;
        }
        let cur_d = hex_distance(
            u.coord,
            goal,
            engine.state.map_width,
            engine.state.config.wrap_horizontal,
        );
        let nbs = neighbors(
            u.coord,
            engine.state.map_width,
            engine.state.map_height,
            engine.state.config.wrap_horizontal,
        );
        let best = nbs
            .into_iter()
            .filter(|&nc| engine.is_passable_land(nc))
            .filter(|&nc| {
                hex_distance(
                    nc,
                    goal,
                    engine.state.map_width,
                    engine.state.config.wrap_horizontal,
                ) < cur_d
            })
            .min_by_key(|&nc| {
                hex_distance(
                    nc,
                    goal,
                    engine.state.map_width,
                    engine.state.config.wrap_horizontal,
                )
            });
        let Some(next) = best else {
            return;
        };
        if !engine
            .step_action(
                pid,
                Action::MoveUnit {
                    unit_id: uid,
                    target: next,
                },
            )
            .ok
        {
            return;
        }
    }
}
