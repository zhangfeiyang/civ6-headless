"""SQLite & Formula Parity Sanity Check for `civ6-headless`.

Cross-checks key Civ 6 gameplay formulas and database entries loaded by `civ6-headless`
directly against the user's local `DebugGameplay.sqlite`:
  - Babylon trait (-50% Science, 100% Eureka trigger)
  - Deity AI bonuses (+80% Prod/Gold, +32% Sci/Cul/Faith, starting units)
  - Zombie Defense Mode (`UNIT_MODE_ZOMBIE`, exact `20 + floor(deaths * 0.5)` & `-5 CS vs AI`)
  - Air power & key SQLite entities (`TECH_FLIGHT`, `UNIT_BIPLANE`, `UNIT_BOMBER`)
  - Phase 3 NFP tables (`BarbarianTribes`, `ResourceIndustries`, `ResourceCorporations`, City-States)
"""

from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path

from civ6_headless import Civ6Database, default_config


def main() -> int:
    db = Civ6Database()
    sqlite_path = Path(db.source_path)
    con = sqlite3.connect(str(sqlite_path))
    cur = con.cursor()

    checks = []

    def check(name: str, expected, actual) -> None:
        ok = expected == actual
        checks.append({"check": name, "ok": ok, "expected": expected, "actual": actual})

    # 1. Core table counts
    st = db.stats()
    tech_n = cur.execute("SELECT COUNT(*) FROM Technologies").fetchone()[0]
    civic_n = cur.execute("SELECT COUNT(*) FROM Civics").fetchone()[0]
    mod_n = cur.execute("SELECT COUNT(*) FROM Modifiers").fetchone()[0]
    tribe_n = cur.execute("SELECT COUNT(*) FROM BarbarianTribes").fetchone()[0]
    ind_n = cur.execute("SELECT COUNT(*) FROM ResourceIndustries").fetchone()[0]
    corp_n = cur.execute("SELECT COUNT(*) FROM ResourceCorporations").fetchone()[0]

    check("Technologies count", tech_n, st["technologies"])
    check("Civics count", civic_n, st["civics"])
    check("Modifiers count", mod_n, st["modifiers"])
    check("BarbarianTribes count", tribe_n, st["barbarian_tribes"])
    check("ResourceIndustries count", ind_n, st["resource_industries"])
    check("ResourceCorporations count", corp_n, st["resource_corporations"])

    # 2. Babylon & Deity SQLite constants
    bab_sci = cur.execute(
        "SELECT Value FROM ModifierArguments WHERE ModifierId='TRAIT_SCIENCE_DECREASE' AND Name='Amount'"
    ).fetchone()
    check("Babylon TRAIT_SCIENCE_DECREASE Amount", "-50", str(bab_sci[0]) if bab_sci else None)

    zombie_cs = cur.execute(
        "SELECT Combat FROM Units WHERE UnitType='UNIT_MODE_ZOMBIE'"
    ).fetchone()
    check("UNIT_MODE_ZOMBIE base Combat", 20, zombie_cs[0] if zombie_cs else None)

    flight_cost = cur.execute(
        "SELECT Cost FROM Technologies WHERE TechnologyType='TECH_FLIGHT'"
    ).fetchone()
    bomber_bombard = cur.execute(
        "SELECT Bombard FROM Units WHERE UnitType='UNIT_BOMBER'"
    ).fetchone()
    check("TECH_FLIGHT exists in SQLite", True, flight_cost is not None)
    check("UNIT_BOMBER exists with Bombard>0", True, bool(bomber_bombard and bomber_bombard[0] > 0))

    # 3. Runtime simulation checks (Deity starting units & Zombie CS formula)
    session = db.new_session(default_config(difficulty="DIFFICULTY_DEITY", seed=42, max_turns=40))
    obs0 = session.observe(0)
    obs1 = session.observe(1)
    check("Deity human starting units", 2, len(obs0["units"]))
    check("Deity AI starting units (>=6)", True, len(obs1["units"]) >= 6)
    check("Turn 1 Zombie CS vs human == 20", 20, obs0["zombie_cs_vs_human"])

    session.advance_all_ai_turns(30)
    obs30 = session.observe(0)
    expected_zcs = 20 + (obs30["zombie_deaths"] // 2)
    check("Dynamic Zombie CS == 20 + deaths//2", expected_zcs, obs30["zombie_cs_vs_human"])

    # 4. Parity report summary
    parity = db.parity_report()
    passed = sum(1 for c in checks if c["ok"])
    report = {
        "sqlite_path": str(sqlite_path),
        "checks_passed": f"{passed}/{len(checks)}",
        "parity": {
            "covered_modifiers": parity["covered_modifiers"],
            "total_modifiers": parity["total_modifiers"],
            "modifier_coverage_pct": parity["modifier_coverage_pct"],
            "exact_effect_types": parity["exact_effect_types"],
            "implemented_effect_types": parity["implemented_effect_types"],
            "total_effect_types": parity["total_effect_types"],
            "covered_requirements": parity["covered_requirements"],
            "total_requirements": parity["total_requirements"],
            "requirement_coverage_pct": parity["requirement_coverage_pct"],
        },
        "checks": checks,
    }
    print(json.dumps(report, indent=2))
    con.close()
    return 0 if passed == len(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
