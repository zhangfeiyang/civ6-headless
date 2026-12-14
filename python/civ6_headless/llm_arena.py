"""Universal LLM Arena & Controlled Benchmark Harness for `civ6-headless`.

Supports:
  - OpenAI-compatible gateways (Agnes AI `https://apihub.agnes-ai.com/v1`, OpenRouter, vLLM, etc.)
  - Official Google Gemini API via `google-genai` Interactions API
    (`gemini-4-carbon`, `gemini-4-neon`, `gemini-4-hydrogen`)
  - Built-in Rust heuristic AI (`baseline_rust`) as a deterministic control reference

Every contender in an arena benchmark runs under strictly identical settings:
same chosen civilization, same rival civilizations, same difficulty/speed/NFP modes,
same map seeds, same Fog-of-War briefing format, same JSON action schema, and the
same shared Tactical Officer for low-level unit movement.
"""

from __future__ import annotations

import concurrent.futures
import json
import math
import os
import re
import sqlite3
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

from civ6_headless import Civ6Database, Civ6Session, default_config


# ---------------------------------------------------------------------------
# Environment / Credentials Loader (never prints or logs secret values)
# ---------------------------------------------------------------------------

def load_api_key(env_var: str) -> str:
    """Resolve an API key from process env or `~/.env` without echoing it."""
    val = os.environ.get(env_var, "").strip()
    if val:
        return val
    env_file = Path.home() / ".env"
    if env_file.exists():
        for line in env_file.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            if k.strip() == env_var:
                return v.strip().strip('"').strip("'")
    raise RuntimeError(
        f"Missing required credential `{env_var}` (not found in environment or {env_file})."
    )


# ---------------------------------------------------------------------------
# Dynamic SQLite Rule Catalog (zero hardcoded Civ 6 tables)
# ---------------------------------------------------------------------------

class RuleCatalog:
    """Reads legal entity prerequisites directly from the user's DebugGameplay.sqlite."""

    def __init__(self, sqlite_path: str) -> None:
        con = sqlite3.connect(sqlite_path)
        cur = con.cursor()

        self.governments: Dict[str, Tuple[Optional[str], int]] = {}
        gov_slots: Dict[str, int] = {}
        for gt, n in cur.execute("SELECT GovernmentType, SUM(NumSlots) FROM Government_SlotCounts GROUP BY GovernmentType"):
            gov_slots[gt] = int(n or 2)
        for gt, req in cur.execute("SELECT GovernmentType, PrereqCivic FROM Governments"):
            self.governments[gt] = (req, gov_slots.get(gt, 2))

        self.policies: List[Tuple[str, Optional[str], str]] = cur.execute(
            "SELECT PolicyType, PrereqCivic, GovernmentSlotType FROM Policies"
        ).fetchall()

        self.units: Dict[str, Dict[str, Any]] = {}
        for row in cur.execute(
            "SELECT UnitType, PrereqTech, PrereqCivic, PrereqDistrict, Combat, RangedCombat, Bombard, Range, Cost, FoundCity, BuildCharges, MakeTradeRoute, CanTrain, TraitType, PurchaseYield "
            "FROM Units"
        ):
            self.units[row[0]] = {
                "unit_type": row[0],
                "prereq_tech": row[1],
                "prereq_civic": row[2],
                "prereq_district": row[3],
                "combat": row[4] or 0,
                "ranged_combat": row[5] or 0,
                "bombard": row[6] or 0,
                "range": row[7] or 0,
                "cost": row[8] or 0,
                "found_city": bool(row[9]),
                "build_charges": row[10] or 0,
                "make_trade_route": bool(row[11]),
                "can_train": bool(row[12]),
                "trait_type": row[13],
                "purchase_yield": row[14],
            }

        self.buildings: Dict[str, Dict[str, Any]] = {}
        for row in cur.execute(
            "SELECT BuildingType, PrereqTech, PrereqCivic, PrereqDistrict, Cost, IsWonder, TraitType "
            "FROM Buildings"
        ):
            self.buildings[row[0]] = {
                "building_type": row[0],
                "prereq_tech": row[1],
                "prereq_civic": row[2],
                "prereq_district": row[3],
                "cost": row[4] or 0,
                "is_wonder": bool(row[5]),
                "trait_type": row[6],
            }

        self.districts: Dict[str, Dict[str, Any]] = {}
        for row in cur.execute(
            "SELECT DistrictType, PrereqTech, PrereqCivic, Cost, TraitType FROM Districts"
        ):
            self.districts[row[0]] = {
                "district_type": row[0],
                "prereq_tech": row[1],
                "prereq_civic": row[2],
                "cost": row[3] or 0,
                "trait_type": row[4],
            }

        self.governors: Dict[str, List[str]] = {}
        for (gt,) in cur.execute("SELECT GovernorType FROM Governors"):
            self.governors[gt] = []
        for gt, pt in cur.execute(
            "SELECT GovernorType, GovernorPromotion FROM GovernorPromotionSets"
        ):
            self.governors.setdefault(gt, []).append(pt)

        self.pantheons: List[str] = [
            r[0]
            for r in cur.execute(
                "SELECT BeliefType FROM Beliefs WHERE BeliefClassType='BELIEF_CLASS_PANTHEON'"
            )
        ]
        self.follower_beliefs: List[str] = [
            r[0]
            for r in cur.execute(
                "SELECT BeliefType FROM Beliefs WHERE BeliefClassType='BELIEF_CLASS_FOLLOWER'"
            )
        ]
        self.commemorations: List[str] = [
            r[0] for r in cur.execute("SELECT CommemorationType FROM CommemorationTypes")
        ]
        self.space_projects: List[Tuple[str, Optional[str]]] = cur.execute(
            "SELECT ProjectType, PrereqTech FROM Projects WHERE SpaceRace=1"
        ).fetchall()
        self.resolutions: List[str] = [
            r[0] for r in cur.execute("SELECT ResolutionType FROM Resolutions")
        ]
        con.close()

    def unlocked_governments(self, civics: set[str]) -> List[str]:
        return [
            f"{g}(slots={slots})"
            for g, (req, slots) in self.governments.items()
            if not req or req in civics
        ]

    def government_slots(self, gov_type: str) -> int:
        return self.governments.get(gov_type, (None, 2))[1]

    def unlocked_policies(self, civics: set[str], limit: int = 24) -> List[str]:
        preferred = [
            "POLICY_URBAN_PLANNING",
            "POLICY_GOD_KING",
            "POLICY_DISCIPLINE",
            "POLICY_AGOGE",
            "POLICY_COLONIZATION",
            "POLICY_ILKUM",
            "POLICY_SERFDOM",
            "POLICY_FEUDAL_CONTRACT",
            "POLICY_NATURAL_PHILOSOPHY",
            "POLICY_SCRIPTURE",
            "POLICY_CONSCRIPTIONS",
            "POLICY_CONSCRIPTION",
            "POLICY_CARAVANSARIES",
            "POLICY_MERITOCRACY",
            "POLICY_RATIONALISM",
            "POLICY_PROFESSIONAL_ARMY",
            "POLICY_MANEUVER",
            "POLICY_LIME",
            "POLICY_LIMES",
            "POLICY_CHIVALRY",
            "POLICY_CRAFTSMEN",
            "POLICY_FIVE_YEAR_PLAN",
            "POLICY_FREE_MARKET",
            "POLICY_INTERNATIONAL_SPACE_AGENCY",
        ]
        avail = {p for p, req, _ in self.policies if not req or req in civics}
        out = [p for p in preferred if p in avail]
        for p in sorted(avail):
            if p not in out and len(out) < limit:
                out.append(p)
        return out[:limit]

    def trainable_units(self, techs: set[str], civics: set[str]) -> List[str]:
        cands = []
        for ut, ud in self.units.items():
            if not ud["can_train"] or ud["trait_type"] is not None:
                continue
            if ud["prereq_tech"] and ud["prereq_tech"] not in techs:
                continue
            if ud["prereq_civic"] and ud["prereq_civic"] not in civics:
                continue
            if ud["prereq_district"] and ud["prereq_district"] not in (
                "DISTRICT_CITY_CENTER",
                "DISTRICT_ENCAMPMENT",
                "DISTRICT_HOLY_SITE",
                "DISTRICT_AERODROME",
            ):
                continue
            cands.append(ud)
        # Always surface core civilian units + top combat/ranged/bombard units
        civs = [u["unit_type"] for u in cands if u["unit_type"] in ("UNIT_SETTLER", "UNIT_BUILDER", "UNIT_TRADER", "UNIT_SCOUT", "UNIT_MISSIONARY", "UNIT_APOSTLE")]
        mil = sorted(
            [u for u in cands if u["combat"] > 0 or u["ranged_combat"] > 0 or u["bombard"] > 0],
            key=lambda x: max(x["combat"], x["ranged_combat"], x["bombard"]),
            reverse=True,
        )[:10]
        return civs + [u["unit_type"] for u in mil if u["unit_type"] not in civs]

    def buildable_districts(self, city: Dict[str, Any], techs: set[str], civics: set[str]) -> List[str]:
        existing = {d["district_type"] for d in city.get("districts", [])}
        wanted = [
            "DISTRICT_CAMPUS",
            "DISTRICT_HOLY_SITE",
            "DISTRICT_COMMERCIAL_HUB",
            "DISTRICT_INDUSTRIAL_ZONE",
            "DISTRICT_ENCAMPMENT",
            "DISTRICT_THEATER",
            "DISTRICT_HARBOR",
            "DISTRICT_AERODROME",
            "DISTRICT_GOVERNMENT",
            "DISTRICT_DIPLOMATIC_QUARTER",
            "DISTRICT_ENTERTAINMENT_COMPLEX",
            "DISTRICT_SPACEPORT",
        ]
        out = []
        for dt in wanted:
            if dt in existing:
                continue
            dd = self.districts.get(dt)
            if not dd or dd["trait_type"] is not None:
                continue
            if dd["prereq_tech"] and dd["prereq_tech"] not in techs:
                continue
            if dd["prereq_civic"] and dd["prereq_civic"] not in civics:
                continue
            out.append(dt)
        return out

    def buildable_buildings(self, city: Dict[str, Any], techs: set[str], civics: set[str]) -> List[str]:
        existing_b = set(city.get("buildings", []))
        completed_d = {d["district_type"] for d in city.get("districts", []) if d.get("completed")}
        out = []
        for bt, bd in self.buildings.items():
            if bt in existing_b or bd["trait_type"] is not None:
                continue
            if bd["prereq_tech"] and bd["prereq_tech"] not in techs:
                continue
            if bd["prereq_civic"] and bd["prereq_civic"] not in civics:
                continue
            pd = bd["prereq_district"]
            if pd and pd not in completed_d:
                continue
            out.append((0 if not bd["is_wonder"] else 1, bd["cost"], bt))
        out.sort()
        return [bt for _, _, bt in out[:16]]


