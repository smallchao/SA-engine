"""Draw docs/assets/engine-comparison.svg from engines.json and results.json.

    cargo run --release --example bench -- --json docs/benchmarks/results.json
    python docs/benchmarks/chart.py [output.svg]

results.json is written by the benchmark itself: SA-engine's speed is always a measured number,
never typed in by hand. Every other figure has its source next to it in engines.json.
"""

import json
import pathlib
import sys
from xml.sax.saxutils import escape

HERE = pathlib.Path(__file__).resolve().parent
GOLD, GREY, LINE = "#c99a3e", "#5f6f8c", "#2c384d"
TOP, ROW = 150, 56
CARDS_X, CARDS_W = 160, 150
SPEED_X = 440
FMT_X, FMT_STEP = 660, 38


def num(v):
    return f"{v:,.0f}" if v >= 10 else f"{v:.1f}"


def bar(x, y, w, color):
    r = min(4, w / 2)
    return f'<path d="M{x} {y}h{w - r:.1f}a{r} {r} 0 0 1 {r} {r}v{16 - 2 * r}a{r} {r} 0 0 1 -{r} {r}h-{w - r:.1f}z" fill="{color}"/>'


def main():
    data = json.loads((HERE / "engines.json").read_text("utf-8"))
    results = HERE / "results.json"
    if not results.is_file():
        sys.exit("results.json is missing: run the benchmark first (see the top of this file)")
    best = max(json.loads(results.read_text("utf-8"))["runs"], key=lambda r: r["games_per_sec"])
    engines = sorted(data["engines"], key=lambda e: -e["cards"])
    for e in engines:
        if e.get("ours"):
            e["speed_label"] = f"~{round(best['games_per_sec'] / 50) * 50}"
            e["speed_note"] = f"{best['threads']} threads"
        elif "speed" not in e:
            e["speed_label"], e["speed_note"] = "—", "no independent test"
        else:
            low, high = e["speed"]
            e["speed_label"] = num(low) if low == high else f"{num(low)}–{num(high)}"
            e["speed_note"] = "third-party test"
    formats = data["formats"]
    most = max(e["cards"] for e in engines)
    bottom = TOP + ROW * len(engines)
    height = bottom + 50

    label = "; ".join(
        f"{e['name']}: {e.get('cards_label', num(e['cards']))} cards, {e['speed_label']} games per second ({e['speed_note']}), "
        f"{len(e['formats'])} of {len(formats)} game types"
        for e in engines
    )
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 {height}" width="1000" height="{height}" role="img" aria-label="{escape(label)}">',
        "<style>text{font-family:ui-sans-serif,system-ui,-apple-system,'Segoe UI','Noto Sans SC',sans-serif;fill:#dfe5ef;font-size:13px}"
        ".h{font-size:18px;font-weight:700}.c{font-weight:700}.s{fill:#9aa6bb;font-size:11.5px}.b{font-weight:700}.v{font-size:18px;font-weight:700}</style>",
        f'<rect width="1000" height="{height}" rx="20" fill="#121a28"/>',
        '<text class="h" x="34" y="42">Magic rules engines with a full card pool</text>',
        f'<text class="c" x="{CARDS_X}" y="116">Cards supported</text>',
        f'<text class="c" x="{SPEED_X}" y="116">Games per second</text>',
        f'<line x1="34" y1="{TOP - 14}" x2="966" y2="{TOP - 14}" stroke="{LINE}"/>',
    ]
    for i, f in enumerate(formats):
        x = FMT_X + i * FMT_STEP
        out.append(f'<text class="s" transform="translate({x - 2} {TOP - 24}) rotate(-38)">{escape(f)}</text>')
    for i, e in enumerate(engines):
        y = TOP + i * ROW
        ours = e.get("ours")
        color, bold = (GOLD, ' class="b"') if ours else (GREY, "")
        if ours:
            out.append(f'<rect x="20" y="{y - 8}" width="960" height="{ROW - 4}" rx="10" fill="#1b2433"/>')
        out.append(f'<text{bold} x="34" y="{y + 14}">{escape(e["name"])}</text><text class="s" x="34" y="{y + 31}">{escape(e["language"])}</text>')
        w = CARDS_W * e["cards"] / most
        out.append(bar(CARDS_X, y + 2, w, color))
        out.append(f'<text{bold} x="{CARDS_X + w + 8:.1f}" y="{y + 15}">{e.get("cards_label", num(e["cards"]))}</text>')
        out.append(f'<text class="v" x="{SPEED_X}" y="{y + 15}"{' style="fill:' + GOLD + '"' if ours else ""}>{e["speed_label"]}</text>')
        out.append(f'<text class="s" x="{SPEED_X}" y="{y + 33}">{escape(e["speed_note"])}</text>')
        for j, f in enumerate(formats):
            x = FMT_X + j * FMT_STEP
            if f in e["formats"]:
                out.append(f'<path d="M{x - 6} {y + 11}l4 5 8-10" fill="none" stroke="{color if ours else "#9aa6bb"}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>')
            else:
                out.append(f'<path d="M{x - 4} {y + 11}h8" stroke="#46536a" stroke-width="2" stroke-linecap="round"/>')
    out += [
        f'<line x1="34" y1="{bottom + 2}" x2="966" y2="{bottom + 2}" stroke="{LINE}"/>',
        f'<text class="s" x="34" y="{bottom + 28}">For reference only: machines, decks and thread counts differ. Checked {data["checked"]}. Sources: docs/benchmarks/engines.json</text>',
        "</svg>",
    ]
    target = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else HERE.parent / "assets" / "engine-comparison.svg"
    target.write_text("\n".join(out) + "\n", "utf-8", newline="\n")
    print(target)


if __name__ == "__main__":
    main()
