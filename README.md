# `civ6-headless` — Data-Driven Headless *Civilization VI* Engine (Rust + PyO3)

一个**零前端渲染、纯后台数据驱动**的《文明6》无头策略引擎，采用 **Rust 核心引擎 + PyO3 Python 绑定** 架构：

- **直接读取本机 `DebugGameplay.sqlite`**（428 张表、77 科技、61 市政、126 尤里卡/鼓舞、145 单位、138 建筑与奇观、36 区域、3,290 条 Modifiers），零硬编码游戏数据、零版权素材分发。
- **复刻 Firaxis 底层 Modifier 架构**：`Collection -> RequirementSet -> EffectType` 通用规则评估器 + 实时 **SQLite 机制覆盖率仪表盘（Parity Dashboard）**，清晰展示已覆盖的 `EffectType` / `RequirementType` / `Modifiers` 比例。
- **两种模式同时支持**：
  1. **多核并行 AI 批量跑局与局势统计**：Rust `rayon` 释放 Python GIL，多核并行推演数十/上百局并输出 Markdown / JSON / CSV 局势报告；也支持接入自定义 Python / LLM / 强化学习 Agent。
  2. **纯文字后台指挥官（Text Commander REPL）**：无需打开任何游戏图形界面，通过终端战报、ASCII 战争迷雾六角雷达与文字指令亲自游玩。

---

## 目录结构

```text
civ6-headless/
├── Cargo.toml                 # Rust crate + PyO3 cdylib + 原生 CLI (civ6-sim)
├── pyproject.toml             # Maturin 构建配置
├── src/
│   ├── db.rs                  # DebugGameplay.sqlite 全量数据加载器
│   ├── hex.rs                 # Civ 6 odd-r 柱面六角格数学与 A* 寻路
│   ├── mapgen.rs              # 确定性种子大陆/河流/资源/蛮族营地地图生成器
│   ├── modifiers.rs           # Modifier 引擎 + 实时机制覆盖率统计 (ParityReport)
│   ├── state.rs               # 完整局势状态与遥测数据结构
│   ├── actions.rs             # 强类型玩家/AI 动作接口与规则校验
│   ├── rules.rs               # Phase 1 核心规则引擎（城市/拍区锁锤/科技市政尤里卡/战斗/外交/胜利）
│   ├── phase2.rs              # Phase 2 迭起兴衰+风云变幻（忠诚度/总督/时代/气候灾害/宗教/伟人文化/间谍/世界议会）
│   ├── phase3.rs              # Phase 3 城邦宗主 + 新纪元季票模式（蛮族氏族/垄断与公司/丧尸防御）
│   ├── ai.rs                  # 严格遵守战争迷雾的内置高速启发式 AI（全三阶段系统感知）
│   ├── telemetry.rs           # 单局/多核并行批量推演与统计聚合器
│   ├── lib.rs                 # PyO3 Python 绑定 (Civ6Database / Civ6Session)
│   └── main.rs                # 原生 Rust CLI (civ6-sim)
├── python/civ6_headless/
│   ├── __init__.py            # Pythonic 封装接口
│   ├── analytics.py           # 自定义 Agent 回调、Markdown/JSON/CSV 战报导出
│   ├── cli.py                 # 命令行工具（parity / benchmark / play 纯文字对战）
│   └── llm_arena.py           # 控制变量 LLM 对战评测框架（OpenAI 兼容 / Gemini SDK）
├── benchmarks/
│   └── deepseek_v4_1_flash_1214/  # DeepSeek-V4.1-Flash-1017 vs 1214 同种子复测完整报告与原始 JSON
├── scripts/
│   ├── firetuner_diff_check.py            # SQLite 数据表与核心规则公式自动化对拍校验
│   └── render_deepseek_comparison_chart.py # DeepSeek 版本对比信息图渲染脚本
└── tests/
    └── test_engine.py         # Pytest 全链路集成测试（Phase 1+2+3）
```

---

## 快速开始

### 1. 编译安装 Python 扩展（Windows / Python 3.12）

```powershell
.\.venv\Scripts\Activate.ps1
maturin develop --release
pytest -v
```

### 2. 查看当前机制还原度（实时对比本机 `DebugGameplay.sqlite`）

```powershell
python -m civ6_headless.cli parity
```

### 3. 多核并行 AI 批量跑局 & 局势统计

```powershell
python -m civ6_headless.cli benchmark --games 32 --turns 200 --difficulty DIFFICULTY_DEITY --out-dir reports/deity_32
```

### 4. 纯文字后台指挥官模式（零图形界面亲自游玩）

```powershell
python -m civ6_headless.cli play --difficulty DIFFICULTY_DEITY --turns 250
```

### 5. 在 Python 中接入自定义 AI / LLM / RL 策略

```python
from civ6_headless import Civ6Database, default_config
from civ6_headless.analytics import run_single_agent_match

db = Civ6Database()  # 自动检测本地 DebugGameplay.sqlite
cfg = default_config(difficulty="DIFFICULTY_DEITY", max_turns=200, seed=42)

def my_agent(obs):
    actions = []
    for u in obs["units"]:
        if u["unit_type"] == "UNIT_SETTLER":
            actions.append({"type": "found_city", "unit_id": u["id"], "name": None})
    return actions

result = run_single_agent_match(db, my_agent, config=cfg, player_id=0)
print(result["victory"], result["metrics"])
```