# ---------------------------------------------------------------------------
# Hex Math Helpers (mirrors src/hex.rs odd-r cylinder grid)
# ---------------------------------------------------------------------------

def wrap_x(x: int, w: int, wrap: bool = True) -> int:
    return x % w if wrap else max(0, min(w - 1, x))


def oddr_to_cube(x: int, y: int) -> Tuple[int, int, int]:
    q = x - (y - (y & 1)) // 2
    r = y
    s = -q - r
    return q, r, s


def hex_distance(a: Tuple[int, int], b: Tuple[int, int], w: int, wrap: bool = True) -> int:
    def d(ax: int, ay: int, bx: int, by: int) -> int:
        q1, r1, s1 = oddr_to_cube(ax, ay)
        q2, r2, s2 = oddr_to_cube(bx, by)
        return max(abs(q1 - q2), abs(r1 - r2), abs(s1 - s2))

    best = d(a[0], a[1], b[0], b[1])
    if wrap:
        best = min(best, d(a[0] + w, a[1], b[0], b[1]), d(a[0] - w, a[1], b[0], b[1]))
    return best


def hex_neighbors(x: int, y: int, w: int, h: int, wrap: bool = True) -> List[Tuple[int, int]]:
    offsets = (
        [(1, 0), (1, -1), (0, -1), (-1, 0), (0, 1), (1, 1)]
        if (y & 1) == 1
        else [(1, 0), (0, -1), (-1, -1), (-1, 0), (-1, 1), (0, 1)]
    )
    out = []
    for dx, dy in offsets:
        ny = y + dy
        if 0 <= ny < h:
            nx = wrap_x(x + dx, w, wrap) if wrap else x + dx
            if 0 <= nx < w:
                out.append((nx, ny))
    return out


def hex_ring_candidates(cx: int, cy: int, w: int, h: int, max_r: int = 2, wrap: bool = True) -> List[Tuple[int, int]]:
    visited = {(cx, cy)}
    frontier = [(cx, cy)]
    out: List[Tuple[int, int]] = []
    for _ in range(max_r):
        nxt = []
        for fx, fy in frontier:
            for nb in hex_neighbors(fx, fy, w, h, wrap):
                if nb not in visited:
                    visited.add(nb)
                    out.append(nb)
                    nxt.append(nb)
        frontier = nxt
    return out


# ---------------------------------------------------------------------------
# LLM Client Abstraction (OpenAI-Compatible + Official Gemini 4 Interactions API)
# ---------------------------------------------------------------------------

@dataclass
class ContenderSpec:
    name: str
    provider: str  # "openai_compat" | "gemini" | "baseline_rust" | "baseline_naive"
    model: str
    base_url: Optional[str] = None
    api_key_env: Optional[str] = None
    thinking_level: Optional[str] = None
    max_tokens: int = 4096


@dataclass
class LLMCallStats:
    calls: int = 0
    errors: int = 0
    valid_json_calls: int = 0
    prompt_tokens: int = 0
    completion_tokens: int = 0
    total_latency_ms: float = 0.0
    actions_attempted: int = 0
    actions_succeeded: int = 0

    @property
    def avg_latency_ms(self) -> float:
        return self.total_latency_ms / self.calls if self.calls else 0.0

    @property
    def valid_json_pct(self) -> float:
        return (self.valid_json_calls / self.calls * 100.0) if self.calls else 100.0

    @property
    def action_success_pct(self) -> float:
        return (self.actions_succeeded / self.actions_attempted * 100.0) if self.actions_attempted else 0.0


SYSTEM_PROMPT = """You are a Grandmaster Civilization VI (Gathering Storm + New Frontier Pass) AI Strategist playing on Deity difficulty in a headless exact-rules simulator.

CRITICAL STRATEGIC PRINCIPLES (DEITY):
1. Early survival & expansion: Found your capital Turn 1, expand to 3-5 strong cities early, train enough combat units to fend off Deity neighbors, Barbarians, and Zombies (whose strength scales as 20 + floor(deaths/2)).
2. Babylon synergy (if playing CIVILIZATION_BABYLON_STK): Science is -50%, but Eurekas grant 100% of a technology immediately! Prioritize builders, mines, campuses, walls, and military/tech boosts.
3. District & economy snowball: Build Campus/Commercial Hub/Industrial Zone/Holy Site early, slot high-impact Policy Cards, switch Government as soon as unlocked, and USE YOUR GOLD TREASURY actively (`purchase_unit` / `purchase_building`) instead of hoarding unspent Gold!
4. Phase 2 & 3 multipliers: Appoint/assign/promote Governors, claim a Pantheon early, recruit affordable Great People, choose Commemorations, invest Envoys to secure 3+ Envoy City-State Suzerainty (+1 Favor/turn + Suzerain traits), hire cheap units or bribe Barbarian Clans when gold permits, and vote in World Congress.
5. Victory execution: Commit decisively to a winning path (Score, Domination, Science, Religious, Cultural, or Diplomatic) based on your strength vs rivals. Declare war ONLY when militarily advantaged or defending; make peace if losing a war.

OUTPUT FORMAT:
Return ONLY a single valid JSON object (no markdown fences, no prose outside JSON) matching this exact structure:
{
  "reasoning": "concise 1-2 sentence strategic rationale",
  "victory_focus": "SCORE | DOMINATION | SCIENCE | RELIGIOUS | CULTURAL | DIPLOMATIC",
  "military_posture": "EXPAND | DEFEND | AGGRESSIVE_CONQUEST | BALANCED",
  "focus_war_target": null or integer player_id,
  "set_research": "TECH_..." or null,
  "set_civic": "CIVIC_..." or null,
  "set_government": "GOVERNMENT_..." or null,
  "set_policies": ["POLICY_..."],
  "city_orders": [
    {"city_id": 1, "kind": "unit|building|district|project|purchase_unit|purchase_building", "item": "EXACT_SQLITE_TYPE"}
  ],
  "diplomacy_orders": [
    {"action": "declare_war|make_peace|send_delegation", "target_player": 1}
  ],
  "phase2_orders": {
    "appoint_governor": null or "GOVERNOR_...",
    "assign_governor": null or {"governor_type": "GOVERNOR_...", "city_id": 1},
    "promote_governor": null or {"governor_type": "GOVERNOR_...", "promotion_type": "GOVERNOR_PROMOTION_..."},
    "choose_pantheon": null or "BELIEF_...",
    "found_religion": null or {"name": "MyFaith", "belief": "BELIEF_..."},
    "recruit_gp_classes": ["GREAT_PERSON_CLASS_..."],
    "choose_commemoration": null or "COMMEMORATION_...",
    "spy_mission": null or {"op_type": "UNITOPERATION_SPY_SIPHON_FUNDS", "target_city": 5},
    "wc_vote": null or {"resolution_type": "WC_RES_...", "option": 0, "favor_spend": 20}
  },
  "phase3_orders": {
    "send_envoys": [1],
    "levy_city_state": null or 1,
    "clan_action": null or {"action": "hire|bribe|incite", "clan_id": 1, "target_player": 2},
    "zombie_project": null or {"city_id": 1, "project_type": "PROJECT_CONVERT_ZOMBIES_SCIENCE"}
  }
}
Use ONLY exact IDs provided in the current turn's Legal Options."""


def _extract_json_object(raw: str) -> Dict[str, Any]:
    raw = (raw or "").strip()
    if raw.startswith("```"):
        raw = re.sub(r"^```(?:json)?\s*", "", raw)
        raw = re.sub(r"\s*```$", "", raw)
    try:
        obj = json.loads(raw)
        return obj if isinstance(obj, dict) else {}
    except Exception:
        m = re.search(r"\{.*\}", raw, flags=re.S)
        if m:
            try:
                obj = json.loads(m.group(0))
                return obj if isinstance(obj, dict) else {}
            except Exception:
                return {}
        return {}


