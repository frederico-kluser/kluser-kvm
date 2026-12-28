"""Testes do verificador, com inventários fictícios de `fixtures/infra`.

    python3 -m unittest discover -s ops/preflight
"""

import ast
import copy
import json
import pathlib
import re
import subprocess
import sys
import unittest

import verificar

HERE = pathlib.Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "fixtures" / "infra"
SECRET = "CREDENCIAL-FICTICIA"


def load(name):
    return json.loads((FIXTURES / f"{name}.json").read_text(encoding="utf-8"))


def patched(doc, change):
    """Aplica uma mudança: mapas se somam, `null` apaga. Listas de rotas são mudadas pelo nome."""
    if not isinstance(change, dict):
        return copy.deepcopy(change)
    if isinstance(doc, list):
        rows = patched({row["host"]: row for row in doc}, change)
        return [{"host": host, **row} for host, row in rows.items()]
    result = copy.deepcopy(doc) if isinstance(doc, dict) else {}
    for key, value in change.items():
        if value is None and key not in ("pid", "alias_of"):
            result.pop(key, None)
        else:
            result[key] = patched(result.get(key), value)
    return result


def published():
    """O inventário depois de publicar a rota da proposta."""
    host, upstream = "kvm.example.com", "http://127.0.0.1:19445"
    base = load("inventario")
    row = {"alias_of": None, "upstream": upstream, "persist": False, "gate": False, "dns": "cname"}
    entry = {"host": host, "upstream": upstream, "gate": False, "persist": False, "dns": "cname"}
    return patched(
        base,
        {
            "live": {host: {**row, "stale": False, "live": True, "zone": "example.com"}},
            "registry": {
                "routes": {"kvm": {**entry, "machine": "servidor-a", "note": "sinalizador do kvm"}}
            },
            "router": {"routes": [*base["router"]["routes"], host]},
        },
    )


def dump(doc):
    return json.dumps(doc, ensure_ascii=False).encode()


def judge(action, inventory, previous=None, policy=None, proposal=None):
    codes, counts = verificar.judge(
        action,
        dump(patched(load("politica"), policy or {})),
        dump(patched(load("proposta"), proposal or {})),
        dump(inventory),
        None if previous is None else dump(previous),
    )
    return codes, verificar.render(action, codes, counts)


class Vocabulary(unittest.TestCase):
    """Comparações que também exigem que a resposta só tenha textos fixos e contagens."""

    FIXED = {f"- {code}: {text}" for code, text in verificar.REASONS.items()} | {
        f"{word}: {text}" for word in ("APROVADO", "RECUSADO") for text in verificar.VERDICTS.values()
    }
    COUNTS = re.compile(r"rotas vivas: \d+ · registradas: \d+ · de emergência: \d+")

    def assert_judged(self, result, expected):
        codes, text = result
        self.assertEqual(sorted(codes), sorted(expected))
        self.assert_only_fixed_text(text)
        self.assertTrue(text.startswith("RECUSADO" if expected else "APROVADO"))

    def assert_only_fixed_text(self, text):
        for line in text.splitlines():
            self.assertTrue(line in self.FIXED or self.COUNTS.fullmatch(line), line)


class Publish(Vocabulary):
    def test_so_a_configuracao_segura_e_aprovada(self):
        cases = load("casos")
        self.assertEqual([c["caso"] for c in cases if not c["motivos"]], [cases[0]["caso"]])
        for case in cases:
            with self.subTest(case["caso"]):
                inventory = patched(load("inventario"), case.get("inventario", {}))
                result = judge(
                    "publicar", inventory, policy=case.get("politica"), proposal=case.get("proposta")
                )
                self.assert_judged(result, case["motivos"])

    def test_todo_motivo_existe_e_e_exercitado(self):
        used = {code for case in load("casos") for code in case["motivos"]}
        elsewhere = {
            "erro-interno",
            "inventario-ilegivel",
            "mudanca-inesperada",
            "rota-ausente",
            "rota-inativa",
            "rota-de-outro-dono",
        }
        self.assertEqual(used | elsewhere, set(verificar.REASONS))

    def test_entrada_que_nao_e_json_estrito_e_recusada_sem_ser_repetida(self):
        good = [dump(load(name)) for name in ("politica", "proposta", "inventario")]
        broken = {
            "vazia": b"",
            "texto": SECRET.encode(),
            "cortada": good[2][:-20],
            "não é UTF-8": b'{"live": "\xff\xfe"}',
            "chave repetida": b'{"live": [], "live": [1]}',
            "número especial": b'{"live": NaN}',
            "aninhada demais": b"[" * 200_000,
            "grande demais": good[2] + b" " * verificar.MAX_INPUT,
        }
        for why, raw in broken.items():
            with self.subTest(why):
                codes, counts = verificar.judge("publicar", good[0], good[1], raw)
                self.assert_judged((codes, verificar.render("publicar", codes, counts)), ["inventario-ilegivel"])
        for other in (b"null", b"[]", b"3", b'"x"', b"{}"):
            codes, _ = verificar.judge("publicar", good[0], good[1], other)
            self.assertEqual(codes, ["inventario-parcial"])
            self.assertEqual(verificar.judge("publicar", other, good[1], good[2])[0], ["politica-malformada"])
            self.assertEqual(verificar.judge("publicar", good[0], other, good[2])[0], ["proposta-malformada"])

    def test_nome_repetido_na_lista_viva(self):
        inventory = load("inventario")
        inventory["live"].append({**inventory["live"][0], "host": "PAINEL.example.com"})
        self.assert_judged(judge("publicar", inventory), ["inventario-contraditorio"])

    def test_roteador_precisa_de_um_processo_e_uma_entrada_por_nome(self):
        inventory = load("inventario")
        routes = inventory["router"]["routes"]
        for change, reason in (
            ({"pid": 0}, "roteador-parado"),
            ({"routes": [*routes, routes[0].upper() + "."]}, "inventario-contraditorio"),
        ):
            with self.subTest(reason):
                self.assert_judged(judge("publicar", patched(inventory, {"router": change})), [reason])

    def test_falha_inesperada_recusa(self):
        original = verificar.check_free
        verificar.check_free = lambda *_: 1 / 0
        try:
            self.assert_judged(judge("publicar", load("inventario")), ["erro-interno"])
        finally:
            verificar.check_free = original


