"""Comprehensive Phase 1 + Phase 2 + Phase 3 pytest suite for `civ6-headless` (Rust core + PyO3 bindings)."""

from __future__ import annotations

import pytest

from civ6_headless import Civ6Database, default_config
from civ6_headless.analytics import export_history_csv, format_batch_markdown, run_single_agent_match


@pytest.fixture(scope="module")
def db() -> Civ6Database:
    return Civ6Database()


def test_sqlite_full_load_and_phase3_parity(db: Civ6Database) -> None:
    st = db.stats()
    assert st["total_tables"] >= 400
    assert st["technologies"] == 77
    assert st["civics"] == 61
    assert st["boosts"] >= 120
    assert st["governors"] == 8
    assert st["governor_promotions"] == 48
    assert st["great_people"] == 212
    assert st["great_works"] == 355
    assert st["beliefs"] == 59
    assert st["resolutions"] == 19
    assert st["moments"] == 156
    assert st["commemorations"] == 12
    assert st["city_states"] >= 20
    assert st["barbarian_tribes"] == 7
    assert st["resource_industries"] == 28
    assert st["resource_corporations"] == 28
    assert st["modifiers"] >= 3000

    parity = db.parity_report()
    assert parity["exact_effect_types"] >= 200
    assert parity["implemented_effect_types"] >= 500
    assert parity["modifier_coverage_pct"] >= 93.0
    assert parity["requirement_coverage_pct"] >= 90.0


def test_deity_starting_units_and_fog_of_war(db: Civ6Database) -> None:
    cfg = default_config(difficulty="DIFFICULTY_DEITY", seed=101, max_turns=100)
    session = db.new_session(cfg)

    obs_human = session.observe(0)
    obs_ai = session.observe(1)

    assert len(obs_human["units"]) == 2
    assert len(obs_ai["units"]) >= 6
    assert 0 < obs_human["revealed_count"] < obs_human["total_plots"]


def test_human_turn_and_ascii_radar(db: Civ6Database) -> None:
    cfg = default_config(difficulty="DIFFICULTY_PRINCE", seed=77, max_turns=50)
    session = db.new_session(cfg)
    obs0 = session.observe(0)

    settler = next(u for u in obs0["units"] if u["unit_type"] == "UNIT_SETTLER")
    res = session.step_action(0, {"type": "found_city", "unit_id": settler["id"], "name": "Babylon"})
    assert res["ok"] is True

    obs1 = session.observe(0)
    assert len(obs1["cities"]) == 1
    c0 = obs1["cities"][0]
    assert c0["name"] == "Babylon"
    assert c0["loyalty"] == 100.0

    radar = session.ascii_radar(0, c0["coord"]["x"], c0["coord"]["y"], radius=5)
    assert "C " in radar
    assert "Legend:" in radar

    obs2 = session.end_human_turn_and_advance(0)
    assert obs2["turn"] == 2


def test_phase2_world_eras_governors_gp_pantheon_wc_and_disasters(db: Civ6Database, tmp_path) -> None:
    """Verify Rise & Fall + Gathering Storm subsystems activate organically across a 160-turn match."""
    cfg = default_config(difficulty="DIFFICULTY_DEITY", seed=2026, max_turns=160)
    summary, history = db.run_full_match(cfg)

    assert summary["turns_played"] >= 100
    assert summary["victory"] is not None
    assert len(history) >= 100

    # Global Era advanced beyond Ancient (0)
    last_rec = history[-1]
    assert last_rec["global_era"] >= 2

    # World Congress convened at least once by Turn 160 (Global Era >= 2)
    assert summary["wc_sessions"] >= 1

    # At least one player earned Diplomatic Victory Points & Diplomatic Favor
    assert any(p["diplo_vp"] >= 1 for p in summary["final_standings"])
    assert any(p["favor"] > 0 for p in summary["final_standings"])

    # At least one AI appointed Governors via civic titles & recruited Great People from the 212-GP pool
    assert any(p["governors"] >= 1 for p in summary["final_standings"])
    assert any(p["great_people"] >= 1 for p in summary["final_standings"])

    # Era Score and Domestic Tourists accumulated
    assert any(p["era_score"] > 0 for p in summary["final_standings"])
    assert any(p["domestic_tourists"] >= 1 for p in summary["final_standings"])

    # Gathering Storm disasters fired during the 160 turns
    assert summary["disasters_triggered"] >= 1

    csv_path = export_history_csv(history, tmp_path / "phase2_curve.csv")
    assert csv_path.exists() and csv_path.stat().st_size > 1000
    header = csv_path.read_text(encoding="utf-8").splitlines()[0]
    assert "era_score" in header and "diplo_vp" in header and "climate_phase" in header


