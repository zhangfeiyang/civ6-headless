//! `civ6_headless_native`: Data-driven headless Civilization VI engine in Rust + PyO3 Python bindings.

pub mod actions;
pub mod ai;
pub mod db;
pub mod hex;
pub mod mapgen;
pub mod modifiers;
pub mod phase2;
pub mod phase3;
pub mod rules;
pub mod state;
pub mod telemetry;

#[cfg(feature = "python")]
mod pybindings {
    use crate::actions::Action;
    use crate::ai::run_ai_turn;
    use crate::db::GameDatabase;
    use crate::modifiers::compute_parity_report;
    use crate::rules::GameEngine;
    use crate::state::GameConfig;
    use crate::telemetry::{run_full_ai_match, run_parallel_batch};
    use pyo3::exceptions::{PyRuntimeError, PyValueError};
    use pyo3::prelude::*;
    use std::sync::Arc;

    /// Loaded immutable Civilization VI rulebook from `DebugGameplay.sqlite`.
    /// Share one `Civ6Database` instance across unlimited parallel games!
    #[pyclass]
    #[derive(Clone)]
    pub struct Civ6Database {
        pub inner: Arc<GameDatabase>,
    }

    #[pymethods]
    impl Civ6Database {
        #[new]
        #[pyo3(signature = (sqlite_path=None))]
        fn new(sqlite_path: Option<String>) -> PyResult<Self> {
            let path = match sqlite_path {
                Some(p) => std::path::PathBuf::from(p),
                None => GameDatabase::find_default_sqlite().ok_or_else(|| {
                    PyRuntimeError::new_err(
                        "Could not auto-locate DebugGameplay.sqlite. Pass sqlite_path explicitly or set CIV6_SQLITE_PATH.",
                    )
                })?,
            };
            let db = GameDatabase::load_from_sqlite(&path)
                .map_err(|e| PyRuntimeError::new_err(format!("Failed to load SQLite: {e}")))?;
            Ok(Self {
                inner: Arc::new(db),
            })
        }

        fn source_path(&self) -> String {
            self.inner.source_path.to_string_lossy().to_string()
        }

