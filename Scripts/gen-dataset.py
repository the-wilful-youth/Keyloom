#!/usr/bin/env python3 -I
"""Deterministic benchmark dataset: bench fixtures + N generated "ordinary" snippets, as a Keyloom JSON archive.
Usage: Scripts/gen-dataset.py N OUT.json [TEMPLATES=0]   (prints dataset characteristics to stderr)
TEMPLATES: how many of the N generated snippets are templates (dates, counters, variables; RC-1 uses 100 at 1k).
The ordinary snippets are generated first from the same seed, so their shortcuts and bodies don't depend on TEMPLATES."""
import json, random, statistics, sys

n, out = int(sys.argv[1]), sys.argv[2]
n_templates = int(sys.argv[3]) if len(sys.argv) > 3 else 0
rng = random.Random(1729 + n)
WORDS = ("the quick brown fox jumps over lazy dog please find attached regards meeting tomorrow thanks project "
         "update review schedule invoice address phone deadline research proposal university department").split()
EMOJI = ["☕️", "👩🏽‍💻", "✅", "🚀", "日本語", "café", "naïve", "Ωμέγα"]

fixtures = [  # used by KeyloomBench edge cases; keep in sync with Benchmarks/KeyloomBench/main.swift
    {"shortcut": "/kl", "content": "Keyloom expanded this ✓", "name": "bench /kl"},
    {"shortcut": "/ml", "content": "Line one\nLine two", "name": "bench multiline"},
    {"shortcut": ";café", "content": "☕️ coffee 👩🏽‍💻", "name": "bench unicode"},
    {"shortcut": "brb", "content": "be right back", "trigger": "delimiter", "name": "bench delimiter"},
    {"shortcut": "/email", "content": "EMAIL-LONG", "name": "bench overlap long"},
    {"shortcut": "mail", "content": "MAIL-SHORT", "name": "bench overlap short"},
    {"shortcut": "/off", "content": "DISABLED", "enabled": False, "name": "bench disabled"},
    # Phase 10 template fixtures (KeyloomBench TEMPLATE cases); the counter lives in the dataset database only.
    {"shortcut": "/kdate", "content": "Year {date:yyyy} ✓", "isTemplate": True, "name": "bench template date"},
    {"shortcut": "/kcnt", "content": "CNT-{counter:bench|6}.", "isTemplate": True, "name": "bench template counter"},
    {"shortcut": "/kmlu", "content": "Ünïcødé ✓\n{date:yyyy-MM-dd}\n日本語 👩🏽‍💻 end", "isTemplate": True,
     "name": "bench template multiline unicode"},
]
TEMPLATE_BODIES = ["Dear {var:name|colleague},\n{cursor}\nRegards", "Ref INV-{date:yyyy}-{counter:inv|4}",
                   "Meeting on {date:EEEE d MMMM|+7d}", "{upper:urgent} {date:iso}", "Today {date:yyyy-MM-dd} at {time:HH:mm}"]

def body():
    r = rng.random()
    target = rng.randint(20, 200) if r < 0.70 else rng.randint(200, 1000) if r < 0.95 else rng.randint(1000, 4000)
    words, length = [], 0
    while length < target:
        w = rng.choice(WORDS) if rng.random() > 0.05 else rng.choice(EMOJI)
        words.append(w); length += len(w) + 1
    text = " ".join(words)[:target]
    if rng.random() < 0.20:  # multiline
        parts = text.split(" ")
        for i in range(len(parts) // 12):
            parts[rng.randrange(len(parts))] += "\n"
        text = " ".join(parts).replace("\n ", "\n")
    return text.strip() or "x"

snippets = list(fixtures)
n_plain = max(0, n - len(fixtures) - n_templates)
for i in range(n_plain):
    delim = rng.random() < 0.10
    snippets.append({
        "shortcut": f"d{i:05d}" if delim else f";g{i:05d}",
        "trigger": "delimiter" if delim else "immediate",
        "name": f"Generated {i}", "content": body(),
        "folder": rng.choice(["Work", "Personal", "Research", None]),
        "enabled": rng.random() > 0.05,
    })
for i in range(min(n_templates, max(0, n - len(fixtures)))):
    snippets.append({"shortcut": f";t{i:05d}", "name": f"Template {i}", "content": TEMPLATE_BODIES[i % len(TEMPLATE_BODIES)],
                     "isTemplate": True, "folder": "Templates"})
snippets = snippets[:max(n, len(fixtures))]
json.dump({"format": "keyloom", "version": 1, "snippets": snippets}, open(out, "w"), ensure_ascii=False)

lens = [len(s["content"]) for s in snippets]
print(f"snippets={len(snippets)} content_chars mean={statistics.mean(lens):.0f} median={statistics.median(lens):.0f} "
      f"max={max(lens)} total={sum(lens)} multiline={sum(chr(10) in s['content'] for s in snippets)} "
      f"delimiter={sum(s.get('trigger') == 'delimiter' for s in snippets)} disabled={sum(s.get('enabled') is False for s in snippets)} "
      f"templates={sum(bool(s.get('isTemplate')) for s in snippets)}",
      file=sys.stderr)
