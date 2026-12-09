//! High-speed single-match & multi-core parallel batch simulation runner + telemetry aggregation.

use crate::ai::run_ai_turn;
use crate::db::GameDatabase;
use crate::rules::GameEngine;
use crate::state::{GameConfig, MatchSummary, TurnRecord};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CivWinStats {
    pub civ_type: String,
    pub games: usize,
    pub wins: usize,
    pub win_rate_pct: f64,
    pub avg_score: f64,
    pub avg_cities: f64,
    pub avg_techs: f64,
    pub avg_eurekas: f64,
    pub avg_military: f64,
    pub avg_science: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub games_run: usize,
    pub total_turns: i64,
    pub wall_elapsed_ms: f64,
    pub aggregate_turns_per_sec: f64,
    pub victory_type_counts: HashMap<String, usize>,
    pub civ_stats: Vec<CivWinStats>,
    pub matches: Vec<MatchSummary>,
}

/// Run one complete all-AI match from Turn 1 to Victory/MaxTurns and return `(MatchSummary, Vec<TurnRecord>)`.
pub fn run_full_ai_match(
    db: Arc<GameDatabase>,
    mut config: GameConfig,
) -> (MatchSummary, Vec<TurnRecord>) {
    // Ensure all players are AI-controlled in batch mode
    for p in &mut config.players {
        p.is_human = false;
    }
    let t0 = Instant::now();
    let seed = config.seed;
    let speed = config.game_speed.clone();
    let diff = config.difficulty.clone();

    let mut engine = GameEngine::new(db, config);
    let majors = engine.major_player_count();

    while engine.state.victory.is_none() && engine.state.turn < engine.max_turns {
        for pid in 0..majors {
            run_ai_turn(&mut engine, pid);
            if engine.state.victory.is_some() {
                break;
            }
        }
        if engine.state.victory.is_some() {
            break;
        }
        engine.finish_global_turn();
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let turns = engine.state.turn;
    let tps = if elapsed_ms > 0.0 {
        (turns as f64) / (elapsed_ms / 1000.0)
    } else {
        0.0
    };
    let clans_converted = engine
        .state
        .barbarian_clans
        .iter()
        .filter(|c| c.converted_cs_id.is_some())
        .count();
    let final_standings = engine.snapshot_metrics();
    let monopolies_total: usize = final_standings.iter().map(|p| p.monopolies).sum();
    let summary = MatchSummary {
        seed,
        turns_played: turns,
        game_speed: speed,
        difficulty: diff,
        final_climate_phase: engine.state.climate.phase,
        total_co2: (engine.state.climate.total_co2 * 10.0).round() / 10.0,
        disasters_triggered: engine.state.climate.disasters_triggered,
        wc_sessions: engine.state.world_congress.session_count,
        city_states_total: engine.state.city_states.len(),
        clans_converted,
        zombie_deaths: engine.state.zombies.deaths,
        zombie_cities_razed: engine.state.zombies.cities_razed,
        monopolies_total,
        victory: engine.state.victory.clone(),
        final_standings,
        elapsed_ms: (elapsed_ms * 100.0).round() / 100.0,
        turns_per_sec: (tps * 10.0).round() / 10.0,
    };
    (summary, engine.state.history)
}

/// Execute `num_games` independent seeded matches in parallel across all CPU cores via Rayon!
pub fn run_parallel_batch(
    db: Arc<GameDatabase>,
    base_config: GameConfig,
    num_games: usize,
    base_seed: u64,
) -> BatchReport {
    let t0 = Instant::now();
    let matches: Vec<MatchSummary> = (0..num_games)
        .into_par_iter()
        .map(|i| {
            let mut cfg = base_config.clone();
            cfg.seed = base_seed.wrapping_add(i as u64);
            let (summary, _hist) = run_full_ai_match(Arc::clone(&db), cfg);
            summary
        })
        .collect();

    let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let total_turns: i64 = matches.iter().map(|m| m.turns_played as i64).sum();
    let agg_tps = if wall_ms > 0.0 {
        (total_turns as f64) / (wall_ms / 1000.0)
    } else {
        0.0
    };

    let mut victory_type_counts: HashMap<String, usize> = HashMap::new();
    #[derive(Default)]
    struct Acc {
        games: usize,
        wins: usize,
        score: f64,
        cities: f64,
        techs: f64,
        eurekas: f64,
        mil: f64,
        sci: f64,
    }
    let mut accs: HashMap<String, Acc> = HashMap::new();

    for m in &matches {
        let winner_civ = m.victory.as_ref().map(|v| {
            *victory_type_counts
                .entry(v.victory_type.clone())
                .or_insert(0) += 1;
            v.winner_civ.clone()
        });
        for st in &m.final_standings {
            let e = accs.entry(st.civ_type.clone()).or_default();
            e.games += 1;
            if winner_civ.as_deref() == Some(st.civ_type.as_str()) {
                e.wins += 1;
            }
            e.score += st.score as f64;
            e.cities += st.cities as f64;
            e.techs += st.techs as f64;
            e.eurekas += st.eurekas as f64;
            e.mil += st.military_strength as f64;
            e.sci += st.science;
        }
    }

    let mut civ_stats: Vec<CivWinStats> = accs
        .into_iter()
        .map(|(civ_type, a)| {
            let g = a.games.max(1) as f64;
            CivWinStats {
                civ_type,
                games: a.games,
                wins: a.wins,
                win_rate_pct: ((a.wins as f64 / g) * 1000.0).round() / 10.0,
                avg_score: ((a.score / g) * 10.0).round() / 10.0,
                avg_cities: ((a.cities / g) * 10.0).round() / 10.0,
                avg_techs: ((a.techs / g) * 10.0).round() / 10.0,
                avg_eurekas: ((a.eurekas / g) * 10.0).round() / 10.0,
                avg_military: ((a.mil / g) * 10.0).round() / 10.0,
                avg_science: ((a.sci / g) * 10.0).round() / 10.0,
            }
        })
        .collect();
    civ_stats.sort_by(|a, b| {
        b.win_rate_pct
            .partial_cmp(&a.win_rate_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.avg_score
                    .partial_cmp(&a.avg_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    BatchReport {
        games_run: num_games,
        total_turns,
        wall_elapsed_ms: (wall_ms * 100.0).round() / 100.0,
        aggregate_turns_per_sec: (agg_tps * 10.0).round() / 10.0,
        victory_type_counts,
        civ_stats,
        matches,
    }
}