        fn stats_json(&self) -> PyResult<String> {
            serde_json::to_string_pretty(&self.inner.stats)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        fn parity_report_json(&self) -> PyResult<String> {
            let rep = compute_parity_report(&self.inner);
            serde_json::to_string_pretty(&rep)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        /// Execute `num_games` full headless AI-vs-AI matches across all CPU cores (releases Python GIL!).
        #[pyo3(signature = (config_json=None, num_games=16, base_seed=1000))]
        fn run_parallel_batch_json(
            &self,
            py: Python<'_>,
            config_json: Option<String>,
            num_games: usize,
            base_seed: u64,
        ) -> PyResult<String> {
            let cfg: GameConfig = match config_json {
                Some(s) => serde_json::from_str(&s)
                    .map_err(|e| PyValueError::new_err(format!("Invalid config_json: {e}")))?,
                None => GameConfig::default(),
            };
            let db = Arc::clone(&self.inner);
            let report = py.allow_threads(move || run_parallel_batch(db, cfg, num_games, base_seed));
            serde_json::to_string(&report).map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        /// Run one complete AI-vs-AI match and return `(summary_json, turn_history_json)`.
        #[pyo3(signature = (config_json=None))]
        fn run_full_match_json(
            &self,
            py: Python<'_>,
            config_json: Option<String>,
        ) -> PyResult<(String, String)> {
            let cfg: GameConfig = match config_json {
                Some(s) => serde_json::from_str(&s)
                    .map_err(|e| PyValueError::new_err(format!("Invalid config_json: {e}")))?,
                None => GameConfig::default(),
            };
            let db = Arc::clone(&self.inner);
            let (summary, history) = py.allow_threads(move || run_full_ai_match(db, cfg));
            let s_json = serde_json::to_string(&summary)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
            let h_json = serde_json::to_string(&history)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
            Ok((s_json, h_json))
        }
    }

    /// Stateful interactive headless Civilization VI game instance.
    /// Supports both human text-commander play AND step-by-step custom Python / LLM / RL agents.
    #[pyclass]
    pub struct Civ6Session {
        engine: GameEngine,
    }

    #[pymethods]
    impl Civ6Session {
        #[new]
        #[pyo3(signature = (db, config_json=None))]
        fn new(db: &Civ6Database, config_json: Option<String>) -> PyResult<Self> {
            let cfg: GameConfig = match config_json {
                Some(s) => serde_json::from_str(&s)
                    .map_err(|e| PyValueError::new_err(format!("Invalid config_json: {e}")))?,
                None => GameConfig::default(),
            };
            Ok(Self {
                engine: GameEngine::new(Arc::clone(&db.inner), cfg),
            })
        }

        fn turn(&self) -> i32 {
            self.engine.state.turn
        }

        fn is_over(&self) -> bool {
            self.engine.state.victory.is_some()
        }

        fn major_player_count(&self) -> u8 {
            self.engine.major_player_count()
        }

        /// Strict Fog-of-War observation JSON for player `player_id`.
        fn observe_json(&self, player_id: u8) -> PyResult<String> {
            let obs = self.engine.observe_player(player_id);
            serde_json::to_string(&obs).map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        /// Execute one typed JSON Action for `player_id`.
        fn step_action_json(&mut self, player_id: u8, action_json: String) -> PyResult<String> {
            let act: Action = serde_json::from_str(&action_json)
                .map_err(|e| PyValueError::new_err(format!("Invalid action_json: {e}")))?;
            let res = self.engine.step_action(player_id, act);
            serde_json::to_string(&res).map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        /// Let the built-in fast Rust heuristic AI play `player_id`'s entire turn.
        fn run_ai_player_turn(&mut self, player_id: u8) {
            run_ai_turn(&mut self.engine, player_id);
        }

        /// End player 0's (or specified human player's) turn, run all other AI players + Barbarians,
        /// and advance global turn counter by 1.
        #[pyo3(signature = (human_player_id=0))]
        fn end_human_turn_and_advance(&mut self, human_player_id: u8) -> PyResult<String> {
            if self.engine.state.victory.is_none() {
                self.engine.end_player_turn(human_player_id);
                let majors = self.engine.major_player_count();
                for pid in 0..majors {
                    if pid != human_player_id && self.engine.state.victory.is_none() {
                        run_ai_turn(&mut self.engine, pid);
                    }
                }
                if self.engine.state.victory.is_none() {
                    self.engine.finish_global_turn();
                }
            }
            self.observe_json(human_player_id)
        }

        /// Step ALL players (AI-controlled) forward by `n_turns` global turns.
        fn advance_all_ai_turns(&mut self, py: Python<'_>, n_turns: i32) -> PyResult<String> {
            let majors = self.engine.major_player_count();
            for _ in 0..n_turns {
                if self.engine.state.victory.is_some() || self.engine.state.turn >= self.engine.max_turns {
                    break;
                }
                for pid in 0..majors {
                    run_ai_turn(&mut self.engine, pid);
                    if self.engine.state.victory.is_some() {
                        break;
                    }
                }
                if self.engine.state.victory.is_some() {
                    break;
                }
                self.engine.finish_global_turn();
            }
            let _ = py;
            self.metrics_json()
        }

        fn metrics_json(&self) -> PyResult<String> {
            let m = self.engine.snapshot_metrics();
            serde_json::to_string(&m).map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        fn history_json(&self) -> PyResult<String> {
            serde_json::to_string(&self.engine.state.history)
                .map_err(|e| PyRuntimeError::new_err(e.to_string()))
        }

        fn victory_json(&self) -> PyResult<Option<String>> {
            match &self.engine.state.victory {
                Some(v) => Ok(Some(
                    serde_json::to_string(v).map_err(|e| PyRuntimeError::new_err(e.to_string()))?,
                )),
                None => Ok(None),
            }
        }

        /// Render a compact ASCII fog-of-war radar centered around `(cx, cy)` for text-commander play.
        #[pyo3(signature = (player_id, cx, cy, radius=6))]
        fn ascii_radar(&self, player_id: u8, cx: i32, cy: i32, radius: i32) -> String {
            let p = &self.engine.state.players[player_id as usize];
            let mut lines = Vec::new();
            lines.push(format!(
                "=== ASCII Fog-of-War Radar P{} around ({},{}) r={} ===",
                player_id, cx, cy, radius
            ));
            for dy in (-radius..=radius).rev() {
                let y = cy + dy;
                if y < 0 || y >= self.engine.state.map_height {
                    continue;
                }
                let mut row = format!("{:2} |", y);
                if (y & 1) == 1 {
                    row.push(' ');
                }
                for dx in -radius..=radius {
                    let x = crate::hex::wrap_x(cx + dx, self.engine.state.map_width);
                    let coord = crate::hex::HexCoord::new(x, y);
                    let idx = self.engine.state.plot_index(coord);
                    if !p.revealed_plots.contains(&idx) {
                        row.push_str("? ");
                        continue;
                    }
                    let ch = if let Some(c) = self.engine.state.cities.values().find(|c| c.coord == coord) {
                        if c.owner == player_id { 'C' } else { 'E' }
                    } else if let Some(u) = self.engine.state.units.values().find(|u| u.coord == coord && p.visible_plots.contains(&idx)) {
                        if u.owner == player_id { 'U' } else if self.engine.state.players[u.owner as usize].is_barbarian { 'B' } else { 'X' }
                    } else {
                        let pl = self.engine.state.plot(coord);
                        if pl.barb_camp {
                            '!'
                        } else if pl.goody_hut {
                            '$'
                        } else if pl.terrain.contains("MOUNTAIN") {
                            '^'
                        } else if pl.terrain.contains("OCEAN") || pl.terrain.contains("COAST") {
                            '~'
                        } else if pl.terrain.contains("HILLS") {
                            'n'
                        } else if pl.feature.as_deref() == Some("FEATURE_FOREST") || pl.feature.as_deref() == Some("FEATURE_JUNGLE") {
                            'T'
                        } else {
                            '.'
                        }
                    };
                    row.push(ch);
                    row.push(' ');
                }
                lines.push(row);
            }
            lines.push("Legend: C=OwnCity E=EnemyCity U=OwnUnit X=EnemyUnit B=Barb !=Camp $=Hut ~=Water ^=Mtn n=Hills T=Woods .=Land ?=Fog".into());
            lines.join("\n")
        }
    }

    #[pymodule]
    fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add_class::<Civ6Database>()?;
        m.add_class::<Civ6Session>()?;
        Ok(())
    }
}