class LLMBrain:
    """Thin client dispatching to OpenAI-compatible endpoints or Gemini 4 Interactions API."""

    def __init__(self, spec: ContenderSpec) -> None:
        self.spec = spec
        self.api_key = load_api_key(spec.api_key_env) if spec.api_key_env else ""
        self._genai_client = None
        if spec.provider == "gemini":
            from google import genai  # type: ignore

            self._genai_client = genai.Client(api_key=self.api_key)

    def decide(self, briefing_text: str, stats: LLMCallStats) -> Dict[str, Any]:
        if self.spec.provider == "openai_compat":
            return self._call_openai_compat(briefing_text, stats)
        elif self.spec.provider == "gemini":
            return self._call_gemini(briefing_text, stats)
        return {}

    def _call_openai_compat(self, briefing_text: str, stats: LLMCallStats) -> Dict[str, Any]:
        url = f"{(self.spec.base_url or '').rstrip('/')}/chat/completions"
        payload = {
            "model": self.spec.model,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": briefing_text},
            ],
            "response_format": {"type": "json_object"},
            "max_tokens": self.spec.max_tokens,
        }
        data = json.dumps(payload).encode("utf-8")
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "User-Agent": "civ6-headless-arena/0.1",
        }

        last_err = None
        for attempt in range(3):
            t0 = time.perf_counter()
            try:
                req = urllib.request.Request(url, data=data, headers=headers, method="POST")
                with urllib.request.urlopen(req, timeout=120) as resp:
                    body = json.loads(resp.read().decode("utf-8"))
                dt = (time.perf_counter() - t0) * 1000.0
                stats.calls += 1
                stats.total_latency_ms += dt
                usage = body.get("usage") or {}
                stats.prompt_tokens += int(usage.get("prompt_tokens", 0) or 0)
                stats.completion_tokens += int(usage.get("completion_tokens", 0) or 0)
                content = body.get("choices", [{}])[0].get("message", {}).get("content", "")
                parsed = _extract_json_object(content)
                if parsed:
                    stats.valid_json_calls += 1
                return parsed
            except urllib.error.HTTPError as e:
                last_err = f"HTTP {e.code}: {e.read().decode('utf-8', 'ignore')[:200]}"
                if e.code in (429, 500, 502, 503, 504):
                    time.sleep(1.5 * (attempt + 1))
                    continue
                break
            except Exception as e:
                last_err = str(e)
                time.sleep(1.0 * (attempt + 1))
        stats.errors += 1
        return {"_error": last_err}

    def _call_gemini(self, briefing_text: str, stats: LLMCallStats) -> Dict[str, Any]:
        assert self._genai_client is not None
        gen_cfg: Dict[str, Any] = {"max_output_tokens": self.spec.max_tokens}
        if self.spec.thinking_level:
            gen_cfg["thinking_level"] = self.spec.thinking_level

        last_err = None
        for attempt in range(3):
            t0 = time.perf_counter()
            try:
                interaction = self._genai_client.interactions.create(
                    model=self.spec.model,
                    system_instruction=SYSTEM_PROMPT,
                    input=briefing_text,
                    generation_config=gen_cfg,
                    response_format={"type": "text", "mime_type": "application/json"},
                    store=False,
                )
                dt = (time.perf_counter() - t0) * 1000.0
                stats.calls += 1
                stats.total_latency_ms += dt
                usage = getattr(interaction, "usage", None)
                if usage is not None:
                    stats.prompt_tokens += int(getattr(usage, "total_input_tokens", 0) or 0)
                    stats.completion_tokens += int(getattr(usage, "total_output_tokens", 0) or 0)
                parsed = _extract_json_object(getattr(interaction, "output_text", "") or "")
                if parsed:
                    stats.valid_json_calls += 1
                return parsed
            except Exception as e:
                last_err = str(e)
                time.sleep(1.5 * (attempt + 1))
        stats.errors += 1
        return {"_error": last_err}


# ---------------------------------------------------------------------------
# Fog-of-War Strategic Briefing Builder
# ---------------------------------------------------------------------------

def build_turn_briefing(
    obs: Dict[str, Any],
    catalog: RuleCatalog,
    prev_plan: Dict[str, Any],
    last_feedback: List[str],
) -> str:
    techs = set(obs.get("techs_unlocked", []))
    civics = set(obs.get("civics_unlocked", []))
    cities = obs.get("cities", [])
    units = obs.get("units", [])

    unit_counts: Dict[str, int] = {}
    for u in units:
        unit_counts[u["unit_type"]] = unit_counts.get(u["unit_type"], 0) + 1

    city_lines = []
    for c in cities:
        dists = [f"{d['district_type']}{'' if d['completed'] else '(WIP)'}" for d in c.get("districts", []) if d["district_type"] != "DISTRICT_CITY_CENTER"]
        build_d = catalog.buildable_districts(c, techs, civics)[:8]
        build_b = catalog.buildable_buildings(c, techs, civics)[:8]
        city_lines.append(
            f"  - C{c['id']} {c['name']} @({c['coord']['x']},{c['coord']['y']}) Pop={c['population']} "
            f"HP={c['hp']}/{c['max_hp']} Walls={c['wall_hp']} Loyalty={c['loyalty']:.0f} "
            f"Prod={c['current_production']} Dists={dists} | CanDistrict={build_d} | CanBldg={build_b}"
        )

    diplo_lines = []
    for k, rel in sorted(obs.get("diplomacy", {}).items(), key=lambda kv: int(kv[0])):
        if rel.get("met"):
            diplo_lines.append(
                f"  - P{k}: at_war={rel.get('at_war')} delegation={rel.get('delegation_sent')} opinion={rel.get('opinion', 0)}"
            )

    vis_cities = [
        f"P{ec['owner']} C{ec['id']}({ec['name']})@({ec['coord']['x']},{ec['coord']['y']}) Pop={ec['population']} Walls={ec['wall_hp']} war={ec['at_war']}"
        for ec in obs.get("visible_enemy_cities", [])[:8]
    ]
    vis_enemies = len([eu for eu in obs.get("visible_enemy_units", []) if eu.get("at_war") or eu.get("is_barbarian")])

    cs_lines = []
    for cs in obs.get("city_states", []):
        if not cs.get("alive"):
            continue
        em = cs.get("envoys_by_player", {})
        mine = em.get(str(obs["player_id"]), em.get(obs["player_id"], 0))
        top = max(em.values()) if em else 0
        cs_lines.append(
            f"  - CS#{cs['id']} {cs['civ_type']} ({cs['category']}) my_envoys={mine} top={top} suz=P{cs['suzerain']}"
        )

    clans = [
        f"Clan#{cl['id']}({cl['tribe_type']}, pts={cl['conversion_points']:.0f}/{cl['conversion_threshold']:.0f})"
        for cl in obs.get("barbarian_clans", [])
        if cl.get("active")
    ][:6]

    # Governor legal moves
    gov_owned = obs.get("governors", {})
    avail_govs = [g for g in catalog.governors if g not in gov_owned]
    promo_opts = []
    for gt, gs in gov_owned.items():
        owned_p = set(gs.get("promotions", []))
        for pr in catalog.governors.get(gt, []):
            if pr not in owned_p:
                promo_opts.append(f"{gt}:{pr}")
                break

    space_avail = [p for p, req in catalog.space_projects if not req or req in techs]

    # Affordable Gold purchases (approximate Civ 6 formula: cost * 4 * speed_mult)
    gold = float(obs.get("gold", 0.0))
    trainable = catalog.trainable_units(techs, civics)
    afford_units = [
        f"{ut}({int(catalog.units[ut]['cost'] * 4)}G)"
        for ut in trainable
        if catalog.units.get(ut, {}).get("cost", 0) > 0 and catalog.units[ut]["cost"] * 4 <= gold
    ][:8]

    gov_slots = catalog.government_slots(obs.get("government", "GOVERNMENT_CHIEFDOM"))
    gov_titles = int(obs.get("available_governor_titles", 0))
    envoys_avail = int(obs.get("envoys", 0))
    faith = float(obs.get("faith", 0.0))

    parts = [
        f"TURN {obs['turn']}/{obs['max_turns']} | YOU=P{obs['player_id']} {obs['civ_type']} ({obs['leader_type']})",
        f"ECONOMY: Gold={gold:.0f} ({obs['gpt']:+.1f}/t) | Sci={obs['science']:.1f}/t | Cul={obs['culture']:.1f}/t | Prod={obs['production']:.1f}/t | Faith={faith:.0f} | Mil={obs['military_strength']} | Score={obs['score']}",
        f"PROGRESS: Tech={obs['current_tech']} ({len(techs)} done) | Civic={obs['current_civic']} ({len(civics)} done) | Gov={obs['government']}(max_policies={gov_slots}) | Policies={obs['slotted_policies']}",
        f"ERA & VICTORY: Era={obs['global_era']} Age={obs['age']} EraScore={obs['era_score']} Commemoration={obs['commemoration']} | GovTitles={gov_titles} | Pantheon={obs['pantheon']} Religion={obs['founded_religion']} | Tourists={obs['visiting_tourists']}/{obs['domestic_tourists']} | DVP={obs['diplo_vp']}/20 Favor={obs['diplomatic_favor']:.0f} WC_Next=T{obs['wc_next_session']} | Climate=P{obs['climate_phase']}",
        f"NFP MODES: Envoys={envoys_avail} Suzerain={obs['suzerain_count']} | Industries={obs['industries_built']} Corps={obs['corporations_built']} Monopolies={obs['monopolies_held']} | Zombies: Deaths={obs['zombie_deaths']} CS={obs['zombie_cs_vs_human']} Killed={obs['zombies_killed']} | HostilesVisible={vis_enemies}",
        f"UNITS ({len(units)}): {unit_counts}",
        "CITIES:\n" + ("\n".join(city_lines) if city_lines else "  (None yet - Settler will found T1)"),
        "MET RIVALS:\n" + ("\n".join(diplo_lines) if diplo_lines else "  (None met yet)"),
        f"VISIBLE RIVAL CITIES: {vis_cities[:6]}",
        "CITY-STATES:\n" + ("\n".join(cs_lines) if cs_lines else "  (None)"),
        f"ACTIVE BARBARIAN CLANS: {clans}",
        f"RECENT EVENTS: {obs.get('recent_events', [])[:5]}",
        "",
        "STRICT LEGAL OPTIONS THIS TURN (only issue orders when prerequisites below are met!):",
        f"- available_techs: {obs.get('available_techs', [])[:14]}",
        f"- available_civics: {obs.get('available_civics', [])[:12]}",
        f"- unlocked_governments (pass pure GOVERNMENT_* ID without '(slots=...)'): {catalog.unlocked_governments(civics)}",
        f"- unlocked_policies (pick AT MOST {gov_slots} policies for {obs['government']}): {catalog.unlocked_policies(civics, 18)}",
        f"- trainable_units: {trainable}",
        f"- affordable_gold_unit_purchases (pass pure UNIT_* ID): {afford_units}",
        f"- governor_actions (ONLY if GovTitles={gov_titles} > 0): appoint={avail_govs[:6] if gov_titles > 0 else []} | promote={promo_opts[:6] if gov_titles > 0 else []}",
        f"- pantheon_choices (ONLY if Faith>=25 & Pantheon=None): {catalog.pantheons[:10] if (faith >= 25 and obs.get('pantheon') is None) else []}",
        f"- commemorations (ONLY if Era>=1 & Commemoration=None): {catalog.commemorations[:8] if (obs.get('global_era', 0) >= 1 and obs.get('commemoration') is None) else []}",
        f"- envoys_to_spend_now: {envoys_avail} (ONLY set send_envoys up to {envoys_avail} integer CS IDs)",
        f"- clan_budget_ready: {gold >= 160} (set clan_action only if True and Clan# active)",
        f"- space_projects: {space_avail} | zombie_projects (only if Zombie within 4 hexes of city): ['PROJECT_CONVERT_ZOMBIES_SCIENCE', 'PROJECT_CONVERT_ZOMBIES_RELIGIOUS']",
        f"- previous_plan_focus: victory={prev_plan.get('victory_focus')} posture={prev_plan.get('military_posture')} target={prev_plan.get('focus_war_target')}",
    ]
    if last_feedback:
        parts.append(f"- last_action_feedback: {last_feedback[:5]}")
    return "\n".join(parts)