class Revert(Vocabulary):
    def test_so_retira_a_rota_que_esta_implantacao_criou(self):
        host = "kvm.example.com"
        self.assert_judged(judge("reverter", published()), [])
        self.assert_judged(judge("reverter", load("inventario")), ["rota-ausente"])
        ours = {"registry": {"routes": {"kvm": {}}}}
        for why, change, expected in (
            ("nota de outra pessoa", {"note": "meu blog"}, ["rota-de-outro-dono"]),
            ("sem nota", {"note": None}, ["rota-de-outro-dono"]),
            ("outra máquina", {"machine": "servidor-b"}, ["rota-de-outro-dono"]),
            ("virou emergência", {"note": "kill-switch"}, ["destino-de-emergencia", "rota-de-outro-dono"]),
        ):
            with self.subTest(why):
                ours["registry"]["routes"]["kvm"] = change
                self.assert_judged(judge("reverter", patched(published(), ours)), expected)
        for why, change, expected in (
            ("destino trocado de caminho", {"upstream": "http://127.0.0.1:19445/x"}, ["rota-de-outro-dono"]),
            ("com senha no endereço", {"gate": True}, ["senha-no-endereco"]),
            ("persistente", {"persist": True}, ["persistencia-inesperada"]),
            ("virou alias", {"alias_of": "docs.example.com"}, ["rota-de-outro-dono"]),
        ):
            with self.subTest(why):
                changed = patched(published(), {"live": {host: change}})
                self.assert_judged(judge("reverter", changed), expected)
        for why, change, expected in (
            ("outra rota virou alias dela", {"live": {"manual.example.com": {"alias_of": host}}}, ["alias"]),
            (
                "outra rota usa a mesma porta",
                {"live": {"legado.example.com": {"upstream": "http://127.0.0.1:19445"}}},
                ["porta-ocupada"],
            ),
            (
                "passou a depender do curinga",
                {"live": {host: {"dns": "curinga"}}, "registry": {"routes": {"kvm": {"dns": "curinga"}}}},
                ["dns-divergente"],
            ),
        ):
            with self.subTest(why):
                self.assert_judged(judge("reverter", patched(published(), change)), expected)


class Compare(Vocabulary):
    def test_exige_uma_rota_ativa_mas_ainda_permite_desfazer_a_inativa(self):
        before, host = load("inventario"), "kvm.example.com"
        for change in (
            {"live": {host: {"stale": True}}},
            {"live": {host: {"live": False}}, "router": {"routes": before["router"]["routes"]}},
        ):
            after = patched(published(), change)
            self.assert_judged(judge("publicada", after, before), ["rota-inativa"])
            self.assert_judged(judge("reverter", after), [])
            self.assert_judged(judge("revertida", before, after), [])

    def test_as_opcoes_da_rota_registrada_tambem_contam(self):
        for change, reason in (
            ({"gate": True}, "senha-no-endereco"),
            ({"persist": True}, "persistencia-inesperada"),
            ({"login_exempt": True}, "login-dispensado"),
        ):
            after = patched(published(), {"registry": {"routes": {"kvm": change}}})
            self.assert_judged(judge("publicada", after, load("inventario")), [reason])
            self.assert_judged(judge("reverter", after), [reason])

    def test_uma_unica_mudanca(self):
        before, after = load("inventario"), published()
        self.assert_judged(judge("publicada", after, before), [])
        self.assert_judged(judge("revertida", before, after), [])
        self.assert_judged(judge("publicada", before, before), ["rota-ausente"])
        self.assert_judged(judge("revertida", after, after), ["nome-ocupado", "porta-ocupada", "mudanca-inesperada"])

    def test_qualquer_outra_diferenca_e_apontada(self):
        before, after = load("inventario"), published()
        for why, change in (
            ("credencial de outra rota trocada", {"registry": {"routes": {"painel": {"url": "https://x/?key=z"}}}}),
            ("outra rota perdeu a senha", {"live": {"painel.example.com": {"gate": False}}}),
            ("rota de outra máquina sumiu", {"registry": {"routes": {"remoto": None}}}),
            (
                "outra rota apareceu",
                {"registry": {"routes": {"novo": {"host": "novo.example.com", "upstream": "http://127.0.0.1:1", "machine": "servidor-b"}}}},
            ),
        ):
            with self.subTest(why):
                self.assert_judged(judge("publicada", patched(after, change), before), ["mudanca-inesperada"])


