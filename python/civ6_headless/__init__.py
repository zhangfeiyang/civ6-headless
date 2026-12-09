"""Data-driven headless Civilization VI engine (Rust core + PyO3 bindings)."""

from __future__ import annotations

import json
from typing import Any, Dict, List, Optional, Tuple

from civ6_headless._native import Civ6Database as _NativeDatabase
from civ6_headless._native import Civ6Session as _NativeSession


def default_config(
    *,
    difficulty: str = "DIFFICULTY_DEITY",
    game_speed: str = "GAMESPEED_STANDARD",
    max_turns: int = 200,
    seed: int = 42,
    map_width: int = 44,
    map_height: int = 28,
    enable_barbarians: bool = True,
    enable_disasters: bool = True,
    num_city_states: int = 4,
    enable_barbarian_clans: bool = True,
    enable_monopolies: bool = True,
    enable_zombies: bool = True,
    players: Optional[List[Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    """Build a standard GameConfig dictionary."""
    if players is None:
        players = [
            {"civ_type": "CIVILIZATION_BABYLON_STK", "leader_type": "LEADER_HAMMURABI", "is_human": True},
            {"civ_type": "CIVILIZATION_ROME", "leader_type": "LEADER_TRAJAN", "is_human": False},
            {"civ_type": "CIVILIZATION_GREECE", "leader_type": "LEADER_PERICLES", "is_human": False},
            {"civ_type": "CIVILIZATION_EGYPT", "leader_type": "LEADER_CLEOPATRA", "is_human": False},
        ]
    return {
        "map_width": map_width,
        "map_height": map_height,
        "wrap_horizontal": True,
        "seed": seed,
        "game_speed": game_speed,
        "difficulty": difficulty,
        "max_turns": max_turns,
        "enable_barbarians": enable_barbarians,
        "enable_disasters": enable_disasters,
        "num_city_states": num_city_states,
        "enable_barbarian_clans": enable_barbarian_clans,
        "enable_monopolies": enable_monopolies,
        "enable_zombies": enable_zombies,
        "players": players,
    }


class Civ6Database:
    """Immutable Civilization VI rulebook loaded directly from local `DebugGameplay.sqlite`."""

    def __init__(self, sqlite_path: Optional[str] = None) -> None:
        self._native = _NativeDatabase(sqlite_path)

    @property
    def source_path(self) -> str:
        return self._native.source_path()

    def stats(self) -> Dict[str, Any]:
        return json.loads(self._native.stats_json())

    def parity_report(self) -> Dict[str, Any]:
        return json.loads(self._native.parity_report_json())

    def run_full_match(self, config: Optional[Dict[str, Any]] = None) -> Tuple[Dict[str, Any], List[Dict[str, Any]]]:
        cfg_json = json.dumps(config) if config is not None else None
        s_json, h_json = self._native.run_full_match_json(cfg_json)
        return json.loads(s_json), json.loads(h_json)

    def run_parallel_batch(
        self,
        config: Optional[Dict[str, Any]] = None,
        *,
        num_games: int = 16,
        base_seed: int = 1000,
    ) -> Dict[str, Any]:
        cfg_json = json.dumps(config) if config is not None else None
        return json.loads(self._native.run_parallel_batch_json(cfg_json, num_games, base_seed))

    def new_session(self, config: Optional[Dict[str, Any]] = None) -> "Civ6Session":
        return Civ6Session(self, config=config)


class Civ6Session:
    """Stateful headless Civilization VI match supporting human CLI and Python/LLM/RL agents."""

    def __init__(self, db: Civ6Database, config: Optional[Dict[str, Any]] = None) -> None:
        cfg_json = json.dumps(config) if config is not None else None
        self._native = _NativeSession(db._native, cfg_json)

    @property
    def turn(self) -> int:
        return self._native.turn()

    @property
    def is_over(self) -> bool:
        return self._native.is_over()

    @property
    def major_player_count(self) -> int:
        return self._native.major_player_count()

    def observe(self, player_id: int = 0) -> Dict[str, Any]:
        return json.loads(self._native.observe_json(player_id))

    def step_action(self, player_id: int, action: Dict[str, Any]) -> Dict[str, Any]:
        return json.loads(self._native.step_action_json(player_id, json.dumps(action)))

    def run_ai_player_turn(self, player_id: int) -> None:
        self._native.run_ai_player_turn(player_id)

    def end_human_turn_and_advance(self, human_player_id: int = 0) -> Dict[str, Any]:
        return json.loads(self._native.end_human_turn_and_advance(human_player_id))

    def advance_all_ai_turns(self, n_turns: int = 1) -> List[Dict[str, Any]]:
        return json.loads(self._native.advance_all_ai_turns(n_turns))

    def metrics(self) -> List[Dict[str, Any]]:
        return json.loads(self._native.metrics_json())

    def history(self) -> List[Dict[str, Any]]:
        return json.loads(self._native.history_json())

    def victory(self) -> Optional[Dict[str, Any]]:
        v = self._native.victory_json()
        return json.loads(v) if v else None

    def ascii_radar(self, player_id: int, cx: int, cy: int, radius: int = 6) -> str:
        return self._native.ascii_radar(player_id, cx, cy, radius)


__all__ = ["Civ6Database", "Civ6Session", "default_config"]