# ---------------------------------------------------------------------------
# Shared Deterministic Tactical Officer (obeys LLM strategic directive)
# ---------------------------------------------------------------------------

class StrategicExecutor:
    """Executes LLM strategic JSON orders + shared fog-of-war unit micro for player `pid`."""

    def __init__(
        self,
        catalog: RuleCatalog,
        map_width: int,
        map_height: int,
        wrap: bool = True,
    ) -> None:
        self.catalog = catalog
        self.w = map_width
        self.h = map_height
        self.wrap = wrap
        self.plan: Dict[str, Any] = {
            "victory_focus": "SCORE",
            "military_posture": "BALANCED",
            "focus_war_target": None,
        }
        self.last_feedback: List[str] = []
        self.improved_tiles: set[Tuple[int, int]] = set()

    def _do(self, session: Civ6Session, pid: int, act: Dict[str, Any], stats: Optional[LLMCallStats] = None, record: bool = False) -> Dict[str, Any]:
        if record and stats is not None:
            stats.actions_attempted += 1
        try:
            res = session.step_action(pid, act)
        except Exception as e:
            res = {"ok": False, "message": str(e)}
        if record and stats is not None:
            if res.get("ok"):
                stats.actions_succeeded += 1
            else:
                self.last_feedback.append(f"ERR {act.get('type')}: {res.get('message', '')[:70]}")
        return res

    def apply_llm_plan(
        self,
        session: Civ6Session,
        pid: int,
        plan: Dict[str, Any],
        obs: Dict[str, Any],
        stats: LLMCallStats,
    ) -> None:
        self.last_feedback = []
        if not plan or "_error" in plan:
            return
        for k in ("victory_focus", "military_posture", "focus_war_target", "reasoning"):
            if k in plan:
                self.plan[k] = plan[k]

        # 1. Tech & Civic
        if plan.get("set_research") and plan["set_research"] in obs.get("available_techs", []):
            self._do(session, pid, {"type": "set_research", "tech_type": plan["set_research"]}, stats, True)
        if plan.get("set_civic") and plan["set_civic"] in obs.get("available_civics", []):
            self._do(session, pid, {"type": "set_civic", "civic_type": plan["set_civic"]}, stats, True)

        # 2. Government & Policies
        gov = plan.get("set_government")
        if isinstance(gov, str):
            gov = gov.split("(")[0].strip()
        if gov and gov != obs.get("government"):
            self._do(session, pid, {"type": "set_government", "gov_type": gov}, stats, True)
        cur_gov = session.observe(pid).get("government", obs.get("government", "GOVERNMENT_CHIEFDOM"))
        max_slots = self.catalog.government_slots(cur_gov)
        pols = plan.get("set_policies")
        if isinstance(pols, list) and pols:
            clean_pols = [p.strip() for p in pols if isinstance(p, str)][:max_slots]
            if clean_pols and clean_pols != obs.get("slotted_policies"):
                self._do(session, pid, {"type": "set_policies", "policies": clean_pols}, stats, True)

        # 3. Diplomacy
        for d in plan.get("diplomacy_orders") or []:
            if not isinstance(d, dict):
                continue
            act_name = d.get("action")
            tp = d.get("target_player")
            if act_name in ("declare_war", "make_peace", "send_delegation") and isinstance(tp, int) and tp != pid:
                self._do(session, pid, {"type": act_name, "target_player": tp}, stats, True)

        # 4. Phase 2 Orders
        p2 = plan.get("phase2_orders") or {}
        if isinstance(p2, dict):
            if p2.get("appoint_governor"):
                self._do(session, pid, {"type": "appoint_governor", "governor_type": p2["appoint_governor"]}, stats, True)
            ag = p2.get("assign_governor")
            if isinstance(ag, dict) and ag.get("governor_type") and isinstance(ag.get("city_id"), int):
                self._do(
                    session,
                    pid,
                    {"type": "assign_governor", "governor_type": ag["governor_type"], "city_id": ag["city_id"]},
                    stats,
                    True,
                )
            pg = p2.get("promote_governor")
            if isinstance(pg, dict) and pg.get("governor_type") and pg.get("promotion_type"):
                self._do(
                    session,
                    pid,
                    {
                        "type": "promote_governor",
                        "governor_type": pg["governor_type"],
                        "promotion_type": pg["promotion_type"],
                    },
                    stats,
                    True,
                )
            if p2.get("choose_pantheon") and obs.get("pantheon") is None:
                self._do(session, pid, {"type": "choose_pantheon", "belief_type": p2["choose_pantheon"]}, stats, True)
            fr = p2.get("found_religion")
            if isinstance(fr, dict) and fr.get("name") and obs.get("founded_religion") is None:
                belief = fr.get("belief") or "BELIEF_WORK_ETHIC"
                self._do(session, pid, {"type": "found_religion", "name": str(fr["name"]), "beliefs": [belief]}, stats, True)
            for cls in p2.get("recruit_gp_classes") or []:
                if isinstance(cls, str):
                    self._do(session, pid, {"type": "recruit_great_person", "class_type": cls}, stats, True)
            if p2.get("choose_commemoration") and obs.get("commemoration") is None:
                self._do(
                    session,
                    pid,
                    {"type": "choose_commemoration", "commemoration_type": p2["choose_commemoration"]},
                    stats,
                    True,
                )
            sm = p2.get("spy_mission")
            if isinstance(sm, dict) and sm.get("op_type") and isinstance(sm.get("target_city"), int):
                self._do(
                    session,
                    pid,
                    {"type": "assign_spy_mission", "op_type": sm["op_type"], "target_city": sm["target_city"]},
                    stats,
                    True,
                )
            wv = p2.get("wc_vote")
            if isinstance(wv, dict) and wv.get("resolution_type"):
                self._do(
                    session,
                    pid,
                    {
                        "type": "vote_world_congress",
                        "resolution_type": wv["resolution_type"],
                        "option": int(wv.get("option", 0)) % 2,
                        "favor_spend": max(0, int(wv.get("favor_spend", 0))),
                    },
                    stats,
                    True,
                )

        # 5. Phase 3 Orders
        p3 = plan.get("phase3_orders") or {}
        if isinstance(p3, dict):
            for csid in p3.get("send_envoys") or []:
                if isinstance(csid, int):
                    self._do(session, pid, {"type": "send_envoy", "city_state_id": csid}, stats, True)
            if isinstance(p3.get("levy_city_state"), int):
                self._do(session, pid, {"type": "levy_city_state", "city_state_id": p3["levy_city_state"]}, stats, True)
            ca = p3.get("clan_action")
            if isinstance(ca, dict) and isinstance(ca.get("clan_id"), int):
                act = ca.get("action")
                if act == "hire":
                    self._do(session, pid, {"type": "clan_hire", "clan_id": ca["clan_id"]}, stats, True)
                elif act == "bribe":
                    self._do(session, pid, {"type": "clan_bribe", "clan_id": ca["clan_id"]}, stats, True)
                elif act == "incite" and isinstance(ca.get("target_player"), int):
                    self._do(
                        session,
                        pid,
                        {"type": "clan_incite", "clan_id": ca["clan_id"], "target_player": ca["target_player"]},
                        stats,
                        True,
                    )
            zp = p3.get("zombie_project")
            if isinstance(zp, dict) and isinstance(zp.get("city_id"), int) and zp.get("project_type"):
                self._do(
                    session,
                    pid,
                    {"type": "run_zombie_project", "city_id": zp["city_id"], "project_type": zp["project_type"]},
                    stats,
                    True,
                )

        # 6. City Production & Rush Purchases
        city_map = {c["id"]: c for c in obs.get("cities", [])}
        for co in plan.get("city_orders") or []:
            if not isinstance(co, dict):
                continue
            cid = co.get("city_id")
            kind = co.get("kind")
            item = co.get("item")
            if not isinstance(cid, int) or cid not in city_map or not isinstance(item, str):
                continue
            if kind == "unit":
                self._do(session, pid, {"type": "set_production_unit", "city_id": cid, "unit_type": item}, stats, True)
            elif kind == "building":
                self._do(session, pid, {"type": "set_production_building", "city_id": cid, "building_type": item}, stats, True)
            elif kind == "project":
                self._do(session, pid, {"type": "set_production_project", "city_id": cid, "project_type": item}, stats, True)
            elif kind == "purchase_unit":
                self._do(session, pid, {"type": "purchase_unit", "city_id": cid, "unit_type": item}, stats, True)
            elif kind == "purchase_building":
                self._do(session, pid, {"type": "purchase_building", "city_id": cid, "building_type": item}, stats, True)
            elif kind == "district":
                cc = city_map[cid]["coord"]
                placed = False
                for hx, hy in hex_ring_candidates(cc["x"], cc["y"], self.w, self.h, 2, self.wrap):
                    r = session.step_action(
                        pid,
                        {
                            "type": "set_production_district",
                            "city_id": cid,
                            "district_type": item,
                            "coord": {"x": hx, "y": hy},
                        },
                    )
                    if r.get("ok"):
                        placed = True
                        break
                stats.actions_attempted += 1
                if placed:
                    stats.actions_succeeded += 1
                else:
                    self.last_feedback.append(f"ERR district {item} in C{cid}: no valid tile")

    def execute_tactical_turn(self, session: Civ6Session, pid: int) -> None:
        """Shared deterministic tactical execution obeying `self.plan` on every turn."""
        obs = session.observe(pid)
        if not obs.get("alive") or obs.get("victory") is not None:
            return

        techs = set(obs.get("techs_unlocked", []))
        civics = set(obs.get("civics_unlocked", []))
        focus = str(self.plan.get("victory_focus") or "SCORE").upper()
        posture = str(self.plan.get("military_posture") or "BALANCED").upper()

        # Ensure research & civic never sit completely idle between review turns
        if obs.get("current_tech") is None and obs.get("available_techs"):
            self._do(session, pid, {"type": "set_research", "tech_type": obs["available_techs"][0]})
        if obs.get("current_civic") is None and obs.get("available_civics"):
            self._do(session, pid, {"type": "set_civic", "civic_type": obs["available_civics"][0]})

        # City Strikes against nearby hostiles
        hostiles = [
            eu for eu in obs.get("visible_enemy_units", []) if eu.get("at_war") or eu.get("is_barbarian")
        ]
        for c in obs.get("cities", []):
            if c.get("wall_hp", 0) > 0:
                cc = (c["coord"]["x"], c["coord"]["y"])
                in_rng = [
                    eu
                    for eu in hostiles
                    if hex_distance(cc, (eu["coord"]["x"], eu["coord"]["y"]), self.w, self.wrap) <= 2
                ]
                if in_rng:
                    tgt = min(in_rng, key=lambda e: e["hp"])
                    self._do(
                        session,
                        pid,
                        {"type": "city_strike", "city_id": c["id"], "target": tgt["coord"]},
                    )

        # Idle city production fallback strictly guided by LLM's `victory_focus` & `military_posture`
        cities = obs.get("cities", [])
        units = obs.get("units", [])
        n_settlers = sum(1 for u in units if u["unit_type"] == "UNIT_SETTLER")
        n_builders = sum(1 for u in units if u["unit_type"] == "UNIT_BUILDER")
        n_combat = sum(
            1
            for u in units
            if self.catalog.units.get(u["unit_type"], {}).get("combat", 0) > 0
            or self.catalog.units.get(u["unit_type"], {}).get("ranged_combat", 0) > 0
        )
        trainable = self.catalog.trainable_units(techs, civics)
        best_mil = next(
            (
                ut
                for ut in trainable
                if ut not in ("UNIT_SETTLER", "UNIT_BUILDER", "UNIT_TRADER", "UNIT_SCOUT", "UNIT_MISSIONARY", "UNIT_APOSTLE")
            ),
            "UNIT_WARRIOR",
        )
        target_cities = 5 if posture == "EXPAND" else (3 if posture == "DEFEND" else 4)

        at_war = any(r.get("at_war") for r in obs.get("diplomacy", {}).values())
        for c in cities:
            if c.get("current_production") is not None:
                continue
            cid = c["id"]
            if at_war and c.get("wall_hp", 0) == 0 and "TECH_MASONRY" in techs and "BUILDING_WALLS" not in c.get("buildings", []):
                if self._do(session, pid, {"type": "set_production_building", "city_id": cid, "building_type": "BUILDING_WALLS"}).get("ok"):
                    continue
            if n_combat < (6 if posture == "AGGRESSIVE_CONQUEST" else (5 if at_war else 3)):
                if self._do(session, pid, {"type": "set_production_unit", "city_id": cid, "unit_type": best_mil}).get("ok"):
                    n_combat += 1
                    continue
            if len(cities) + n_settlers < target_cities and c["population"] >= 2 and not at_war and "UNIT_SETTLER" in trainable:
                if self._do(session, pid, {"type": "set_production_unit", "city_id": cid, "unit_type": "UNIT_SETTLER"}).get("ok"):
                    n_settlers += 1
                    continue
            if n_builders < max(1, (len(cities) + 1) // 2) and "UNIT_BUILDER" in trainable:
                if self._do(session, pid, {"type": "set_production_unit", "city_id": cid, "unit_type": "UNIT_BUILDER"}).get("ok"):
                    n_builders += 1
                    continue
            # District aligned with victory_focus
            dist_pref = {
                "SCIENCE": ["DISTRICT_CAMPUS", "DISTRICT_INDUSTRIAL_ZONE", "DISTRICT_SPACEPORT", "DISTRICT_COMMERCIAL_HUB"],
                "DOMINATION": ["DISTRICT_ENCAMPMENT", "DISTRICT_INDUSTRIAL_ZONE", "DISTRICT_CAMPUS", "DISTRICT_AERODROME"],
                "RELIGIOUS": ["DISTRICT_HOLY_SITE", "DISTRICT_CAMPUS", "DISTRICT_COMMERCIAL_HUB"],
                "CULTURAL": ["DISTRICT_THEATER", "DISTRICT_COMMERCIAL_HUB", "DISTRICT_CAMPUS"],
                "DIPLOMATIC": ["DISTRICT_DIPLOMATIC_QUARTER", "DISTRICT_CAMPUS", "DISTRICT_COMMERCIAL_HUB"],
            }.get(focus, ["DISTRICT_CAMPUS", "DISTRICT_COMMERCIAL_HUB", "DISTRICT_INDUSTRIAL_ZONE", "DISTRICT_HOLY_SITE"])
            avail_d = self.catalog.buildable_districts(c, techs, civics)
            placed_d = False
            cc = c["coord"]
            for dt in dist_pref:
                if dt in avail_d:
                    for hx, hy in hex_ring_candidates(cc["x"], cc["y"], self.w, self.h, 2, self.wrap):
                        if session.step_action(
                            pid,
                            {"type": "set_production_district", "city_id": cid, "district_type": dt, "coord": {"x": hx, "y": hy}},
                        ).get("ok"):
                            placed_d = True
                            break
                if placed_d:
                    break
            if placed_d:
                continue
            avail_b = self.catalog.buildable_buildings(c, techs, civics)
            if avail_b:
                if self._do(session, pid, {"type": "set_production_building", "city_id": cid, "building_type": avail_b[0]}).get("ok"):
                    continue
            self._do(session, pid, {"type": "set_production_unit", "city_id": cid, "unit_type": best_mil})

        # Unit micro execution
        obs = session.observe(pid)
        my_cities = obs.get("cities", [])
        enemy_units = [eu for eu in obs.get("visible_enemy_units", []) if eu.get("at_war") or eu.get("is_barbarian")]
        war_cities = [ec for ec in obs.get("visible_enemy_cities", []) if ec.get("at_war")]
        barb_camps = obs.get("visible_barb_camps", [])
        goody_huts = obs.get("visible_goody_huts", [])
        focus_tgt = self.plan.get("focus_war_target")

        for u in obs.get("units", []):
            uid = u["id"]
            if u.get("moves", 0.0) <= 0.0:
                continue
            ud = self.catalog.units.get(u["unit_type"], {})
            ux, uy = u["coord"]["x"], u["coord"]["y"]

            # Promote / Upgrade
            if u.get("xp", 0) >= u.get("level", 1) * 15 and u.get("hp", 100) < 85:
                if self._do(session, pid, {"type": "promote_unit", "unit_id": uid}).get("ok"):
                    continue
            if obs.get("gold", 0.0) > 220.0:
                if self._do(session, pid, {"type": "upgrade_unit", "unit_id": uid}).get("ok"):
                    continue

            if ud.get("found_city"):
                if self._do(session, pid, {"type": "found_city", "unit_id": uid, "name": None}).get("ok"):
                    continue
                # Step away from own nearest city to find valid settle spot
                nbs = sorted(
                    hex_neighbors(ux, uy, self.w, self.h, self.wrap),
                    key=lambda nb: min(
                        (hex_distance(nb, (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap) for c in my_cities),
                        default=5,
                    ),
                    reverse=True,
                )
                for nx, ny in nbs:
                    if session.step_action(pid, {"type": "move_unit", "unit_id": uid, "target": {"x": nx, "y": ny}}).get("ok"):
                        self._do(session, pid, {"type": "found_city", "unit_id": uid, "name": None})
                        break
            elif ud.get("build_charges", 0) > 0:
                if self._try_builder_here(session, pid, uid, techs, enemy_units, (ux, uy)):
                    self.improved_tiles.add((ux, uy))
                    continue
                # Move to an unimproved ring-1/ring-2 tile near our nearest city
                if my_cities:
                    near_c = min(my_cities, key=lambda c: hex_distance((ux, uy), (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap))
                    cands = [
                        pt
                        for pt in hex_ring_candidates(near_c["coord"]["x"], near_c["coord"]["y"], self.w, self.h, 2, self.wrap)
                        if pt not in self.improved_tiles
                    ]
                    if cands:
                        goal_b = min(cands, key=lambda pt: hex_distance((ux, uy), pt, self.w, self.wrap))
                        if self._step_toward(session, pid, uid, (ux, uy), goal_b):
                            obs_after = session.observe(pid)
                            u_after = next((x for x in obs_after.get("units", []) if x["id"] == uid), None)
                            if u_after:
                                npos = (u_after["coord"]["x"], u_after["coord"]["y"])
                                if self._try_builder_here(session, pid, uid, techs, enemy_units, npos):
                                    self.improved_tiles.add(npos)
            elif ud.get("make_trade_route"):
                all_peace_cities = [c for c in obs.get("visible_enemy_cities", []) if not c.get("at_war")] + my_cities
                all_peace_cities = [c for c in all_peace_cities if (c["coord"]["x"], c["coord"]["y"]) != (ux, uy)]
                if all_peace_cities:
                    best_c = max(all_peace_cities, key=lambda c: c.get("population", 1))
                    self._do(session, pid, {"type": "start_trade_route", "unit_id": uid, "dest_city": best_c["id"]})
            else:
                self._micro_combat_unit(
                    session, pid, u, ud, my_cities, enemy_units, war_cities, barb_camps, goody_huts, posture, focus_tgt, obs["turn"]
                )

    def _try_builder_here(
        self,
        session: Civ6Session,
        pid: int,
        uid: int,
        techs: set[str],
        enemy_units: List[Dict[str, Any]],
        pos: Tuple[int, int],
    ) -> bool:
        if session.step_action(pid, {"type": "create_corporation", "unit_id": uid}).get("ok"):
            return True
        if session.step_action(pid, {"type": "create_industry", "unit_id": uid}).get("ok"):
            return True
        near_z = any(
            e["unit_type"] == "UNIT_MODE_ZOMBIE"
            and hex_distance(pos, (e["coord"]["x"], e["coord"]["y"]), self.w, self.wrap) <= 3
            for e in enemy_units
        )
        if near_z and "TECH_CONSTRUCTION" in techs:
            if session.step_action(
                pid,
                {"type": "build_zombie_trap", "unit_id": uid, "modern": "TECH_BALLISTICS" in techs},
            ).get("ok"):
                return True
        for imp in (
            "IMPROVEMENT_MINE",
            "IMPROVEMENT_PASTURE",
            "IMPROVEMENT_PLANTATION",
            "IMPROVEMENT_QUARRY",
            "IMPROVEMENT_CAMP",
            "IMPROVEMENT_LUMBER_MILL",
            "IMPROVEMENT_FARM",
            "IMPROVEMENT_OIL_WELL",
        ):
            if session.step_action(pid, {"type": "build_improvement", "unit_id": uid, "improvement_type": imp}).get("ok"):
                return True
        return False

    def _step_toward(
        self,
        session: Civ6Session,
        pid: int,
        uid: int,
        cur: Tuple[int, int],
        goal: Tuple[int, int],
    ) -> bool:
        nbs = sorted(
            hex_neighbors(cur[0], cur[1], self.w, self.h, self.wrap),
            key=lambda nb: hex_distance(nb, goal, self.w, self.wrap),
        )
        for nx, ny in nbs:
            if session.step_action(pid, {"type": "move_unit", "unit_id": uid, "target": {"x": nx, "y": ny}}).get("ok"):
                return True
        return False

    def _micro_combat_unit(
        self,
        session: Civ6Session,
        pid: int,
        u: Dict[str, Any],
        ud: Dict[str, Any],
        my_cities: List[Dict[str, Any]],
        enemy_units: List[Dict[str, Any]],
        war_cities: List[Dict[str, Any]],
        barb_camps: List[Dict[str, Any]],
        goody_huts: List[Dict[str, Any]],
        posture: str,
        focus_tgt: Any,
        turn: int,
    ) -> None:
        uid = u["id"]
        pos = (u["coord"]["x"], u["coord"]["y"])
        if u.get("hp", 100) < 42:
            self._do(session, pid, {"type": "fortify_unit", "unit_id": uid})
            return

        rng = ud.get("range", 0)
        is_ranged = rng >= 1 and (ud.get("ranged_combat", 0) > 0 or ud.get("bombard", 0) > 0)

        # 1. Ranged attack in range
        if is_ranged:
            in_rng_u = [e for e in enemy_units if hex_distance(pos, (e["coord"]["x"], e["coord"]["y"]), self.w, self.wrap) <= rng]
            if in_rng_u:
                t = min(in_rng_u, key=lambda e: e["hp"])
                if self._do(session, pid, {"type": "ranged_attack", "unit_id": uid, "target": t["coord"]}).get("ok"):
                    return
            in_rng_c = [c for c in war_cities if hex_distance(pos, (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap) <= rng]
            if in_rng_c:
                t = min(in_rng_c, key=lambda c: c["hp"])
                if self._do(session, pid, {"type": "ranged_attack", "unit_id": uid, "target": t["coord"]}).get("ok"):
                    return
        else:
            # Melee attack adjacent hostile unit or war city
            adj_c = [c for c in war_cities if hex_distance(pos, (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap) == 1]
            if adj_c:
                t = min(adj_c, key=lambda c: c["hp"])
                if self._do(session, pid, {"type": "attack_unit", "unit_id": uid, "target": t["coord"]}).get("ok"):
                    return
            adj_u = [e for e in enemy_units if hex_distance(pos, (e["coord"]["x"], e["coord"]["y"]), self.w, self.wrap) == 1]
            if adj_u:
                t = min(adj_u, key=lambda e: e["hp"])
                if self._do(session, pid, {"type": "attack_unit", "unit_id": uid, "target": t["coord"]}).get("ok"):
                    return

        # 2. Pick movement goal obeying LLM posture (protect threatened cities first!)
        goal: Optional[Tuple[int, int]] = None
        if enemy_units and my_cities:
            city_threats = [
                e
                for e in enemy_units
                if min(hex_distance((e["coord"]["x"], e["coord"]["y"]), (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap) for c in my_cities) <= 6
            ]
            if city_threats:
                te = min(city_threats, key=lambda e: hex_distance(pos, (e["coord"]["x"], e["coord"]["y"]), self.w, self.wrap))
                goal = (te["coord"]["x"], te["coord"]["y"])

        if goal is None and goody_huts:
            gh = min(goody_huts, key=lambda g: hex_distance(pos, (g["x"], g["y"]), self.w, self.wrap))
            if hex_distance(pos, (gh["x"], gh["y"]), self.w, self.wrap) <= 5:
                goal = (gh["x"], gh["y"])

        if goal is None and war_cities and posture != "DEFEND":
            pref_c = [c for c in war_cities if focus_tgt is not None and c["owner"] == focus_tgt] or war_cities
            tc = min(pref_c, key=lambda c: hex_distance(pos, (c["coord"]["x"], c["coord"]["y"]), self.w, self.wrap))
            goal = (tc["coord"]["x"], tc["coord"]["y"])

        if goal is None and enemy_units:
            te = min(enemy_units, key=lambda e: hex_distance(pos, (e["coord"]["x"], e["coord"]["y"]), self.w, self.wrap))
            if hex_distance(pos, (te["coord"]["x"], te["coord"]["y"]), self.w, self.wrap) <= (10 if posture != "DEFEND" else 5):
                goal = (te["coord"]["x"], te["coord"]["y"])

        if goal is None and barb_camps and posture != "DEFEND":
            bc = min(barb_camps, key=lambda g: hex_distance(pos, (g["x"], g["y"]), self.w, self.wrap))
            goal = (bc["x"], bc["y"])

        if goal is None:
            # Keep defensive garrison near home cities if DEFEND, else patrol frontier within radius 6 of capital
            if my_cities and (posture == "DEFEND" or (uid % 2 == 0 and len(my_cities) >= 1)):
                cap = my_cities[0]
                cap_pos = (cap["coord"]["x"], cap["coord"]["y"])
                if hex_distance(pos, cap_pos, self.w, self.wrap) > 3:
                    goal = cap_pos
                else:
                    self._do(session, pid, {"type": "fortify_unit", "unit_id": uid})
                    return
            else:
                angle = ((uid * 73 + turn * 17) % 360) * math.pi / 180.0
                gx = wrap_x(int(pos[0] + round(4 * math.cos(angle))), self.w, self.wrap)
                gy = max(1, min(self.h - 2, int(pos[1] + round(4 * math.sin(angle)))))
                goal = (gx, gy)

        self._step_toward(session, pid, uid, pos, goal)


# ---------------------------------------------------------------------------
# Controlled Single Match & Multi-Model Arena Runner
# ---------------------------------------------------------------------------

def run_contender_match(
    db: Civ6Database,
    catalog: RuleCatalog,
    spec: ContenderSpec,
    base_config: Dict[str, Any],
    seed: int,
    *,
    decision_interval: int = 5,
    player_id: int = 0,
) -> Dict[str, Any]:
    """Run one controlled match for `spec` on exact `seed` and identical rivals/settings."""
    cfg = json.loads(json.dumps(base_config))
    cfg["seed"] = seed
    max_turns = int(cfg.get("max_turns", 150))

    t0 = time.perf_counter()
    stats = LLMCallStats()

    if spec.provider == "baseline_rust":
        summary, _ = db.run_full_match(cfg)
        standings = summary["final_standings"]
        me = next(p for p in standings if p["player_id"] == player_id)
        ranked = sorted(standings, key=lambda p: p["score"], reverse=True)
        rank = next(i + 1 for i, p in enumerate(ranked) if p["player_id"] == player_id)
        victory = summary.get("victory") or {}
        won = victory.get("winner") == player_id
        top_rival_score = max(p["score"] for p in standings if p["player_id"] != player_id)
        return {
            "contender": spec.name,
            "model": spec.model,
            "seed": seed,
            "turns_played": summary["turns_played"],
            "won": won,
            "victory_type": victory.get("victory_type", "NONE"),
            "winner": victory.get("winner"),
            "rank": rank,
            "my_score": me["score"],
            "score_diff_vs_top_rival": me["score"] - top_rival_score,
            "cities": me["cities"],
            "population": me["population"],
            "techs": me["techs"],
            "civics": me["civics"],
            "eurekas": me["eurekas"],
            "science": me["science"],
            "military_strength": me["military_strength"],
            "suzerain_of": me.get("suzerain_of", 0),
            "zombies_killed": me.get("zombies_killed", 0),
            "llm_calls": 0,
            "llm_errors": 0,
            "valid_json_pct": 100.0,
            "actions_attempted": 0,
            "avg_latency_ms": 0.0,
            "action_success_pct": 100.0,
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "elapsed_sec": round(time.perf_counter() - t0, 2),
            "sample_plans": [],
        }

    session = db.new_session(cfg)
    executor = StrategicExecutor(
        catalog,
        map_width=int(cfg.get("map_width", 44)),
        map_height=int(cfg.get("map_height", 28)),
        wrap=bool(cfg.get("wrap_horizontal", True)),
    )
    brain = LLMBrain(spec) if spec.provider in ("openai_compat", "gemini") else None
    last_city_count = 0
    last_war_count = 0
    sample_plans: List[Dict[str, Any]] = []

    while not session.is_over and session.turn <= max_turns:
        obs = session.observe(player_id)
        if not obs.get("alive"):
            session.end_human_turn_and_advance(player_id)
            continue

        turn = obs["turn"]
        cur_cities = len(obs.get("cities", []))
        cur_wars = sum(1 for r in obs.get("diplomacy", {}).values() if r.get("at_war"))
        trigger_llm = (
            turn == 1
            or turn % decision_interval == 0
            or cur_cities > last_city_count
            or cur_wars != last_war_count
        )
        last_city_count = cur_cities
        last_war_count = cur_wars

        if brain is not None and trigger_llm:
            briefing = build_turn_briefing(obs, catalog, executor.plan, executor.last_feedback)
            plan = brain.decide(briefing, stats)
            executor.apply_llm_plan(session, player_id, plan, obs, stats)
            if len(sample_plans) < 5 and plan.get("reasoning"):
                sample_plans.append(
                    {
                        "turn": turn,
                        "focus": plan.get("victory_focus"),
                        "posture": plan.get("military_posture"),
                        "reasoning": str(plan.get("reasoning"))[:180],
                    }
                )

        executor.execute_tactical_turn(session, player_id)
        session.end_human_turn_and_advance(player_id)
        if session.turn > max_turns:
            break

    standings = session.metrics()
    me = next(p for p in standings if p["player_id"] == player_id)
    ranked = sorted(standings, key=lambda p: p["score"], reverse=True)
    rank = next(i + 1 for i, p in enumerate(ranked) if p["player_id"] == player_id)
    victory = session.victory() or {}
    # If stopped right at max_turns without engine victory tag, evaluate score leader identically to Civ 6 turn limit
    winner = victory.get("winner", ranked[0]["player_id"])
    vtype = victory.get("victory_type", "SCORE")
    won = winner == player_id
    top_rival_score = max(p["score"] for p in standings if p["player_id"] != player_id)

    return {
        "contender": spec.name,
        "model": spec.model,
        "seed": seed,
        "turns_played": session.turn,
        "won": won,
        "victory_type": vtype,
        "winner": winner,
        "rank": rank,
        "my_score": me["score"],
        "score_diff_vs_top_rival": me["score"] - top_rival_score,
        "cities": me["cities"],
        "population": me["population"],
        "techs": me["techs"],
        "civics": me["civics"],
        "eurekas": me["eurekas"],
        "science": me["science"],
        "military_strength": me["military_strength"],
        "suzerain_of": me.get("suzerain_of", 0),
        "zombies_killed": me.get("zombies_killed", 0),
        "llm_calls": stats.calls,
        "llm_errors": stats.errors,
        "valid_json_pct": round(stats.valid_json_pct, 1),
        "actions_attempted": stats.actions_attempted,
        "avg_latency_ms": round(stats.avg_latency_ms, 1),
        "action_success_pct": round(stats.action_success_pct, 1),
        "prompt_tokens": stats.prompt_tokens,
        "completion_tokens": stats.completion_tokens,
        "elapsed_sec": round(time.perf_counter() - t0, 2),
        "sample_plans": sample_plans,
    }


def run_arena_benchmark(
    db: Civ6Database,
    contenders: List[ContenderSpec],
    seeds: List[int],
    *,
    base_config: Optional[Dict[str, Any]] = None,
    decision_interval: int = 5,
    max_workers: int = 3,
    progress_cb: Optional[Callable[[str], None]] = None,
) -> Dict[str, Any]:
    """Run all `contenders` across the exact same `seeds` & `base_config` and aggregate results."""
    cfg = base_config or default_config(difficulty="DIFFICULTY_DEITY", max_turns=150)
    catalog = RuleCatalog(db.source_path)

    all_matches: List[Dict[str, Any]] = []
    summaries: List[Dict[str, Any]] = []

    for spec in contenders:
        t_model = time.perf_counter()
        if progress_cb:
            progress_cb(f"Starting contender `{spec.name}` ({spec.model}) on seeds {seeds}...")

        model_matches: List[Dict[str, Any]] = []
        workers = 1 if spec.provider == "baseline_rust" else min(max_workers, len(seeds))
        if workers <= 1:
            for sd in seeds:
                m = run_contender_match(db, catalog, spec, cfg, sd, decision_interval=decision_interval)
                model_matches.append(m)
                if progress_cb:
                    progress_cb(
                        f"  [{spec.name}] seed={sd} -> won={m['won']} ({m['victory_type']}) rank=#{m['rank']} "
                        f"score={m['my_score']} (diff {m['score_diff_vs_top_rival']:+d}) calls={m['llm_calls']} "
                        f"ok={m['action_success_pct']}% {m['elapsed_sec']}s"
                    )
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as ex:
                fut_map = {
                    ex.submit(run_contender_match, db, catalog, spec, cfg, sd, decision_interval=decision_interval): sd
                    for sd in seeds
                }
                for fut in concurrent.futures.as_completed(fut_map):
                    m = fut.result()
                    model_matches.append(m)
                    if progress_cb:
                        progress_cb(
                            f"  [{spec.name}] seed={m['seed']} -> won={m['won']} ({m['victory_type']}) rank=#{m['rank']} "
                            f"score={m['my_score']} (diff {m['score_diff_vs_top_rival']:+d}) calls={m['llm_calls']} "
                            f"ok={m['action_success_pct']}% {m['elapsed_sec']}s"
                        )

        model_matches.sort(key=lambda x: x["seed"])
        all_matches.extend(model_matches)
        n = len(model_matches)
        wins = sum(1 for m in model_matches if m["won"])
        summaries.append(
            {
                "contender": spec.name,
                "provider": spec.provider,
                "model": spec.model,
                "games": n,
                "wins": wins,
                "win_rate_pct": round(wins / n * 100.0, 1) if n else 0.0,
                "avg_rank": round(sum(m["rank"] for m in model_matches) / n, 2),
                "avg_score": round(sum(m["my_score"] for m in model_matches) / n, 1),
                "avg_score_diff": round(sum(m["score_diff_vs_top_rival"] for m in model_matches) / n, 1),
                "avg_cities": round(sum(m["cities"] for m in model_matches) / n, 2),
                "avg_techs": round(sum(m["techs"] for m in model_matches) / n, 1),
                "avg_eurekas": round(sum(m["eurekas"] for m in model_matches) / n, 1),
                "avg_science": round(sum(m["science"] for m in model_matches) / n, 1),
                "avg_military": round(sum(m["military_strength"] for m in model_matches) / n, 1),
                "avg_suzerain": round(sum(m["suzerain_of"] for m in model_matches) / n, 2),
                "avg_zombies_killed": round(sum(m["zombies_killed"] for m in model_matches) / n, 1),
                "total_llm_calls": sum(m["llm_calls"] for m in model_matches),
                "total_llm_errors": sum(m["llm_errors"] for m in model_matches),
                "avg_valid_json_pct": round(sum(m.get("valid_json_pct", 100.0) for m in model_matches) / n, 1),
                "total_actions_attempted": sum(m.get("actions_attempted", 0) for m in model_matches),
                "avg_latency_ms": round(sum(m["avg_latency_ms"] for m in model_matches) / n, 1),
                "avg_action_success_pct": round(sum(m["action_success_pct"] for m in model_matches) / n, 1),
                "total_prompt_tokens": sum(m["prompt_tokens"] for m in model_matches),
                "total_completion_tokens": sum(m["completion_tokens"] for m in model_matches),
                "wall_sec": round(time.perf_counter() - t_model, 1),
            }
        )

    return {
        "config": cfg,
        "seeds": seeds,
        "decision_interval": decision_interval,
        "summaries": summaries,
        "matches": all_matches,
    }


def format_arena_markdown(report: Dict[str, Any]) -> str:
    cfg = report["config"]
    p0 = cfg["players"][0]
    rivals = [p["civ_type"] for p in cfg["players"][1:]]
    lines = [
        "# Civ 6 Headless — Controlled LLM Arena Benchmark",
        "",
        "## Identical Experimental Setup (Control Variables)",
        f"- **Player 0 (LLM Controlled):** `{p0['civ_type']}` (`{p0['leader_type']}`)",
        f"- **Rivals (P1–P{len(rivals)}, Built-in Rust AI):** `{rivals}`",
        f"- **Difficulty / Speed / Max Turns:** `{cfg['difficulty']}` / `{cfg['game_speed']}` / `{cfg['max_turns']}` turns",
        f"- **NFP Modes:** CityStates=`{cfg.get('num_city_states', 4)}` | Clans=`{cfg.get('enable_barbarian_clans', True)}` | Monopolies=`{cfg.get('enable_monopolies', True)}` | Zombies=`{cfg.get('enable_zombies', True)}`",
        f"- **Shared Map Seeds ({len(report['seeds'])} games each):** `{report['seeds']}`",
        f"- **Strategic Decision Cadence:** Every `{report['decision_interval']}` turns (+ Turn 1, new city founded, or war state change)",
        "",
        "## Head-to-Head Summary",
        "",
        "| Contender | Model | Win Rate | Wins/G | Avg Rank | Avg Score | Score vs #1 Rival | Avg Cities | Avg Techs | Avg Sci/t | Valid JSON% | Legal Act% | Avg Latency | Tokens (In/Out) |",
        "| :--- | :--- | ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for s in report["summaries"]:
        tok = f"{s['total_prompt_tokens']:,}/{s['total_completion_tokens']:,}" if s["total_llm_calls"] else "—"
        lat = f"{s['avg_latency_ms']:.0f} ms" if s["total_llm_calls"] else "—"
        vj = f"{s.get('avg_valid_json_pct', 100.0):.1f}%" if s["total_llm_calls"] else "—"
        la = f"{s['avg_action_success_pct']:.1f}% ({s.get('total_actions_attempted', 0)})" if s["total_llm_calls"] else "—"
        lines.append(
            f"| **{s['contender']}** | `{s['model']}` | **{s['win_rate_pct']:.1f}%** | {s['wins']}/{s['games']} | "
            f"#{s['avg_rank']:.2f} | {s['avg_score']:.1f} | {s['avg_score_diff']:+.1f} | "
            f"{s['avg_cities']:.2f} | {s['avg_techs']:.1f} | {s['avg_science']:.1f} | "
            f"{vj} | {la} | {lat} | {tok} |"
        )

    lines.extend([
        "",
        "## Per-Seed Breakdown (Same Map, Head-to-Head)",
        "",
        "| Seed | Contender | Won | Victory | Rank | Score | Diff vs #1 AI | Cities | Techs | Military | Suzerain | LLM Calls | Legal% |",
        "| ---: | :--- | :---: | :--- | :---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for m in sorted(report["matches"], key=lambda x: (x["seed"], x["contender"])):
        lines.append(
            f"| `{m['seed']}` | {m['contender']} | {'WIN' if m['won'] else 'LOSS'} | `{m['victory_type']}` | "
            f"#{m['rank']} | {m['my_score']} | {m['score_diff_vs_top_rival']:+d} | "
            f"{m['cities']} | {m['techs']} | {m['military_strength']} | {m['suzerain_of']} | "
            f"{m['llm_calls']} | {m['action_success_pct']:.1f}% |"
        )
    return "\n".join(lines)


def build_preset_contenders(preset: str, include_baselines: bool = True) -> List[ContenderSpec]:
    contenders: List[ContenderSpec] = []
    if preset == "agnes":
        contenders.extend([
            ContenderSpec(
                name="Agnes-3.0-Flash",
                provider="openai_compat",
                model="agnes-3.0-flash",
                base_url="https://apihub.agnes-ai.com/v1",
                api_key_env="AGNES_API_KEY",
                max_tokens=2048,
            ),
            ContenderSpec(
                name="Agnes-2.5-Flash",
                provider="openai_compat",
                model="agnes-2.5-flash",
                base_url="https://apihub.agnes-ai.com/v1",
                api_key_env="AGNES_API_KEY",
                max_tokens=4096,
            ),
        ])
    elif preset == "deepseek_flash":
        contenders.extend([
            ContenderSpec(
                name="DeepSeek-V4.1-Flash",
                provider="openai_compat",
                model="deepseek-flash",
                base_url="https://api.deepseek.com",
                api_key_env="DEEPSEEK_API_KEY",
                max_tokens=8192,
            ),
        ])
    elif preset == "deepseek":
        contenders.extend([
            ContenderSpec(
                name="DeepSeek-V4.1-Flash",
                provider="openai_compat",
                model="deepseek-flash",
                base_url="https://api.deepseek.com",
                api_key_env="DEEPSEEK_API_KEY",
                max_tokens=8192,
            ),
            ContenderSpec(
                name="DeepSeek-V4-Pro",
                provider="openai_compat",
                model="deepseek-v4-pro",
                base_url="https://api.deepseek.com",
                api_key_env="DEEPSEEK_API_KEY",
                max_tokens=8192,
            ),
        ])
    elif preset == "gemini4":
        contenders.extend([
            ContenderSpec(
                name="Gemini-4-Carbon",
                provider="gemini",
                model="gemini-4-carbon",
                api_key_env="GEMINI_API_KEY",
                max_tokens=8192,
            ),
            ContenderSpec(
                name="Gemini-4-Neon",
                provider="gemini",
                model="gemini-4-neon",
                api_key_env="GEMINI_API_KEY",
                max_tokens=8192,
            ),
            ContenderSpec(
                name="Gemini-4-Hydrogen",
                provider="gemini",
                model="gemini-4-hydrogen",
                api_key_env="GEMINI_API_KEY",
                max_tokens=8192,
            ),
        ])
    else:
        raise ValueError(f"Unknown preset: {preset}")

    if include_baselines:
        contenders.extend([
            ContenderSpec(name="Rust-AI-Baseline", provider="baseline_rust", model="rust-heuristic"),
            ContenderSpec(name="NoLLM-TacticalOnly", provider="baseline_naive", model="tactical-only"),
        ])
    return contenders


def main() -> None:
    import argparse

    ap = argparse.ArgumentParser(description="Controlled LLM Arena Benchmark for civ6-headless")
    ap.add_argument("--preset", choices=["agnes", "deepseek_flash", "deepseek", "gemini4"], default="agnes")
    ap.add_argument("--seeds", default="1001,1002,1003,1004,1005", help="Comma-separated shared map seeds")
    ap.add_argument("--turns", type=int, default=150)
    ap.add_argument("--difficulty", default="DIFFICULTY_PRINCE")
    ap.add_argument("--interval", type=int, default=6, help="Turns between LLM strategic reviews")
    ap.add_argument("--workers", type=int, default=3, help="Concurrent seed workers per model")
    ap.add_argument("--no-baselines", action="store_true")
    ap.add_argument("--out-dir", default="reports/llm_arena")
    args = ap.parse_args()

    seeds = [int(s.strip()) for s in args.seeds.split(",") if s.strip()]
    db = Civ6Database()
    cfg = default_config(difficulty=args.difficulty, max_turns=args.turns)
    contenders = build_preset_contenders(args.preset, include_baselines=not args.no_baselines)

    report = run_arena_benchmark(
        db,
        contenders,
        seeds=seeds,
        base_config=cfg,
        decision_interval=args.interval,
        max_workers=args.workers,
        progress_cb=lambda msg: print(msg, flush=True),
    )
    md = format_arena_markdown(report)
    print("\n" + md, flush=True)

    od = Path(args.out_dir)
    od.mkdir(parents=True, exist_ok=True)
    (od / "arena_report.md").write_text(md, encoding="utf-8")
    (od / "arena_report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    print(f"\nSaved arena report to: {od}", flush=True)


if __name__ == "__main__":
    main()