class CommandLine(Vocabulary):
    # Roda o programa de verdade e o derruba se ele tentar rede, outro programa ou gravação.
    GUARD = """
import os, runpy, sys
WRITING = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_APPEND | os.O_TRUNC
FORBIDDEN = ("socket", "subprocess", "ctypes", "shutil", "tempfile", "winreg", "http", "urllib")
def watch(event, args):
    writes = event == "open" and isinstance(args[2], int) and args[2] & WRITING
    changes = event in ("os.system", "os.exec", "os.fork", "os.spawn", "os.posix_spawn", "os.remove",
                        "os.rename", "os.mkdir", "os.truncate", "os.link", "os.symlink")
    if writes or changes or event.split(".")[0] in FORBIDDEN:
        os.write(2, ("proibido: " + event).encode())
        os._exit(9)
sys.addaudithook(watch)
sys.argv = sys.argv[1:]
try:
    runpy.run_path(sys.argv[0], run_name="__main__")
finally:
    if "socket" in sys.modules:
        os.write(2, b"proibido: importou socket")
        os._exit(9)
"""

    def run_cli(self, *args, stdin=b"", guard=None):
        # -I ignora a pasta atual e as variáveis do Python; -B não grava código compilado.
        head = [sys.executable, "-I", "-B", "-c", guard or self.GUARD]
        done = subprocess.run(
            [*head, str(HERE / "verificar.py"), *args], input=stdin, capture_output=True, timeout=60
        )
        return done.returncode, done.stdout.decode("utf-8"), done.stderr.decode("utf-8", "replace")

    def files(self):
        return "--politica", str(FIXTURES / "politica.json"), "--proposta", str(FIXTURES / "proposta.json")

    def test_nao_abre_soquete_nao_grava_e_nao_repete_a_entrada(self):
        code, out, err = self.run_cli("publicar", *self.files(), stdin=dump(load("inventario")))
        self.assertEqual((code, err), (0, ""), out)
        self.assert_only_fixed_text(out)
        self.assertNotIn(SECRET, out + err)

        code, out, err = self.run_cli("reverter", *self.files(), stdin=dump(load("inventario")))
        self.assertEqual((code, err), (1, ""))
        self.assertIn("rota-ausente", out)
        self.assert_only_fixed_text(out)

    def test_a_vigia_do_teste_funciona(self):
        for attempt in (
            "import socket; socket.socket()",
            "open(sys.argv[0] + '.novo', 'w')",
            "import subprocess; subprocess.run(['x'])",
        ):
            with self.subTest(attempt):
                guard = self.GUARD.split("sys.argv = ")[0] + attempt
                code, _, err = self.run_cli("publicar", guard=guard)
                self.assertEqual(code, 9)
                self.assertIn("proibido", err)
        self.assertFalse((HERE / "verificar.py.novo").exists())

    def test_uso_incorreto(self):
        inventory = str(FIXTURES / "inventario.json")
        for args in (
            [],
            ["apagar", *self.files()],
            ["publicar", *self.files(), "--antes", inventory],
            ["publicada", *self.files()],
            ["publicar", *self.files(), "--inventario", str(HERE / "nao-existe.json")],
        ):
            with self.subTest(args[:1]):
                self.assertEqual(self.run_cli(*args, stdin=b"{}")[0], 2)
        code, out, _ = self.run_cli("publicada", *self.files(), "--antes", inventory, "--inventario", inventory)
        self.assertEqual(code, 1)
        self.assertIn("rota-ausente", out)

    def test_importa_so_o_necessario(self):
        tree = ast.parse((HERE / "verificar.py").read_text(encoding="utf-8"))
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                found |= {alias.name for alias in node.names}
            if isinstance(node, ast.ImportFrom):
                found.add(node.module)
        self.assertEqual(found, {"__future__", "argparse", "json", "re", "sys", "unicodedata", "urllib.parse"})


if __name__ == "__main__":
    unittest.main()