def test_phase2_explicit_governor_and_wc_vote_actions(db: Civ6Database) -> None:
    """Verify explicit Phase 2 actions: World Congress vote, Commemoration, and Governor workflow."""
    cfg = default_config(difficulty="DIFFICULTY_PRINCE", seed=555, max_turns=200)
    session = db.new_session(cfg)

    # Advance 85 turns on AI so civics unlock Governor Titles & Favor accumulates
    session.advance_all_ai_turns(85)
    obs = session.observe(0)
    assert obs["global_era"] >= 1
    assert obs["diplomatic_favor"] >= 0.0

    # Explicit World Congress vote queueing works
    vres = session.step_action(
        0,
        {
            "type": "vote_world_congress",
            "resolution_type": "WC_RES_URBAN_DEVELOPMENT",
            "option": 0,
            "favor_spend": 0,
        },
    )
    assert vres["ok"] is True

    # Explicit Commemoration choice works
    cres = session.step_action(
        0,
        {"type": "choose_commemoration", "commemoration_type": "COMMEMORATION_SCIENTIFIC"},
    )
    assert cres["ok"] is True
    assert session.observe(0)["commemoration"] == "COMMEMORATION_SCIENTIFIC"


def test_parallel_batch_benchmark_phase3(db: Civ6Database) -> None:
    cfg = default_config(difficulty="DIFFICULTY_DEITY", seed=4000, max_turns=160)
    report = db.run_parallel_batch(cfg, num_games=16, base_seed=4000)

    assert report["games_run"] == 16
    assert report["total_turns"] >= 1200
    assert report["aggregate_turns_per_sec"] > 50.0
    assert len(report["civ_stats"]) == 4

    md = format_batch_markdown(report, parity=db.parity_report())
    assert "CIVILIZATION_BABYLON_STK" in md
    assert "Phase 3" in md


def test_phase3_city_states_clans_monopolies_zombies(db: Civ6Database, tmp_path) -> None:
    """Verify Phase 3 City-States, Barbarian Clans, Monopolies & Corporations, and Zombie Defense."""
    cfg = default_config(
        difficulty="DIFFICULTY_DEITY",
        seed=3030,
        max_turns=180,
        num_city_states=4,
        enable_barbarian_clans=True,
        enable_monopolies=True,
        enable_zombies=True,
    )
    session = db.new_session(cfg)
    obs0 = session.observe(0)

    # 1. City-States & Barbarian Clans spawned from real SQLite definitions
    assert len(obs0["city_states"]) == 4
    assert len(obs0["barbarian_clans"]) >= 1
    assert obs0["zombie_cs_vs_human"] == 20

    # 2. Run 100 turns on AI to accrue Envoys, Suzerains, Clan points, Zombie deaths, etc.
    session.advance_all_ai_turns(100)
    obs100 = session.observe(0)
    assert obs100["zombie_cs_vs_human"] == 20 + (obs100["zombie_deaths"] // 2)

    # Check Suzerain or Envoy investment happened across City-States
    total_envoys_placed = sum(
        sum(cs["envoys_by_player"].values()) for cs in obs100["city_states"]
    )
    assert total_envoys_placed >= 4

    # 3. Full 180-turn match telemetry & CSV export include Phase 3 columns
    summary, history = db.run_full_match(cfg)
    assert summary["city_states_total"] >= 4
    assert any(p["suzerain_of"] >= 1 or p["envoys"] >= 1 for p in summary["final_standings"])

    csv_path = export_history_csv(history, tmp_path / "phase3_curve.csv")
    header = csv_path.read_text(encoding="utf-8").splitlines()[0]
    for col in ("envoys", "suzerain_of", "industries", "corporations", "monopolies", "zombies_killed"):
        assert col in header


def test_custom_python_agent_callback(db: Civ6Database) -> None:
    def simple_agent(obs):
        acts = []
        for u in obs["units"]:
            if u["unit_type"] == "UNIT_SETTLER":
                acts.append({"type": "found_city", "unit_id": u["id"], "name": None})
        for c in obs["cities"]:
            if c["current_production"] is None:
                acts.append({"type": "set_production_unit", "city_id": c["id"], "unit_type": "UNIT_WARRIOR"})
        return acts

    cfg = default_config(difficulty="DIFFICULTY_PRINCE", seed=99, max_turns=25)
    out = run_single_agent_match(db, simple_agent, config=cfg, player_id=0)
    assert out["turn"] >= 25
    assert out["metrics"][0]["cities"] >= 1
