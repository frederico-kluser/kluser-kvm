#!/usr/bin/env python3
"""Confere títulos em Conventional Commits, com até 72 caracteres."""

import re
import sys

TITULO = re.compile(
    r"^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\([^)]+\))?!?: \S.*$"
)
SUFIXO_DO_SQUASH = re.compile(r" \(#\d+\)$")

falhas = [
    t for t in map(lambda t: SUFIXO_DO_SQUASH.sub("", t), sys.argv[1:])
    if not TITULO.match(t) or len(t) > 72
]
for titulo in falhas:
    print(f"Erro: título fora do padrão: {titulo!r} — Solução: use tipo(escopo): descrição")
sys.exit(bool(falhas))
