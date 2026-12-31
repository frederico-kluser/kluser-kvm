#!/usr/bin/env python3
"""Confere as matrizes da bancada e as referências locais dos guias de uso."""

import argparse
import csv
from collections import Counter
from functools import cache
from itertools import product
from pathlib import Path
import re
import unicodedata
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
REPORTS = ROOT / "reports"
FINAL = REPORTS / "matriz-final.csv"
SYSTEMS = {"mac": "macOS", "win": "Windows 11", "wgn": "Linux Wayland GNOME",
           "wpl": "Linux Wayland Plasma", "x11": "Linux X11"}
ROUTES = {"lan": "rede local", "dir": "internet direta", "rel": "internet por relay"}
VIDEO = {"ent": "nao", "img": "sim"}
WIFI = "Wi-Fi com entrada sintética"
FIELDS = ["id", "origem", "destino", "rota", "imagem", "estado", "evidencia", "matriz"]

COLUMNS = {
    "matriz.csv": FIELDS[:-1],
    "lan-matrix.csv": ["id", "origem", "destino", "imagem", "ambiente", "estado", "evidencia"],
    "wan-matrix.csv": ["id", "ambiente", "cenario", "esperado", "obtido", "estado", "evidencia"],
    "matriz-final.csv": FIELDS,
}


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def read(file):
    with file.open(encoding="utf-8", newline="") as source:
        reader = csv.DictReader(source)
        headers = reader.fieldnames or []
        require(headers == COLUMNS[file.name], f"Colunas inválidas em {file.name}")
        rows = list(reader)
    require(rows and all(None not in r and None not in r.values() and r.get("id") for r in rows),
            f"Campos ausentes ou excedentes em {file.name}")
    data = {r["id"]: r for r in rows}
    require(len(data) == len(rows), f"Identificador repetido em {file.name}")
    return data


def check_evidence(folder, row):
    status = row["estado"]
    evidence = row["evidencia"]
    key = row["id"]
    require(status in ("pendente", "aprovado", "reprovado", "inconclusivo"), f"Estado inválido em {key}")
    if status != "pendente":
        require(evidence, f"Falta evidência em {key}")
    if evidence:
        path = (folder / evidence).resolve()
        require(path.is_relative_to(REPORTS) and "local" not in path.relative_to(REPORTS).parts
                and path.is_file() and path.suffix == ".md" and path.stat().st_size,
                f"Relatório ausente em {key}")


def check_linux_mac(lan):
    """Confere os dois sentidos, com e sem imagem, em cada rede de ensaio."""
    systems = {"linux": "Linux", "mac": "macOS"}
    environments = {"vm": "VM Linux e macOS", "wifi": WIFI}
    wifi = {}
    for network, (a, b), image in product(environments, (("linux", "mac"), ("mac", "linux")), VIDEO):
        key = f"{network}-{a}-{b}-{image}"
        require(key in lan, f"Falta o ensaio local {key}")
        trial = lan[key]
        require(trial["ambiente"] == environments[network], f"Ambiente divergente em {key}")
        require((trial["origem"], trial["destino"], trial["imagem"]) == (systems[a], systems[b], VIDEO[image]),
                f"Computadores ou imagem divergentes em {key}")
        if network == "wifi":
            wifi[key] = trial
    return wifi


def consolidate():
    base = read(ROOT / "docs" / "matriz.csv")
    lan = read(REPORTS / "lan-matrix.csv")
    wan = read(REPORTS / "wan-matrix.csv")
    for report in (lan, wan):
        for row in report.values():
            check_evidence(REPORTS, row)
    rows = {}
    for a, b, route, image in product(SYSTEMS, SYSTEMS, ROUTES, VIDEO):
        key = "-".join((a, b, route, image))
        require(key in base, f"Falta a combinação {key}")
        primary = base[key]
        check_evidence(ROOT / "docs", primary)
        values = [primary[name] for name in FIELDS[1:5]]
        require(values == [SYSTEMS[a], SYSTEMS[b], ROUTES[route], VIDEO[image]],
                f"Identificação divergente em {key}")
        local = route == "lan"
        other = lan if local else wan
        require(key in other, f"Falta a linha de execução de {key}")
        detail = other[key]
        if local:
            require(detail["ambiente"] == "dois computadores", f"Ambiente local divergente em {key}")
            require([detail[k] for k in ("origem", "destino", "imagem")] == values[:2] + values[3:],
                    f"Computadores ou imagem divergentes em {key}")
        else:
            require(detail["ambiente"] == "duas operadoras", f"Ambiente externo divergente em {key}")
            require(detail["esperado"] == ROUTES[route], f"Rota divergente em {key}")
            scenario = f"{SYSTEMS[a]} para {SYSTEMS[b]}, imagem {VIDEO[image]}"
            require(detail["cenario"] == scenario, f"Cenário divergente em {key}")
            if detail["estado"] != "pendente":
                require(detail["obtido"].strip(), f"Resultado ausente em {key}")
            if detail["estado"] == "aprovado":
                require(detail["obtido"] == detail["esperado"], f"Rota obtida diverge em {key}")
        require(primary["estado"] == detail["estado"], f"Estado divergente em {key}")
        if primary["evidencia"] or detail["evidencia"]:
            require((ROOT / "docs" / primary["evidencia"]).resolve() ==
                    (REPORTS / detail["evidencia"]).resolve(), f"Referência divergente em {key}")
        # As linhas exclusivas do laboratório ficam fora da matriz de hardware.
        rows[key] = {**primary, "evidencia": detail["evidencia"],
                     "matriz": "lan-matrix.csv" if local else "wan-matrix.csv"}
    require(set(base) == set(rows), "A matriz-base deve conter as 150 combinações físicas")
    require(not (set(lan) & set(wan)), "Identificadores comuns às matrizes de rede")
    wifi = check_linux_mac(lan)
    virtual = []
    local_trials = {"xvfb-a-b", "xvfb-b-a", "deb-a-b", "deb-b-a", "deb-video-a-b", "video-q04", "video-b5"}
    online_trials = {f"wan-{n:02d}" for n in range(1, 35)} | {"deb-https", "deb-relay"}
    for report, trials in ((lan, local_trials), (wan, online_trials)):
        for key in sorted(trials):
            require(key in report, f"Falta o ensaio virtual {key}")
        for key, trial in report.items():
            if key in rows or key in wifi:
                continue
            require(trial["ambiente"].startswith("VM ") and not key.startswith("wifi-"),
                    f"Ambiente não identificado em {key}")
            if report is lan:
                require(trial["origem"] and trial["destino"] and trial["imagem"] in VIDEO.values(),
                        f"Percurso de laboratório incompleto em {key}")
            else:
                require(trial["cenario"] and trial["esperado"], f"Cenário incompleto em {key}")
                if trial["estado"] != "pendente":
                    require(trial["obtido"].strip(), f"Resultado ausente em {key}")
            virtual.append(trial)
    for name in ("linux", "macos", "windows"):
        clip = ROOT / "fixtures" / "video" / (name + ".h264")
        require(clip.is_file() and clip.stat().st_size > 0, f"Falta a amostra de {name}")
    return rows, virtual, list(wifi.values())