---

## 分阶段全机制路线图

- **Phase 1（已完成）**：SQLite 全量规则加载、六角格与战争迷雾、Modifier 引擎骨架、城市成长/拍区锁锤/相邻加成、77 科技 + 61 市政 + 126 尤里卡（含巴比伦 100% 尤里卡与汉谟拉比首区免费建筑）、政体与政策卡、官方战斗伤害公式与城防、建造者/砍树/商路/蛮族、多核批量统计与纯文字指挥官 CLI。
- **Phase 2（已完成）**：忠诚度与自由城市叛乱、8 名总督（48 晋升 / 75 修正器）、世界时代与黄金/黑暗/英雄时代（156 时代分时刻 + 12 纪念）、电力电网/战略资源消耗/CO2 排放/气候变化 0–7 阶段与自然灾害（34 种事件）、万神殿/宗教传播/神学战与宗教胜利、212 位伟人共享池与 355 巨作主题化+文化胜利、间谍行动、外交支持/世界议会（19 决议）与外交胜利（20 DVP）——完整 6 大胜利条件闭环。
- **Phase 3（已完成 · 实测 `3,171/3,290` Modifiers = `96.4%`、`228` 精确 + `358` 语义族 = `586/749` EffectTypes、`856/886` Requirements = `96.6%`）**：
  - **城邦与宗主国系统**：直接读取 SQLite 全部城邦定义、6 大城邦类别、1/3/6 使者梯度收益、影响力累积使者、宗主国 `TraitModifiers` 动态注入 Modifier 引擎、每宗主国 `+1` 外交支持/回合与征召军事单位（Levy Military）。
  - **蛮族氏族模式（Barbarian Clans）**：7 种官方 `BarbarianTribes`、雇佣/贿赂/煽动动作与转化点数自动演化为城邦（32 局实测场均 `1.62` 个氏族转化为城邦）。
  - **垄断与公司模式（Monopolies & Corporations）**：28 种行业（`ResourceIndustries`）与 28 种公司（`ResourceCorporations`）、产品槽位与全球 `>=60%` 奢侈品垄断金币/旅游倍率。
  - **丧尸防御模式（Zombie Defense）**：`UNIT_MODE_ZOMBIE` 官方公式 `20 + floor(deaths * 0.5)` 与对 AI `-5` 战力修正、战斗死亡墓地复活队列、古代/现代防御陷阱、黑暗信号/超度亡灵项目与攻破无城墙非首都城市自动夷平。
  - **性能与校验**：32 局神级全模式并行推演（`6,380` 回合）耗时 `30.2 s`，实测 **`211.0 turns/sec`**；`pytest` **8/8** 通过，`scripts/firetuner_diff_check.py` **14/14** 通过。

---

## LLM Arena 实测：DeepSeek-V4.1-Flash-1017 vs 1214 同种子复测

在完全一致的 5 组共享地图种子（`[1001–1005]`）、`150` 回合王子对称开局、Phase 1–3 全模式与相同无状态 Prompt / 战术执行器下，对 DeepSeek 官方 2026-12-14 发布的 **`DeepSeek-V4.1-Flash-1214`** 与前代 **`1017`** 进行了严格控制变量复测：

| 版本 / 对照模型 | 胜率 | 均排 | 均分 | 相对 #1 AI | 均科技 | 均科研/t | 单次延迟 |
| :--- | ---: | :---: | ---: | ---: | ---: | ---: | ---: |
| **BuiltIn-Gemini-Pro** (`builtin:pro`) | **60.0%** | #1.40 | **275.8** | +25.4 | 23.8 | 36.1 | 77.1 s |
| **BuiltIn-Gemini-Flash** (`builtin:flash`) | **60.0%** | #2.00 | **253.0** | +20.0 | 21.2 | 25.3 | 16.1 s |
| **DeepSeek-V4.1-Flash-1214** (`deepseek-flash`) | **60.0%** | **#1.60** | **241.0** | **+8.8** | **19.6** | **23.2** | **28.9 s** |
| DeepSeek-V4.1-Flash-1017 (`deepseek-flash`) | 60.0% | #1.60 | 219.2 | -4.0 | 17.4 | 14.6 | 34.3 s |
| **Rust-AI-Baseline** (`rust-heuristic`) | 20.0% | #1.80 | 212.6 | -2.2 | 16.4 | 16.7 | — |

👉 完整逐局对比、原始遥测 JSON、图表与复现命令见：[**`benchmarks/deepseek_v4_1_flash_1214/README.md`**](benchmarks/deepseek_v4_1_flash_1214/README.md)

---

## 版权与开源协议声明

- 本仓库采用 **MIT License**（见 [LICENSE](LICENSE)），仅包含引擎源代码、测试与分析工具。
- 本仓库**不包含、也不分发**任何《席德·梅尔的文明VI》（*Sid Meier's Civilization VI*）受版权保护的游戏数据库、美术、音频或文本素材。运行引擎需使用玩家本机合法安装的 *Civilization VI* 生成的 `DebugGameplay.sqlite`（自动检测或通过环境变量 `CIV6_SQLITE_PATH` 指定）。
- *Civilization VI* 为 Firaxis Games / 2K / Take-Two Interactive 的注册商标，本项目为社区非官方开源研究工程。
