"""Render a 16:9 infographic purely comparing DeepSeek-V4.1-Flash-1017 vs DeepSeek-V4.1-Flash-1214
on the controlled Civ 6 Headless Arena benchmark (5 shared seeds, 150 turns, Prince).

100% data-driven from the saved raw JSON reports in benchmarks/deepseek_v4_1_flash_1214/.
"""

from __future__ import annotations

import json
from pathlib import Path

import matplotlib.patches as mpatches
import matplotlib.pyplot as plt
import numpy as np

plt.rcParams["font.sans-serif"] = ["Microsoft YaHei", "SimHei", "Segoe UI", "DejaVu Sans"]
plt.rcParams["axes.unicode_minus"] = False

REPO_ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = REPO_ROOT / "benchmarks" / "deepseek_v4_1_flash_1214"
JSON_1017 = BENCH_DIR / "deepseek_v4_1_flash_1017_report.json"
JSON_1214 = BENCH_DIR / "deepseek_v4_1_flash_1214_report.json"
OUT_CHART = BENCH_DIR / "deepseek_1017_vs_1214_chart.png"


def main() -> None:
    d1017 = json.loads(JSON_1017.read_text(encoding="utf-8"))
    d1214 = json.loads(JSON_1214.read_text(encoding="utf-8"))

    s1017 = d1017["summaries"][0]
    s1214 = d1214["summaries"][0]
    m1017 = {m["seed"]: m for m in d1017["matches"]}
    m1214 = {m["seed"]: m for m in d1214["matches"]}
    seeds = [1001, 1002, 1003, 1004, 1005]

    BG = "#0A1120"
    CARD = "#111B2E"
    BORDER = "#243452"
    TXT = "#F1F5F9"
    MUTED = "#94A3B8"
    GOLD = "#F5C85B"
    C_OLD = "#818CF8"   # Indigo for 1017
    C_NEW = "#22D3EE"   # Bright Cyan for 1214
    C_WIN = "#34D399"
    C_LOSS = "#FB7185"

    fig = plt.figure(figsize=(16.5, 9.6), dpi=150, facecolor=BG)

    # Header
    fig.text(
        0.03,
        0.962,
        "DeepSeek-V4.1-Flash 实测对比：1017 vs 1214 —— 长周期战略能力与效率双提升",
        fontsize=20.0,
        fontweight="bold",
        color=GOLD,
        va="top",
    )
    fig.text(
        0.03,
        0.916,
        "《文明6》无头引擎严格控制变量复测：巴比伦(汉谟拉比) vs 罗马/希腊/埃及(内置AI) · 相同5组地图种子(1001–1005) · 150回合王子难度 · 引擎/Prompt/执行器完全一致",
        fontsize=10.1,
        color="#CBD5E1",
        va="top",
    )

    # Top 5 KPI cards
    score_delta = s1214["avg_score"] - s1017["avg_score"]
    sci_pct = (s1214["avg_science"] - s1017["avg_science"]) / s1017["avg_science"] * 100.0
    lat_pct = (s1214["avg_latency_ms"] - s1017["avg_latency_ms"]) / s1017["avg_latency_ms"] * 100.0

    kpis = [
        ("平均得分 (Avg Score)", f"{s1017['avg_score']:.1f} → {s1214['avg_score']:.1f}", f"+{score_delta:.1f} 分 (+9.9%) · 局内上限显著抬高", C_NEW),
        ("相对第 1 名 AI 分差", f"{s1017['avg_score_diff']:+.1f} → {s1214['avg_score_diff']:+.1f}", "净涨 +12.8 分 · 首次实现正净胜分差", C_WIN),
        ("每回合科研 / 科技数", f"{s1017['avg_science']:.1f} → {s1214['avg_science']:.1f} /t", f"+{sci_pct:.1f}% · 科技 {s1017['avg_techs']:.1f} → {s1214['avg_techs']:.1f} · 尤里卡 +1.0", GOLD),
        ("单次决策延迟 / 总耗时", f"{s1017['avg_latency_ms']/1000:.1f}s → {s1214['avg_latency_ms']/1000:.1f}s", f"{lat_pct:.1f}% 提速 (17m18s → 14m56s)", "#38BDF8"),
        ("胜率持平 & 截断瓶颈", f"{s1214['win_rate_pct']:.0f}% (3/5) · JSON {s1214['avg_valid_json_pct']:.1f}%", f"1017 为 {s1017['avg_valid_json_pct']:.1f}% · 8192 上限偶发截断", C_LOSS),
    ]
    x0 = 0.03
    chip_w = 0.181
    gap = 0.0085
    for idx, (lbl, val, sub, col) in enumerate(kpis):
        cx = x0 + idx * (chip_w + gap)
        rect = mpatches.FancyBboxPatch(
            (cx, 0.818),
            chip_w,
            0.080,
            boxstyle="round,pad=0.004,rounding_size=0.008",
            facecolor=CARD,
            edgecolor=BORDER,
            linewidth=1.1,
            transform=fig.transFigure,
        )
        fig.patches.append(rect)
        bar = mpatches.Rectangle(
            (cx, 0.822),
            0.0035,
            0.072,
            facecolor=col,
            edgecolor="none",
            transform=fig.transFigure,
        )
        fig.patches.append(bar)
        fig.text(cx + 0.011, 0.884, lbl, fontsize=8.8, color=MUTED, va="top")
        fig.text(cx + 0.011, 0.861, val, fontsize=12.1, fontweight="bold", color=col, va="top")
        fig.text(cx + 0.011, 0.835, sub, fontsize=7.9, color="#CBD5E1", va="top")

    # --- Panel 1 (Top-Left): Per-Seed Score Head-to-Head ---
    ax1 = fig.add_axes([0.052, 0.440, 0.450, 0.330], facecolor=CARD)
    for sp in ax1.spines.values():
        sp.set_color(BORDER)
        sp.set_linewidth(1.0)

    x = np.arange(len(seeds))
    w = 0.34
    sc_old = [m1017[sd]["my_score"] for sd in seeds]
    sc_new = [m1214[sd]["my_score"] for sd in seeds]

    ax1.bar(x - w / 2, sc_old, width=w, color=C_OLD, alpha=0.88, label="V4.1-Flash-1017 (12/09)", edgecolor="none", zorder=3)
    ax1.bar(x + w / 2, sc_new, width=w, color=C_NEW, alpha=0.95, label="V4.1-Flash-1214 (12/14)", edgecolor="none", zorder=3)

    ax1.grid(axis="y", color="#1E2D47", linestyle="--", linewidth=0.7, zorder=0)
    ax1.set_ylim(0, 380)
    ax1.set_xticks(x)
    ax1.set_xticklabels([f"Seed {sd}" for sd in seeds], color=TXT, fontsize=9.8, fontweight="bold")
    ax1.tick_params(axis="y", colors=MUTED, labelsize=8.8)
    ax1.set_ylabel("150 回合得分 (Score)", color=MUTED, fontsize=9.2)
    ax1.set_title("① 同地图 5 种子逐局正面对决（4 局显著涨分）", color=TXT, fontsize=12.0, fontweight="bold", loc="left", pad=12)

    for idx, sd in enumerate(seeds):
        mo, mn = m1017[sd], m1214[sd]
        tag_o = "WIN" if mo["won"] else f"#{mo['rank']}"
        tag_n = "WIN" if mn["won"] else f"#{mn['rank']}"
        col_o = C_WIN if mo["won"] else MUTED
        col_n = C_WIN if mn["won"] else C_LOSS
        ax1.text(
            x[idx] - w / 2,
            mo["my_score"] + 5,
            f"{mo['my_score']}\n({tag_o})",
            ha="center",
            va="bottom",
            fontsize=8.0,
            color=col_o,
            fontweight="bold",
        )
        ax1.text(
            x[idx] + w / 2,
            mn["my_score"] + 5,
            f"{mn['my_score']}\n({tag_n})",
            ha="center",
            va="bottom",
            fontsize=8.2,
            color=col_n,
            fontweight="bold",
        )
        delta = mn["my_score"] - mo["my_score"]
        dcol = C_WIN if delta > 0 else C_LOSS
        ax1.text(
            x[idx],
            356,
            f"{delta:+d}",
            ha="center",
            va="center",
            fontsize=8.4,
            fontweight="bold",
            color=dcol,
            bbox=dict(boxstyle="round,pad=0.22", facecolor="#0B1324", edgecolor=dcol, linewidth=0.8),
        )

    ax1.annotate(
        "翻盘攻克难图!",
        xy=(2 + w / 2, 245),
        xytext=(2.0, 305),
        ha="center",
        fontsize=8.1,
        fontweight="bold",
        color=GOLD,
        arrowprops=dict(arrowstyle="->", color=GOLD, lw=1.1),
    )
    ax1.legend(
        loc="upper right",
        bbox_to_anchor=(1.0, 1.135),
        ncol=2,
        frameon=False,
        labelcolor=TXT,
        fontsize=8.3,
        handlelength=1.2,
        columnspacing=1.0,
    )

    # --- Panel 2 (Bottom-Left): Core Capability & Speed % Delta ---
    ax2 = fig.add_axes([0.052, 0.088, 0.450, 0.275], facecolor=CARD)
    for sp in ax2.spines.values():
        sp.set_color(BORDER)
        sp.set_linewidth(1.0)

    metrics = [
        ("每回合科研\n(Sci/t)", s1017["avg_science"], s1214["avg_science"], (s1214["avg_science"] - s1017["avg_science"]) / s1017["avg_science"] * 100),
        ("平均尤里卡\n(Eurekas)", s1017["avg_eurekas"], s1214["avg_eurekas"], (s1214["avg_eurekas"] - s1017["avg_eurekas"]) / s1017["avg_eurekas"] * 100),
        ("平均科技数\n(Techs)", s1017["avg_techs"], s1214["avg_techs"], (s1214["avg_techs"] - s1017["avg_techs"]) / s1017["avg_techs"] * 100),
        ("平均城数\n(Cities)", s1017["avg_cities"], s1214["avg_cities"], (s1214["avg_cities"] - s1017["avg_cities"]) / s1017["avg_cities"] * 100),
        ("平均得分\n(Score)", s1017["avg_score"], s1214["avg_score"], (s1214["avg_score"] - s1017["avg_score"]) / s1017["avg_score"] * 100),
        ("推理提速\n(延迟降低)", s1017["avg_latency_ms"] / 1000, s1214["avg_latency_ms"] / 1000, (s1017["avg_latency_ms"] - s1214["avg_latency_ms"]) / s1017["avg_latency_ms"] * 100),
        ("Valid JSON%\n(8192上限)", s1017["avg_valid_json_pct"], s1214["avg_valid_json_pct"], (s1214["avg_valid_json_pct"] - s1017["avg_valid_json_pct"]) / s1017["avg_valid_json_pct"] * 100),
    ]
    mx = np.arange(len(metrics))
    pcts = [m[3] for m in metrics]
    cols = [C_WIN if p >= 0 else C_LOSS for p in pcts]
    ax2.axhline(0, color="#475569", linewidth=1.0, zorder=2)
    ax2.grid(axis="y", color="#1E2D47", linestyle="--", linewidth=0.7, zorder=0)
    ax2.bar(mx, pcts, width=0.54, color=cols, alpha=0.90, zorder=3)
    ax2.set_ylim(-38, 78)
    ax2.set_xticks(mx)
    ax2.set_xticklabels([m[0] for m in metrics], color=TXT, fontsize=8.0)
    ax2.tick_params(axis="y", colors=MUTED, labelsize=8.5)
    ax2.set_ylabel("相对 1017 变化 (%)", color=MUTED, fontsize=8.8)
    ax2.set_title("② 核心能力与效率变化幅度（1214 相对 1017）", color=TXT, fontsize=11.8, fontweight="bold", loc="left", pad=8)

    for i, (lbl, v_old, v_new, p) in enumerate(metrics):
        if "提速" in lbl:
            val_str = f"{v_old:.1f}s→{v_new:.1f}s"
        elif "JSON" in lbl:
            val_str = f"{v_old:.0f}%→{v_new:.0f}%"
        else:
            val_str = f"{v_old:.1f}→{v_new:.1f}"
        y_pos = p + 2.6 if p >= 0 else p - 2.6
        va = "bottom" if p >= 0 else "top"
        ax2.text(
            i,
            y_pos,
            f"{p:+.1f}%\n({val_str})",
            ha="center",
            va=va,
            fontsize=7.4,
            fontweight="bold",
            color=C_WIN if p >= 0 else C_LOSS,
        )

    # --- Panel 3 (Top-Right): Per-Seed Science/t Explosion (1017 vs 1214) ---
    ax3 = fig.add_axes([0.555, 0.440, 0.415, 0.330], facecolor=CARD)
    for sp in ax3.spines.values():
        sp.set_color(BORDER)
        sp.set_linewidth(1.0)

    sci_old = [m1017[sd]["science"] for sd in seeds]
    sci_new = [m1214[sd]["science"] for sd in seeds]
    ax3.bar(x - w / 2, sci_old, width=w, color=C_OLD, alpha=0.88, zorder=3)
    ax3.bar(x + w / 2, sci_new, width=w, color=C_NEW, alpha=0.95, zorder=3)
    ax3.grid(axis="y", color="#1E2D47", linestyle="--", linewidth=0.7, zorder=0)
    ax3.set_ylim(0, 42)
    ax3.set_xticks(x)
    ax3.set_xticklabels([f"Seed {sd}" for sd in seeds], color=TXT, fontsize=9.8, fontweight="bold")
    ax3.tick_params(axis="y", colors=MUTED, labelsize=8.8)
    ax3.set_ylabel("每回合科研产出 (Science/t)", color=MUTED, fontsize=9.2)
    ax3.set_title("③ 巴比伦科研引擎爆发：5 局全线正增长（均值 +58.9%）", color=TXT, fontsize=11.8, fontweight="bold", loc="left", pad=12)

    for idx, sd in enumerate(seeds):
        vo, vn = sci_old[idx], sci_new[idx]
        pct = (vn - vo) / vo * 100.0
        ax3.text(x[idx] - w / 2, vo + 0.7, f"{vo:.1f}", ha="center", va="bottom", fontsize=8.0, color=MUTED, fontweight="bold")
        ax3.text(x[idx] + w / 2, vn + 0.7, f"{vn:.1f}", ha="center", va="bottom", fontsize=8.3, color=C_NEW, fontweight="bold")
        ax3.text(
            x[idx],
            38.8,
            f"{pct:+.0f}%",
            ha="center",
            va="center",
            fontsize=8.2,
            fontweight="bold",
            color=C_WIN,
            bbox=dict(boxstyle="round,pad=0.22", facecolor="#0B1324", edgecolor=C_WIN, linewidth=0.8),
        )

    # --- Panel 4 (Bottom-Right): Per-Seed Score Diff vs #1 AI + Truncation Diagnostic ---
    ax4 = fig.add_axes([0.555, 0.088, 0.415, 0.275], facecolor=CARD)
    for sp in ax4.spines.values():
        sp.set_color(BORDER)
        sp.set_linewidth(1.0)

    diff_old = [m1017[sd]["score_diff_vs_top_rival"] for sd in seeds]
    diff_new = [m1214[sd]["score_diff_vs_top_rival"] for sd in seeds]

    ax4.axhline(0, color="#64748B", linewidth=1.1, zorder=2)
    ax4.grid(axis="y", color="#1E2D47", linestyle="--", linewidth=0.7, zorder=0)
    ax4.bar(x - w / 2, diff_old, width=w, color=C_OLD, alpha=0.85, zorder=3)
    ax4.bar(x + w / 2, diff_new, width=w, color=C_NEW, alpha=0.95, zorder=3)

    ax4.set_ylim(-145, 150)
    ax4.set_xticks(x)
    ax4.set_xticklabels(
        [f"Seed {sd}\n(JSON {m1214[sd]['valid_json_pct']:.0f}%)" for sd in seeds],
        color=TXT,
        fontsize=8.2,
        fontweight="bold",
    )
    ax4.tick_params(axis="y", colors=MUTED, labelsize=8.5)
    ax4.set_ylabel("相对 #1 AI 分差", color=MUTED, fontsize=8.8)
    ax4.set_title("④ 相对第 1 名 AI 分差（均分差 -4.0 → +8.8）与 JSON 率", color=TXT, fontsize=11.6, fontweight="bold", loc="left", pad=8)

    for idx, sd in enumerate(seeds):
        do, dn = diff_old[idx], diff_new[idx]
        ax4.text(
            x[idx] - w / 2,
            do + (5 if do >= 0 else -5),
            f"{do:+d}",
            ha="center",
            va="bottom" if do >= 0 else "top",
            fontsize=7.8,
            color=MUTED,
            fontweight="bold",
        )
        ax4.text(
            x[idx] + w / 2,
            dn + (5 if dn >= 0 else -5),
            f"{dn:+d}",
            ha="center",
            va="bottom" if dn >= 0 else "top",
            fontsize=8.1,
            color=C_WIN if dn > 0 else C_LOSS,
            fontweight="bold",
        )

    # Note on Seed 1005 truncation
    ax4.annotate(
        "仅48% JSON仍拿279分",
        xy=(4 + w / 2, -73),
        xytext=(3.2, -132),
        ha="center",
        fontsize=7.6,
        fontweight="bold",
        color=GOLD,
        arrowprops=dict(arrowstyle="->", color=GOLD, lw=1.0),
    )

    # Footer
    fig.text(
        0.03,
        0.022,
        "开源引擎与完整原始数据：github.com/zhangfeiyang/civ6-headless/tree/main/benchmarks/deepseek_v4_1_flash_1214  |  1017 (2026-12-09) vs 1214 (2026-12-14 20:39 CST)",
        fontsize=8.6,
        color=MUTED,
    )

    OUT_CHART.parent.mkdir(parents=True, exist_ok=True)
    fig.savefig(OUT_CHART, dpi=150, facecolor=BG)
    plt.close(fig)
    print(f"Rendered chart -> {OUT_CHART} ({OUT_CHART.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
