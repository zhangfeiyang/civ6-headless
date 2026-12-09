"""Analytics, multi-game parallel batch reporting, and custom Python AI agent runner."""

from __future__ import annotations

import csv
import json
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional

from civ6_headless import Civ6Database, Civ6Session, default_config

AgentPolicy = Callable[[Dict[str, Any]], List[Dict[str, Any]]]


def run_custom_agent_match(
    db: Civ6Database,
    config: Optional[Dict[str, Any]] = None,
    custom_agents: Optional[Dict[int, AgentPolicy]] = None,
) -> Dict[str, Any]:
    """Run a match where specified player IDs are driven by Python/LLM/RL policies
    and all remaining players run on the fast built-in Rust AI."""
    cfg = config or default_config()
    agents = custom_agents or {}
    session = db.new_session(cfg)
    majors = session.major_player_count
    max_turns = int(cfg.get("max_turns", 200))

    while not session.is_over and session.turn < max_turns:
        for pid in range(majors):
            if session.is_over:
                break
            if pid in agents:
                obs = session.observe(pid)
                actions = agents[pid](obs)
                for act in actions:
                    session.step_action(pid, act)
                session.step_action(pid, {"type": "end_turn"})
            else:
                session.run_ai_player_turn(pid)
        if not session.is_over:
            # Advance global turn via stepping 0 AI turns if needed; use custom end flow for pid 0
            # Note: Rust `end_human_turn_and_advance` runs other AIs + finish_global_turn;
            # here all players already acted, so trigger finish via a clean 0-AI helper on session.
            # When using custom agents for player 0 only, prefer `run_single_agent_match`.
            break

    return {
        "turn": session.turn,
        "victory": session.victory(),
        "metrics": session.metrics(),
        "history": session.history(),
    }


def run_single_agent_match(
    db: Civ6Database,
    agent_fn: AgentPolicy,
    config: Optional[Dict[str, Any]] = None,
    player_id: int = 0,
) -> Dict[str, Any]:
    """Run a full match where `player_id` is controlled by a Python/LLM/RL callback `agent_fn(obs) -> [actions]`
    and all rivals run on native Rust AI."""
    cfg = config or default_config()
    session = db.new_session(cfg)
    max_turns = int(cfg.get("max_turns", 200))

    while not session.is_over and session.turn < max_turns:
        obs = session.observe(player_id)
        for act in agent_fn(obs):
            if session.is_over:
                break
            session.step_action(player_id, act)
        session.end_human_turn_and_advance(player_id)

    return {
        "turn": session.turn,
        "victory": session.victory(),
        "metrics": session.metrics(),
        "history": session.history(),
    }


def format_batch_markdown(report: Dict[str, Any], parity: Optional[Dict[str, Any]] = None) -> str:
    """Format a parallel batch report as a clean Markdown situation & statistics table."""
    lines = [
        f"# Civ 6 Headless Batch Simulation Report ({report['games_run']} Games)",
        "",
        f"- **Total Turns Simulated:** `{report['total_turns']}`",
        f"- **Wall Time:** `{report['wall_elapsed_ms']:.1f} ms` (**`{report['aggregate_turns_per_sec']:.1f} turns/sec`**)",
        f"- **Victory Breakdown:** `{report['victory_type_counts']}`",
    ]
    if parity:
        exact_et = parity.get("exact_effect_types", parity["implemented_effect_types"])
        lines.append(
            f"- **SQLite Mechanics Parity (Phase 3):** "
            f"`{parity['covered_modifiers']}/{parity['total_modifiers']}` Modifiers (`{parity['modifier_coverage_pct']:.1f}%`), "
            f"`{exact_et}` exact / `{parity['implemented_effect_types']}/{parity['total_effect_types']}` total EffectTypes, "
            f"`{parity['covered_requirements']}/{parity['total_requirements']}` Requirements (`{parity['requirement_coverage_pct']:.1f}%`)"
        )
    if report.get("matches"):
        n_m = len(report["matches"])
        avg_dis = sum(m.get("disasters_triggered", 0) for m in report["matches"]) / n_m
        avg_wc = sum(m.get("wc_sessions", 0) for m in report["matches"]) / n_m
        avg_co2 = sum(m.get("total_co2", 0.0) for m in report["matches"]) / n_m
        avg_cs = sum(m.get("city_states_total", 0) for m in report["matches"]) / n_m
        avg_clans = sum(m.get("clans_converted", 0) for m in report["matches"]) / n_m
        avg_zd = sum(m.get("zombie_deaths", 0) for m in report["matches"]) / n_m
        avg_zr = sum(m.get("zombie_cities_razed", 0) for m in report["matches"]) / n_m
        avg_mono = sum(m.get("monopolies_total", 0) for m in report["matches"]) / n_m
        lines.append(
            f"- **Phase 2 World Averages:** Disasters/match=`{avg_dis:.1f}` | WC Sessions/match=`{avg_wc:.1f}` | CO2/match=`{avg_co2:.1f}`"
        )
        lines.append(
            f"- **Phase 3 NFP Averages:** CityStates=`{avg_cs:.1f}` | ClansConverted=`{avg_clans:.2f}` | "
            f"ZombieDeaths=`{avg_zd:.1f}` (Razed=`{avg_zr:.2f}`) | Monopolies=`{avg_mono:.1f}`"
        )
    lines.extend([
        "",
        "| Civilization | Win Rate | Wins/Games | Avg Score | Avg Cities | Avg Techs | Avg Eurekas | Avg Military | Avg Sci/t |",
        "| :--- | ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for cs in report["civ_stats"]:
        lines.append(
            f"| `{cs['civ_type']}` | **{cs['win_rate_pct']:.1f}%** | {cs['wins']}/{cs['games']} | "
            f"{cs['avg_score']:.1f} | {cs['avg_cities']:.1f} | {cs['avg_techs']:.1f} | "
            f"{cs['avg_eurekas']:.1f} | {cs['avg_military']:.1f} | {cs['avg_science']:.1f} |"
        )
    return "\n".join(lines)


def export_history_csv(history: List[Dict[str, Any]], out_path: str | Path) -> Path:
    """Export per-turn multi-player telemetry curve to CSV for plotting/analysis."""
    p = Path(out_path)
    p.parent.mkdir(parents=True, exist_ok=True)
    fields = [
        "turn", "global_era", "climate_phase", "total_co2",
        "player_id", "civ_type", "alive", "cities", "population", "units",
        "military_strength", "techs", "civics", "eurekas", "gold", "gpt",
        "science", "culture", "production", "faith", "score", "units_killed", "units_lost", "wars",
        "era_score", "age", "avg_loyalty", "governors", "great_people", "great_works",
        "tourism", "visiting_tourists", "domestic_tourists", "diplo_vp", "favor",
        "religion_cities", "powered_cities", "co2",
        "envoys", "suzerain_of", "industries", "corporations", "monopolies", "zombies_killed",
    ]
    with p.open("w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=fields)
        w.writeheader()
        for rec in history:
            hdr = {
                "turn": rec["turn"],
                "global_era": rec.get("global_era", 0),
                "climate_phase": rec.get("climate_phase", 0),
                "total_co2": rec.get("total_co2", 0.0),
            }
            for pm in rec["players"]:
                row = {**hdr, **pm}
                w.writerow({k: row.get(k) for k in fields})
    return p


def export_batch_json(report: Dict[str, Any], out_path: str | Path) -> Path:
    p = Path(out_path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    return p