def summary(label, rows):
    counts = Counter(row["estado"] for row in rows)
    return (f"| {label} | {sum(counts.values())} | {counts['aprovado']} | {counts['reprovado']} "
            f"| {counts['inconclusivo']} | {counts['pendente']} |")


def prose(page):
    """Preserva os números das linhas e ignora os blocos de comandos."""
    fence = None
    for line in page.read_text(encoding="utf-8").splitlines():
        marker = re.match(r"^ {0,3}(`{3,}|~{3,})", line)
        if fence is None and marker:
            fence = marker[1]
        elif fence is None:
            yield line
            continue
        elif marker and marker[1].startswith(fence):
            fence = None
        yield ""


@cache
def anchors(page):
    """Identificadores dos títulos Markdown usados nos guias."""
    result = set()
    for line in prose(page):
        if not (match := re.match(r"^ {0,3}#{1,6}\s+(.+)", line)):
            continue
        label = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", match[1].strip().lower())
        slug = "".join(
            c for c in label
            if c in "-_ " or unicodedata.category(c)[0] in ("L", "N", "M")
        ).replace(" ", "-")
        name = slug
        suffix = 1
        while name in result:
            name = f"{slug}-{suffix}"
            suffix += 1
        result.add(name)
    return result


def documents():
    broken = []
    for name in ("README.md", "ROADMAP.md"):
        require((ROOT / name).is_file(), f"Guia ausente em {name}")
    pages = sorted(ROOT.glob("*.md"))
    for area in ("docs", "reports", "ops", "packaging", "fixtures", ".github"):
        pages.extend((ROOT / area).rglob("*.md"))
    pages = [p for p in pages if not p.is_relative_to(ROOT / "reports/local")]
    for page in pages:
        text = "\n".join(prose(page))
        for match in re.finditer(r"\[[^\[\]]*\]\(([^()\s]+)\)", text):
            url = urlsplit(match[1])
            if url.scheme or url.netloc:
                continue
            path = (page.parent / unquote(url.path)).resolve() if url.path else page
            valid = (path.is_relative_to(ROOT) and path.exists()
                     and not path.is_relative_to(ROOT / "reports/local"))
            if valid and url.fragment and path.suffix == ".md":
                valid = path.is_file() and unquote(url.fragment) in anchors(path)
            if not valid:
                line = text.count("\n", 0, match.start()) + 1
                broken.append(f"{page.relative_to(ROOT)}:{line} {match[1]}")
    require(not broken, "Destinos locais ausentes\n" + "\n".join(broken))
    return len(pages)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gerar", action="store_true", help="atualizar apenas a matriz consolidada")
    args = parser.parse_args()
    rows, virtual, wifi = consolidate()
    if args.gerar:
        with FINAL.open("w", encoding="utf-8", newline="") as output:
            writer = csv.DictWriter(output, fieldnames=FIELDS, lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows.values())
    require(rows == read(FINAL), "Atualize reports/matriz-final.csv com ci/evidencias.py --gerar")
    pages = documents()
    print("## Evidências do roadmap\n")
    print(f"O verificador conferiu {pages} guias e relatórios e a consistência das matrizes.\n")
    print("| Ambiente | Total | Aprovados | Reprovados | Inconclusivos | Pendentes |")
    print("|---|---:|---:|---:|---:|---:|")
    print(summary("Máquinas virtuais", virtual))
    print(summary(WIFI, wifi))
    print(summary("Computadores físicos", rows.values()))


if __name__ == "__main__":
    main()
