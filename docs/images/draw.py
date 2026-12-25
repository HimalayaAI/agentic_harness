#!/usr/bin/env python3
"""Draws the README's diagrams, each for light and dark pages: python3 draw.py"""
from html import escape
from pathlib import Path

THEMES = {
    "dark": dict(bg="#0a1730", box="#10234a", line="#2b4a80", text="#eaf2ff", dim="#9db2d6", accent="#40cfde", code="#4fbf7a", stop="#f2a93b"),
    "light": dict(bg="#f7faff", box="#ffffff", line="#b9c8e2", text="#12213f", dim="#51648a", accent="#0a7d8c", code="#1f7a45", stop="#9a5b00"),
}


class Page:
    def __init__(self, w, h, theme, title):
        self.w, self.h, self.c, self.title, self.out = w, h, THEMES[theme], title, []

    def text(self, x, y, s, size=13, color="text", bold=False, anchor="start"):
        weight = ' font-weight="700"' if bold else ""
        self.out.append(f'<text x="{x}" y="{y}" font-size="{size}" fill="{self.c[color]}"{weight} text-anchor="{anchor}">{escape(s)}</text>')

    def box(self, x, y, w, h, title="", lines=(), edge="line", fill="box", dash=False, tag=None):
        d = ' stroke-dasharray="6 5"' if dash else ""
        self.out.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="9" fill="{self.c[fill]}" stroke="{self.c[edge]}" stroke-width="1.5"{d}/>')
        if title:
            self.text(x + 14, y + 25, title, 14.5, "text", True)
        for i, l in enumerate(lines):
            self.text(x + 14, y + 46 + i * 18, l, 12, "dim")
        if tag:
            self.text(x + 14, y + h - 12, tag[0], 11.5, tag[1], True)

    def arrow(self, *points, color="accent", both=False):
        p = " ".join(f"{x},{y}" for x, y in points)
        start = f' marker-start="url(#{color})"' if both else ""
        self.out.append(f'<polyline points="{p}" fill="none" stroke="{self.c[color]}" stroke-width="2" marker-end="url(#{color})"{start}/>')

    def save(self, path):
        marks = "".join(
            f'<marker id="{k}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill="{self.c[k]}"/></marker>'
            for k in ("accent", "stop"))
        Path(path).write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {self.w} {self.h}" width="{self.w}" height="{self.h}" role="img" '
            f'font-family="ui-monospace, \'JetBrains Mono\', \'SF Mono\', Menlo, Consolas, \'DejaVu Sans Mono\', monospace"><title>{escape(self.title)}</title><defs>{marks}</defs>'
            f'<rect width="{self.w}" height="{self.h}" rx="14" fill="{self.c["bg"]}"/>' + "\n".join(self.out) + "</svg>\n")


def architecture(theme):
    p = Page(960, 520, theme, "How HAL fits together")
    c = p.c
    p.out.append(f'<path d="M33 24H927a9 9 0 0 1 9 9V179a9 9 0 0 1-9 9H683a9 9 0 0 0-9 9V487a9 9 0 0 1-9 9H33a9 9 0 0 1-9-9V33a9 9 0 0 1 9-9z" fill="none" stroke="{c["accent"]}" stroke-width="1.5" stroke-dasharray="6 5"/>')
    p.text(40, 50, "YOUR MACHINE", 12, "accent", True)
    p.box(48, 68, 180, 100, "You", ["terminal UI", "hal -p, hal study", "scheduled jobs"])
    p.box(268, 68, 380, 100, "Agent loop", ["plans, calls tools, runs your repo's checks", "every step is logged and can be resumed"], edge="accent")
    p.box(714, 68, 200, 100, "Local model", ["Ollama, vLLM,", "llama.cpp"], edge="accent")
    p.box(268, 208, 380, 64, "Policy", ["allow \u00b7 ask you first \u00b7 never"])
    p.box(48, 312, 180, 160, "Findings", ["what HAL learned,", "with its sources", "", "alone: SQLite", "team: Postgres"])
    p.box(268, 312, 180, 160, "Sandbox", ["shell commands:", "no network,", "secrets hidden,", "one folder writable"])
    p.box(468, 312, 180, 160, "Tools", ["files, PDFs", "web pages, papers", "MCP connections", "helper agents"])
    p.box(714, 212, 222, 64, "Claude", ["optional"], dash=True)
    p.box(714, 306, 222, 86, "hald, for teams", ["your own server: roles,", "budgets, shared findings"], dash=True)
    p.box(714, 410, 222, 86, "Outside", ["sites, papers, services,", "when you allow them"], dash=True)
    p.arrow((228, 118), (268, 118), both=True)
    p.arrow((648, 104), (714, 104), both=True)
    p.arrow((648, 142), (692, 142), (692, 244), (714, 244), both=True)
    p.arrow((825, 306), (825, 276))
    p.arrow((458, 168), (458, 208))
    p.arrow((358, 272), (358, 312))
    p.arrow((558, 272), (558, 312))
    p.arrow((268, 240), (138, 240), (138, 312))
    p.arrow((648, 453), (714, 453), both=True)
    return p


def study(theme):
    p = Page(960, 400, theme, "How /study checks an answer")
    p.text(28, 40, "How /study gets from a question to an answer", 16, "text", True)
    p.text(28, 62, "Green steps are done by code, not by a model.", 12.5, "dim")
    steps = [
        ("Question", ["split into", "parts"], ("model", "accent")),
        ("Sources", ["your files,", "papers, web;", "kept as read"], ("code + model", "code")),
        ("Claims", ["each one with", "an exact quote"], ("model", "accent")),
        ("Quote there?", ["looked up in", "the source,", "word for word"], ("code", "code")),
        ("Says so?", ["claim and quote", "alone, in a", "new request"], ("model, or a 2nd", "accent")),
        ("Answer", ["checked claims", "only, numbered", "sources"], ("model, checked", "accent")),
    ]
    w, gap = 136, 17.6
    x = [28 + i * (w + gap) for i in range(6)]
    for i, (t, lines, tag) in enumerate(steps):
        p.box(x[i], 88, w, 136, t, lines, edge="code" if tag[1] == "code" else "line", tag=tag)
        if i:
            p.arrow((x[i - 1] + w, 150), (x[i], 150))
    p.box(412, 284, 240, 84, "No: set apart", ["listed as not backed", "by a source"], edge="stop", dash=True)
    p.box(676, 284, 256, 84, "No: cut down to its quote", ["and checked once more, or", "listed as not supported"], edge="stop", dash=True)
    p.arrow((x[3] + 60, 224), (x[3] + 60, 284), color="stop")
    p.arrow((x[4] + 68, 224), (x[4] + 68, 284), color="stop")
    p.box(28, 284, 340, 84, "Also shown", ["where sources disagree, what nobody", "answered, how thin the evidence is"])
    return p


here = Path(__file__).parent
for theme in THEMES:
    architecture(theme).save(here / f"architecture-{theme}.svg")
    study(theme).save(here / f"study-{theme}.svg")
