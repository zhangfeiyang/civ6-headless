//! Standalone native Rust CLI (`civ6-sim`) for parity auditing and ultra-fast parallel batch simulations.

use civ6_headless_native::db::GameDatabase;
use civ6_headless_native::modifiers::compute_parity_report;
use civ6_headless_native::state::GameConfig;
use civ6_headless_native::telemetry::run_parallel_batch;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("benchmark");

    let db_path = GameDatabase::find_default_sqlite()
        .expect("Could not locate DebugGameplay.sqlite (set CIV6_SQLITE_PATH)");
    let db = Arc::new(GameDatabase::load_from_sqlite(&db_path).expect("SQLite load failed"));

    println!("Loaded Civ 6 DB: {}", db.source_path.display());
    println!(
        "Entities: {} tables | {} techs | {} civics | {} boosts | {} units | {} buildings | {} districts | {} governors | {} GP | {} beliefs | {} resolutions | {} CS | {} tribes | {} industries | {} modifiers",
        db.stats.total_tables,
        db.stats.technologies,
        db.stats.civics,
        db.stats.boosts,
        db.stats.units,
        db.stats.buildings,
        db.stats.districts,
        db.stats.governors,
        db.stats.great_people,
        db.stats.beliefs,
        db.stats.resolutions,
        db.stats.city_states,
        db.stats.barbarian_tribes,
        db.stats.resource_industries,
        db.stats.modifiers
    );

    let parity = compute_parity_report(&db);
    println!(
        "Phase 3 Parity: {}/{} Modifiers ({:.1}%) | {} exact + {} total/{} EffectTypes | {}/{} Requirements ({:.1}%)",
        parity.covered_modifiers,
        parity.total_modifiers,
        parity.modifier_coverage_pct,
        parity.exact_effect_types,
        parity.implemented_effect_types,
        parity.total_effect_types,
        parity.covered_requirements,
        parity.total_requirements,
        parity.requirement_coverage_pct
    );

    if mode == "parity" {
        println!("{}", serde_json::to_string_pretty(&parity).unwrap());
        return;
    }

    let num_games: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(16);
    let max_turns: i32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(200);
    let mut cfg = GameConfig::default();
    cfg.max_turns = max_turns;
    cfg.difficulty = "DIFFICULTY_DEITY".into();

    println!(
        "\nRunning {num_games} parallel Deity games ({max_turns} max turns each, {} civs)...",
        cfg.players.len()
    );
    let report = run_parallel_batch(db, cfg, num_games, 2026);
    println!(
        "Completed {} games ({} total turns) in {:.1} ms -> {:.1} turns/sec!",
        report.games_run,
        report.total_turns,
        report.wall_elapsed_ms,
        report.aggregate_turns_per_sec
    );
    println!("Victory types: {:?}", report.victory_type_counts);
    for cs in &report.civ_stats {
        println!(
            "  {:<28} WinRate={:5.1}% ({}/{}) | AvgScore={:6.1} | Cities={:4.1} | Techs={:4.1} | Eurekas={:4.1} | Mil={:6.1}",
            cs.civ_type,
            cs.win_rate_pct,
            cs.wins,
            cs.games,
            cs.avg_score,
            cs.avg_cities,
            cs.avg_techs,
            cs.avg_eurekas,
            cs.avg_military
        );
    }
}
