"""Regressões do verificador. Nenhuma alteração nas medições versionadas."""

import csv
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import evidencias as ev


class Evidence(unittest.TestCase):
    def setUp(self):
        self.data = {
            f.name: ev.read(f)
            for f in (ev.ROOT / "docs/matriz.csv", ev.REPORTS / "lan-matrix.csv", ev.REPORTS / "wan-matrix.csv")
        }

    def test_dados_invalidos(self):
        # A situação das linhas de hardware pode mudar. Fixe só o necessário para cada teste.
        cases = [
            ("matriz.csv", "mac-win-dir-ent", None, "Falta a combinação"),
            ("matriz.csv", "mac-mac-lan-img", dict(estado="aprovado", evidencia=""), "Falta evidência"),
            ("matriz.csv", "win-win-rel-img", dict(origem="Linux X11"), "Identificação divergente"),
            ("matriz.csv", "mac-win-lan-ent", dict(evidencia="../README.md"), "Relatório ausente"),
            ("matriz.csv", "win-x11-dir-ent", dict(estado="pronto"), "Estado inválido"),
            ("lan-matrix.csv", "deb-video-a-b", None, "Falta o ensaio virtual"),
            ("lan-matrix.csv", "deb-a-b", dict(ambiente="dois computadores"), "não identificado"),
            ("lan-matrix.csv", "xvfb-b-a", dict(imagem="false"), "Percurso de laboratório incompleto"),
            ("lan-matrix.csv", "vm-linux-mac-ent", None, "Falta o ensaio local"),
            ("lan-matrix.csv", "vm-mac-linux-img", dict(ambiente=ev.WIFI), "Ambiente divergente"),
            ("lan-matrix.csv", "vm-linux-mac-img", dict(origem="macOS"), "Computadores ou imagem"),
            ("lan-matrix.csv", "wifi-mac-linux-ent", None, "Falta o ensaio local"),
            ("lan-matrix.csv", "wifi-mac-linux-img", dict(ambiente="VM Linux e macOS"), "Ambiente divergente"),
            ("lan-matrix.csv", "wifi-linux-mac-ent", dict(destino="Linux"), "Computadores ou imagem"),
            ("lan-matrix.csv", "wifi-linux-mac-img", dict(imagem="nao"), "Computadores ou imagem"),
            ("lan-matrix.csv", "wifi-mac-linux-ent", dict(estado="aprovado", evidencia=""), "Falta evidência"),
            ("wan-matrix.csv", "deb-https", None, "Falta o ensaio virtual"),
            ("wan-matrix.csv", "wan-05", dict(estado="aprovado", evidencia="wan-sim.md", obtido=" "), "Resultado ausente"),
            ("wan-matrix.csv", "wan-08", dict(cenario=""), "Cenário incompleto"),
            ("wan-matrix.csv", "mac-mac-rel-img", dict(esperado="rede local"), "Rota divergente"),
        ]
        for name, key, changes, message in cases:
            with self.subTest(name=name, key=key):
                rows = self.data[name].copy()
                if changes is None:
                    del rows[key]
                else:
                    rows[key] = {**rows[key], **changes}
                source = {**self.data, name: rows}
                with patch.object(ev, "read", side_effect=lambda f: source[f.name]):
                    with self.assertRaisesRegex(SystemExit, message):
                        ev.consolidate()

    def test_aprovacao_precisa_da_rota_pedida(self):
        key = "mac-win-rel-ent"
        main = self.data["matriz.csv"][key]
        trial = self.data["wan-matrix.csv"][key]
        main.update(estado="aprovado", evidencia="../reports/wan-sim.md")
        trial.update(estado="aprovado", evidencia="wan-sim.md", obtido="internet direta")
        with patch.object(ev, "read", side_effect=lambda f: self.data[f.name]):
            with self.assertRaisesRegex(SystemExit, "Rota obtida"):
                ev.consolidate()
            trial["obtido"] = trial["esperado"]
            main["evidencia"] = "../reports/m1-lan.md"
            with self.assertRaisesRegex(SystemExit, "Referência divergente"):
                ev.consolidate()

    def test_resumo_separa_os_ambientes(self):
        physical, virtual, wifi = ev.consolidate()
        self.assertEqual(len(physical), 150)
        expected = {"linux-mac-ent", "linux-mac-img", "mac-linux-ent", "mac-linux-img"}
        self.assertCountEqual((r["id"] for r in wifi), ("wifi-" + key for key in expected))
        self.assertTrue(all(r["ambiente"] == "Wi-Fi com entrada sintética" for r in wifi))
        self.assertTrue(all(r["ambiente"].startswith("VM ") for r in virtual))
        self.assertTrue({"vm-" + key for key in expected} <= {r["id"] for r in virtual})
        self.assertFalse(set(physical).intersection(r["id"] for r in virtual + wifi))
        rows = [{"estado": status} for status in ("reprovado", "pendente", "reprovado", "aprovado")]
        self.assertEqual(ev.summary("VM", rows), "| VM | 4 | 1 | 2 | 0 | 1 |")

    def test_estrutura_do_csv(self):
        with TemporaryDirectory() as directory:
            file = Path(directory) / "matriz.csv"
            header = ev.COLUMNS[file.name]
            row = list(next(iter(self.data[file.name].values())).values())
            for lines, error in (
                ([header, row, row], "repetido"),
                ([header, row[:-1]], "Campos ausentes"),
                ([header, row + ["extra"]], "excedentes"),
                ([header[:-1], row[:-1]], "Colunas inválidas"),
            ):
                with self.subTest(error=error):
                    with file.open("w", encoding="utf-8", newline="") as out:
                        csv.writer(out).writerows(lines)
                    with self.assertRaisesRegex(SystemExit, error):
                        ev.read(file)

    def test_ancoras_e_escopo(self):
        with TemporaryDirectory() as directory, patch.object(ev, "ROOT", Path(directory).resolve()):
            guide = ev.ROOT / "ROADMAP.md"
            guide.write_text("# Ação\n# Ação\n```sh\n[exemplo](ausente)\n```\n", encoding="utf-8")
            self.assertEqual(ev.anchors(guide), {"ação", "ação-1"})
            index = ev.ROOT / "README.md"
            index.write_text("[ok](ROADMAP.md#a%C3%A7%C3%A3o-1)\n[erro](ROADMAP.md#ausente)\n"
                             "[fora](../)\n", encoding="utf-8")
            notes = ev.ROOT / "reports/local/amostra.md"
            notes.parent.mkdir(parents=True)
            notes.write_text("[local](arquivo-inexistente)", encoding="utf-8")
            (ev.ROOT / "CONTRIBUTING.md").write_text(
                "[indisponível](reports/local/amostra.md)", encoding="utf-8")
            with self.assertRaises(SystemExit) as ctx:
                ev.documents()
            self.assertCountEqual(str(ctx.exception).splitlines()[1:], [
                "README.md:2 ROADMAP.md#ausente", "README.md:3 ../",
                "CONTRIBUTING.md:1 reports/local/amostra.md",
            ])


if __name__ == "__main__":
    unittest.main()
