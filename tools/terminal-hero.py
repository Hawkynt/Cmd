#!/usr/bin/env python3
"""Renders the README hero: a terminal window showing the real `cmd` binary running docs/demo.bat.

Nothing in the picture is typed by hand: the batch file is the committed demo, and the output is
whatever the binary prints, so the image cannot drift from what Cmd actually does.

    tools/terminal-hero.py --cmd target/release/cmd [--script docs/demo.bat] [--out docs/hero.svg]
"""
import argparse
import html
import os
import subprocess
import sys

FONT = "ui-monospace, SFMono-Regular, Menlo, Consolas, 'DejaVu Sans Mono', 'Liberation Mono', monospace"
SIZE, LINE, PAD, BAR = 16, 22, 28, 40
CHAR = SIZE * 0.61
COLORS = {"prompt": "#7ee787", "command": "#e6edf3", "source": "#d2a8ff", "output": "#c9d1d9", "dim": "#8b949e"}


def session(cmd: str, script: str) -> list[tuple[str, str]]:
    folder, name = os.path.split(os.path.abspath(script))
    with open(script, encoding="utf-8") as f:
        source = f.read().splitlines()
    run = subprocess.run([os.path.abspath(cmd), name], cwd=folder, capture_output=True, text=True, check=True)
    lines = [("prompt", f"$ cat {name}")]
    lines += [("source", l) for l in source]
    lines += [("prompt", f"$ cmd {name}")]
    lines += [("output", l) for l in run.stdout.splitlines()]
    lines += [("prompt", "$ ")]
    return lines


def render(lines: list[tuple[str, str]], title: str) -> str:
    width = int(max(len(t) for _, t in lines) * CHAR + 2 * PAD)
    width = max(width, 640)
    height = BAR + PAD + len(lines) * LINE + PAD // 2
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-label="{html.escape(title)}">',
        f"<title>{html.escape(title)}</title>",
        f'<rect width="{width}" height="{height}" rx="12" fill="#0d1117" stroke="#30363d"/>',
        f'<path d="M0 12a12 12 0 0 1 12-12h{width - 24}a12 12 0 0 1 12 12v{BAR - 12}h-{width}z" fill="#161b22"/>',
    ]
    for i, color in enumerate(["#ff5f56", "#ffbd2e", "#27c93f"]):
        out.append(f'<circle cx="{22 + i * 22}" cy="{BAR // 2}" r="6.5" fill="{color}"/>')
    out.append(f'<text x="{width / 2}" y="{BAR // 2 + 5}" text-anchor="middle" font-family="{FONT}" font-size="14" fill="{COLORS["dim"]}">{html.escape(title)}</text>')
    y = BAR + PAD
    for kind, text in lines:
        if kind == "prompt":
            body = f'<tspan fill="{COLORS["prompt"]}">$</tspan><tspan fill="{COLORS["command"]}">{html.escape(text[1:])}</tspan>'
        else:
            body = html.escape(text)
        fill = COLORS.get(kind, COLORS["output"])
        out.append(f'<text x="{PAD}" y="{y}" font-family="{FONT}" font-size="{SIZE}" fill="{fill}" xml:space="preserve">{body}</text>')
        y += LINE
    out.append("</svg>")
    return "\n".join(out) + "\n"


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--cmd", required=True, help="the cmd binary to run")
    p.add_argument("--script", default="docs/demo.bat")
    p.add_argument("--out", default="docs/hero.svg")
    a = p.parse_args()
    lines = session(a.cmd, a.script)
    svg = render(lines, f"cmd {os.path.basename(a.script)} on Linux")
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(svg)
    print(f"wrote {a.out} ({len(lines)} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
