"""Pure Text-Commander CLI & Headless Telemetry Runner for `civ6-headless`."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any, Dict

from civ6_headless import Civ6Database, Civ6Session, default_config
from civ6_headless.analytics import export_batch_json, export_history_csv, format_batch_markdown


def print_turn_brief(obs: Dict[str, Any]) -> None:
    print(
        f"\n=== TURN {obs['turn']}/{obs['max_turns']} | P{obs['player_id']} {obs['civ_type']} ({obs['leader_type']}) ==="
    )
    print(
        f"Gold: {obs['gold']:.0f} ({obs['gpt']:+.1f}/t) | Sci: {obs['science']:.1f} | Cul: {obs['culture']:.1f} | "
        f"Prod: {obs['production']:.1f} | Faith: {obs['faith']:.0f} | Mil: {obs['military_strength']} | Score: {obs['score']}"
    )
    print(
        f"Tech: {obs['current_tech']} ({len(obs['techs_unlocked'])} done) | "
        f"Civic: {obs['current_civic']} ({len(obs['civics_unlocked'])} done) | Gov: {obs['government']}"
    )
    print(
        f"Era {obs['global_era']} ({obs['age']}, Score={obs['era_score']}) | GovTitles={obs['available_governor_titles']} "
        f"({len(obs['governors'])} appt) | GP={len(obs['recruited_gp'])} | Tourists={obs['visiting_tourists']}/{obs['domestic_tourists']} "
        f"| DVP={obs['diplo_vp']}/20 (Favor={obs['diplomatic_favor']:.0f}) | Climate P{obs['climate_phase']} (CO2={obs['total_co2']:.0f})"
    )
    active_clans = sum(1 for c in obs.get("barbarian_clans", []) if c.get("active"))
    alive_cs = sum(1 for cs in obs.get("city_states", []) if cs.get("alive"))
    print(
        f"NFP: Envoys={obs.get('envoys', 0)} Suzerain={obs.get('suzerain_count', 0)}/{alive_cs} CS | "
        f"Clans={active_clans} | Ind/Corp/Mono={len(obs.get('industries_built', []))}/{len(obs.get('corporations_built', []))}/{len(obs.get('monopolies_held', []))} | "
        f"Zombies: Deaths={obs.get('zombie_deaths', 0)} (CS={obs.get('zombie_cs_vs_human', 20)}, Killed={obs.get('zombies_killed', 0)})"
    )
    print(f"Cities ({len(obs['cities'])}):")
    for c in obs["cities"]:
        print(
            f"  [C{c['id']}] {c['name']} @({c['coord']['x']},{c['coord']['y']}) "
            f"Pop={c['population']} HP={c['hp']}/{c['max_hp']} Walls={c['wall_hp']} "
            f"Prod={c['current_production']} Bldgs={len(c['buildings'])} Dists={len(c['districts'])}"
        )
    print(f"Units ({len(obs['units'])}):")
    for u in obs["units"]:
        print(
            f"  [U{u['id']}] {u['unit_type']} @({u['coord']['x']},{u['coord']['y']}) "
            f"HP={u['hp']}/{u['max_hp']} MV={u['moves']:.1f}/{u['max_moves']:.1f} Chg={u['build_charges']} XP={u['xp']}"
        )
    if obs["visible_enemy_units"]:
        print(f"Visible Hostiles/Others ({len(obs['visible_enemy_units'])}):")
        for eu in obs["visible_enemy_units"][:8]:
            tag = "BARB" if eu["is_barbarian"] else f"P{eu['owner']}"
            print(
                f"  [{tag}] {eu['unit_type']} @({eu['coord']['x']},{eu['coord']['y']}) HP={eu['hp']} war={eu['at_war']}"
            )
    if obs["recent_events"]:
        print("Recent Events:", " | ".join(obs["recent_events"][:4]))


def run_interactive_cli(db: Civ6Database, cfg: Dict[str, Any]) -> None:
    session = db.new_session(cfg)
    print("Headless Civ 6 Text Commander started! Type `help` for commands.")
    obs = session.observe(0)
    print_turn_brief(obs)

    while not session.is_over:
        try:
            raw = input("\nciv6> ").strip()
        except (EOFError, KeyboardInterrupt):
            break
        if not raw:
            continue
        parts = raw.split()
        cmd = parts[0].lower()

        if cmd in ("quit", "exit", "q"):
            break
        elif cmd == "help":
            print(
                "Commands:\n"
                "  status                       Show empire brief & units\n"
                "  radar [x y r]                Show ASCII Fog-of-War hex radar\n"
                "  metrics                      Show all-player global scoreboard\n"
                "  move <uid> <x> <y>           Move unit 1 hex\n"
                "  found <uid> [name]           Found city with Settler\n"
                "  improve <uid> <IMP_TYPE>     Build tile improvement\n"
                "  chop <uid>                   Chop forest/jungle/marsh\n"
                "  attack <uid> <x> <y>         Melee attack\n"
                "  ranged <uid> <x> <y>         Ranged/Bombard attack\n"
                "  fortify <uid>                Fortify unit\n"
                "  promote <uid> / upgrade <uid>\n"
                "  build_unit <cid> <UNIT_TYPE> | build_bldg <cid> <BLDG_TYPE> | build_dist <cid> <DIST_TYPE> <x> <y>\n"
                "  tech <TECH_TYPE> | civic <CIVIC_TYPE> | war <pid> | peace <pid>\n"
                "  gov_appoint <GOV> | gov_assign <GOV> <cid> | gov_promote <GOV> <PROMO>\n"
                "  pantheon <BELIEF> | religion <name> <belief> | gp <GP_CLASS> | commemorate <COMM>\n"
                "  spy <OP_TYPE> <target_cid> | vote <RES_TYPE> <0|1> <favor>\n"
                "  envoy <cs_id> | levy <cs_id> | clan_hire <id> | clan_bribe <id> | clan_incite <id> <pid>\n"
                "  industry <uid> | corp <uid> | product <cid> <RES> | trap <uid> [modern] | zombie_proj <cid> <PROJ>\n"
                "  ai                           Let Rust AI play YOUR turn + advance all rivals\n"
                "  auto <N>                     Auto-run N turns with Rust AI and print scoreboard\n"
                "  end                          End your turn & run rival AIs"
            )
        elif cmd == "status":
            print_turn_brief(session.observe(0))
        elif cmd == "metrics":
            for m in session.metrics():
                print(
                    f"  P{m['player_id']} {m['civ_type']:<26} Score={m['score']:4d} Cities={m['cities']} "
                    f"Pop={m['population']:2d} Techs={m['techs']:2d} Eurekas={m['eurekas']:2d} "
                    f"Sci={m['science']:5.1f} Mil={m['military_strength']:4d} Wars={m['wars']}"
                )
        elif cmd == "radar":
            obs = session.observe(0)
            if len(parts) >= 3:
                cx, cy = int(parts[1]), int(parts[2])
                r = int(parts[3]) if len(parts) >= 4 else 6
            elif obs["cities"]:
                cx, cy, r = obs["cities"][0]["coord"]["x"], obs["cities"][0]["coord"]["y"], 6
            elif obs["units"]:
                cx, cy, r = obs["units"][0]["coord"]["x"], obs["units"][0]["coord"]["y"], 6
            else:
                cx, cy, r = 10, 10, 6
            print(session.ascii_radar(0, cx, cy, r))
        elif cmd == "move" and len(parts) == 4:
            print(session.step_action(0, {"type": "move_unit", "unit_id": int(parts[1]), "target": {"x": int(parts[2]), "y": int(parts[3])}}))
        elif cmd == "found" and len(parts) >= 2:
            name = parts[2] if len(parts) >= 3 else None
            print(session.step_action(0, {"type": "found_city", "unit_id": int(parts[1]), "name": name}))
        elif cmd == "improve" and len(parts) == 3:
            print(session.step_action(0, {"type": "build_improvement", "unit_id": int(parts[1]), "improvement_type": parts[2]}))
        elif cmd == "chop" and len(parts) == 2:
            print(session.step_action(0, {"type": "chop_feature", "unit_id": int(parts[1])}))
        elif cmd == "attack" and len(parts) == 4:
            print(session.step_action(0, {"type": "attack_unit", "unit_id": int(parts[1]), "target": {"x": int(parts[2]), "y": int(parts[3])}}))
        elif cmd == "ranged" and len(parts) == 4:
            print(session.step_action(0, {"type": "ranged_attack", "unit_id": int(parts[1]), "target": {"x": int(parts[2]), "y": int(parts[3])}}))
        elif cmd == "fortify" and len(parts) == 2:
            print(session.step_action(0, {"type": "fortify_unit", "unit_id": int(parts[1])}))
        elif cmd == "promote" and len(parts) == 2:
            print(session.step_action(0, {"type": "promote_unit", "unit_id": int(parts[1])}))
        elif cmd == "upgrade" and len(parts) == 2:
            print(session.step_action(0, {"type": "upgrade_unit", "unit_id": int(parts[1])}))
        elif cmd == "build_unit" and len(parts) == 3:
            print(session.step_action(0, {"type": "set_production_unit", "city_id": int(parts[1]), "unit_type": parts[2]}))
        elif cmd == "build_bldg" and len(parts) == 3:
            print(session.step_action(0, {"type": "set_production_building", "city_id": int(parts[1]), "building_type": parts[2]}))
        elif cmd == "build_dist" and len(parts) == 5:
            print(session.step_action(0, {"type": "set_production_district", "city_id": int(parts[1]), "district_type": parts[2], "coord": {"x": int(parts[3]), "y": int(parts[4])}}))
        elif cmd == "tech" and len(parts) == 2:
            print(session.step_action(0, {"type": "set_research", "tech_type": parts[1]}))
        elif cmd == "civic" and len(parts) == 2:
            print(session.step_action(0, {"type": "set_civic", "civic_type": parts[1]}))
        elif cmd == "war" and len(parts) == 2:
            print(session.step_action(0, {"type": "declare_war", "target_player": int(parts[1])}))
        elif cmd == "peace" and len(parts) == 2:
            print(session.step_action(0, {"type": "make_peace", "target_player": int(parts[1])}))
        elif cmd == "gov_appoint" and len(parts) == 2:
            print(session.step_action(0, {"type": "appoint_governor", "governor_type": parts[1]}))
        elif cmd == "gov_assign" and len(parts) == 3:
            print(session.step_action(0, {"type": "assign_governor", "governor_type": parts[1], "city_id": int(parts[2])}))
        elif cmd == "gov_promote" and len(parts) == 3:
            print(session.step_action(0, {"type": "promote_governor", "governor_type": parts[1], "promotion_type": parts[2]}))
        elif cmd == "pantheon" and len(parts) == 2:
            print(session.step_action(0, {"type": "choose_pantheon", "belief_type": parts[1]}))
        elif cmd == "religion" and len(parts) >= 3:
            print(session.step_action(0, {"type": "found_religion", "name": parts[1], "beliefs": parts[2:]}))
        elif cmd == "gp" and len(parts) == 2:
            print(session.step_action(0, {"type": "recruit_great_person", "class_type": parts[1]}))
        elif cmd == "commemorate" and len(parts) == 2:
            print(session.step_action(0, {"type": "choose_commemoration", "commemoration_type": parts[1]}))
        elif cmd == "spy" and len(parts) == 3:
            print(session.step_action(0, {"type": "assign_spy_mission", "op_type": parts[1], "target_city": int(parts[2])}))
        elif cmd == "vote" and len(parts) == 4:
            print(session.step_action(0, {"type": "vote_world_congress", "resolution_type": parts[1], "option": int(parts[2]), "favor_spend": int(parts[3])}))
        elif cmd == "envoy" and len(parts) == 2:
            print(session.step_action(0, {"type": "send_envoy", "city_state_id": int(parts[1])}))
        elif cmd == "levy" and len(parts) == 2:
            print(session.step_action(0, {"type": "levy_city_state", "city_state_id": int(parts[1])}))
        elif cmd == "clan_hire" and len(parts) == 2:
            print(session.step_action(0, {"type": "clan_hire", "clan_id": int(parts[1])}))
        elif cmd == "clan_bribe" and len(parts) == 2:
            print(session.step_action(0, {"type": "clan_bribe", "clan_id": int(parts[1])}))
        elif cmd == "clan_incite" and len(parts) == 3:
            print(session.step_action(0, {"type": "clan_incite", "clan_id": int(parts[1]), "target_player": int(parts[2])}))
        elif cmd == "industry" and len(parts) == 2:
            print(session.step_action(0, {"type": "create_industry", "unit_id": int(parts[1])}))
        elif cmd == "corp" and len(parts) == 2:
            print(session.step_action(0, {"type": "create_corporation", "unit_id": int(parts[1])}))
        elif cmd == "product" and len(parts) == 3:
            print(session.step_action(0, {"type": "create_product", "city_id": int(parts[1]), "resource_type": parts[2]}))
        elif cmd == "trap" and len(parts) >= 2:
            modern = len(parts) >= 3 and parts[2].lower() in ("modern", "1", "true")
            print(session.step_action(0, {"type": "build_zombie_trap", "unit_id": int(parts[1]), "modern": modern}))
        elif cmd == "zombie_proj" and len(parts) == 3:
            print(session.step_action(0, {"type": "run_zombie_project", "city_id": int(parts[1]), "project_type": parts[2]}))
        elif cmd == "ai":
            session.advance_all_ai_turns(1)
            print_turn_brief(session.observe(0))
        elif cmd == "auto" and len(parts) == 2:
            session.advance_all_ai_turns(int(parts[1]))
            print_turn_brief(session.observe(0))
        elif cmd == "end":
            obs = session.end_human_turn_and_advance(0)
            print_turn_brief(obs)
        else:
            print("Unknown command. Type `help`.")

    if session.is_over:
        print("\n=== GAME OVER ===", json.dumps(session.victory(), indent=2))


def main() -> None:
    ap = argparse.ArgumentParser(description="Headless Civilization VI Engine CLI")
    ap.add_argument("--sqlite", default=None, help="Path to DebugGameplay.sqlite (auto-detected if omitted)")
    sub = ap.add_subparsers(dest="cmd", required=True)

    sub.add_parser("parity", help="Show SQLite mechanics parity report")

    bp = sub.add_parser("benchmark", help="Run parallel multi-game AI benchmark + statistics")
    bp.add_argument("--games", type=int, default=16)
    bp.add_argument("--turns", type=int, default=200)
    bp.add_argument("--difficulty", default="DIFFICULTY_DEITY")
    bp.add_argument("--speed", default="GAMESPEED_STANDARD")
    bp.add_argument("--seed", type=int, default=2026)
    bp.add_argument("--out-dir", default=None, help="Optional directory to save JSON/Markdown/CSV reports")

    pp = sub.add_parser("play", help="Launch pure-text headless commander REPL")
    pp.add_argument("--difficulty", default="DIFFICULTY_DEITY")
    pp.add_argument("--speed", default="GAMESPEED_STANDARD")
    pp.add_argument("--turns", type=int, default=250)
    pp.add_argument("--seed", type=int, default=42)

    args = ap.parse_args()
    db = Civ6Database(args.sqlite)

    if args.cmd == "parity":
        print(json.dumps(db.parity_report(), indent=2))
    elif args.cmd == "benchmark":
        cfg = default_config(
            difficulty=args.difficulty,
            game_speed=args.speed,
            max_turns=args.turns,
            seed=args.seed,
        )
        report = db.run_parallel_batch(cfg, num_games=args.games, base_seed=args.seed)
        md = format_batch_markdown(report, parity=db.parity_report())
        print(md)
        if args.out_dir:
            od = Path(args.out_dir)
            od.mkdir(parents=True, exist_ok=True)
            export_batch_json(report, od / "batch_report.json")
            (od / "batch_report.md").write_text(md, encoding="utf-8")
            _, hist = db.run_full_match(cfg)
            export_history_csv(hist, od / "sample_match_curve.csv")
            print(f"\nSaved reports to: {od}")
    elif args.cmd == "play":
        cfg = default_config(
            difficulty=args.difficulty,
            game_speed=args.speed,
            max_turns=args.turns,
            seed=args.seed,
        )
        run_interactive_cli(db, cfg)


if __name__ == "__main__":
    main()
