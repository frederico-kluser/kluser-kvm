#!/usr/bin/env python3
"""Confere, sem rede, se publicar ou retirar uma única rota do domínio é seguro.

Lê três documentos JSON: a política de quem opera o domínio, a rota proposta e o inventário impresso
pelo gerenciador de rotas. Aprova só quando tudo bate. Na dúvida, recusa.

    gerenciador list --json | python3 -I ops/preflight/verificar.py publicar \\
        --politica politica.json --proposta proposta.json

O inventário costuma trazer senhas dentro de URLs, e pode vir incompleto mesmo quando o comando do
gerenciador termina bem. Por isso:

- nada é gravado, nenhum soquete é aberto e nenhum programa é chamado;
- a resposta usa só os textos fixos de `REASONS` e contagens, nunca algo que veio da entrada;
- resposta vazia, parcial ou contraditória é recusa.

Saída: 0 aprovado, 1 recusado, 2 uso incorreto. Só biblioteca padrão, a partir do Python 3.9.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import unicodedata
from urllib.parse import urlsplit

MAX_INPUT = 1024 * 1024

# Além dos marcadores da política. Uma rota com um destes na nota nunca é tocada.
EMERGENCY_MARKERS = ("emergencia", "emergency", "kill-switch", "kill switch", "killswitch", "panico")

REASONS = {
    "politica-malformada": "a política não tem exatamente os campos esperados.",
    "proposta-malformada": "a proposta não tem exatamente os campos esperados.",
    "nome-inesperado": "o nome proposto não é o autorizado pela política.",
    "nome-invalido": "o nome precisa ser um só rótulo abaixo da zona, em minúsculas.",
    "nome-reservado": "o nome é reservado: raiz da zona, www ou outro protegido.",
    "nome-ocupado": "já existe uma rota com este nome.",
    "alias": "a rota não pode ter nomes adicionais.",
    "curinga": "a rota precisa de registro próprio, sem criar nem depender de curinga.",
    "destino-invalido": "o destino precisa ser http://127.0.0.1:<porta>, sem caminho nem credencial.",
    "porta-inesperada": "a porta do destino não é a autorizada pela política.",
    "porta-reservada": "a porta do destino é reservada para outro serviço.",
    "porta-ocupada": "outra rota já usa a porta do destino.",
    "destino-de-emergencia": "o nome ou a porta pertence a uma rota de emergência.",
    "login-dispensado": "a porta de entrada do domínio precisa continuar valendo para a rota.",
    "senha-no-endereco": "a rota não pode depender de senha dentro do endereço.",
    "maquina-inesperada": "a máquina responsável não é a autorizada pela política.",
    "gerenciador-inesperado": "o gerenciador não é o autorizado pela política.",
    "persistencia-inesperada": "a persistência pedida não é a autorizada pela política.",
    "nota-inesperada": "a nota que marca a rota como desta implantação não confere.",
    "inventario-ilegivel": "o inventário não é um JSON válido e sem repetição.",
    "inventario-vazio": "o inventário não traz rota viva: pode ser uma consulta que falhou.",
    "inventario-parcial": "faltam partes ou campos no inventário.",
    "inventario-contraditorio": "as partes do inventário não concordam entre si.",
    "roteador-parado": "o roteador não está pronto, então a lista de rotas não é confiável.",
    "zona-divergente": "o inventário é de outra zona.",
    "dns-divergente": "o registro de nomes não é o que o inventário diz.",
    "rota-ausente": "a rota desta implantação não está no inventário.",
    "rota-inativa": "o roteador não confirma uma rota ativa e atual.",
    "rota-de-outro-dono": "a rota com este nome não é a que esta implantação criou.",
    "mudanca-inesperada": "algo além desta única rota mudou.",
    "erro-interno": "a conferência não terminou.",
}

VERDICTS = {
    "publicar": "publicar a rota",
    "reverter": "retirar a rota",
    "publicada": "considerar a rota publicada",
    "revertida": "considerar a rota retirada",
}


class Refused(Exception):
    """Recusa que impede continuar a conferência."""

    def __init__(self, code):
        super().__init__(code)
        self.code = code


# Leitura -----------------------------------------------------------------------------------------


def parse(raw, code):
    """JSON sem chave repetida nem número especial. A exceção não repete o conteúdo."""

    def unique(pairs):
        found = dict(pairs)
        if len(found) != len(pairs):
            raise ValueError
        return found

    def refuse(_):
        raise ValueError

    if len(raw) > MAX_INPUT:
        raise Refused(code)
    try:
        return json.loads(raw.decode("utf-8"), object_pairs_hook=unique, parse_constant=refuse)
    except (ValueError, RecursionError):
        raise Refused(code) from None


def fits(value, kind):
    if isinstance(kind, dict):
        return isinstance(value, dict) and set(value) == set(kind) and all(
            fits(value[name], inner) for name, inner in kind.items()
        )
    if isinstance(kind, list):
        return isinstance(value, list) and all(fits(item, kind[0]) for item in value)
    # `True` também é `int` em Python, e aqui não serve de número.
    return isinstance(value, kind) and (kind is not int or not isinstance(value, bool))


POLICY = {
    "zone": str,
    "host": str,
    "port": int,
    "machine": str,
    "manager": str,
    "note": str,
    "persist": bool,
    "reserved_hosts": [str],
    "reserved_ports": [int],
    "known_unregistered": [str],
    "emergency": {"hosts": [str], "ports": [int], "note_markers": [str]},
}

PROPOSAL = {
    "host": str,
    "aliases": [str],
    "upstream": str,
    "dns": str,
    "wildcard": bool,
    "login_exempt": bool,
    "link_password": bool,
    "persist": bool,
    "machine": str,
    "manager": str,
    "note": str,
}


def read_policy(raw):
    policy = parse(raw, "politica-malformada")
    if not fits(policy, POLICY) or not all(policy[k].strip() for k in ("note", "machine", "manager")):
        raise Refused("politica-malformada")
    zone = re.fullmatch(r"[a-z0-9-]+(\.[a-z0-9-]+)+", policy["zone"])
    if zone is None or not 1024 <= policy["port"] <= 65535:
        raise Refused("politica-malformada")
    return policy


def read_proposal(raw):
    proposal = parse(raw, "proposta-malformada")
    if not fits(proposal, PROPOSAL):
        raise Refused("proposta-malformada")
    return proposal


def name(host):
    """Forma única de um nome, para que maiúscula ou ponto final não escondam um conflito."""
    return host.strip().lower().rstrip(".")


def plain(text):
    """Texto sem acento nem maiúscula, para comparar notas escritas à mão."""
    letters = unicodedata.normalize("NFKD", text)
    return "".join(c for c in letters if not unicodedata.combining(c)).casefold()


def is_critical(note, policy):
    """A nota marca uma rota de emergência?"""
    markers = (*EMERGENCY_MARKERS, *policy["emergency"]["note_markers"])
    return any(plain(marker) in plain(note) for marker in markers if marker.strip())


def port_of(upstream):
    """Porta de um destino do inventário. Sem porta legível, o inventário não serve."""
    try:
        parts = urlsplit(upstream)
        port = parts.port or {"http": 80, "https": 443}.get(parts.scheme)
    except ValueError:
        port = None
    if not port or not parts.hostname:
        raise Refused("inventario-parcial")
    return port


class Inventory:
    """Inventário conferido. Só existe se as três partes estão completas e concordam."""

    def __init__(self, raw, policy):
        doc = parse(raw, "inventario-ilegivel")
        if not isinstance(doc, dict):
            raise Refused("inventario-parcial")
        registry, live, router = doc.get("registry"), doc.get("live"), doc.get("router")
        if not (isinstance(registry, dict) and isinstance(live, list) and isinstance(router, dict)):
            raise Refused("inventario-parcial")
        if registry.get("domain") != policy["zone"]:
            raise Refused("zona-divergente")
        if not live:
            raise Refused("inventario-vazio")
        self.live = self._live(live, policy)
        self.registry = self._registry(registry.get("routes"))
        self._router(router)
        self._agree(policy)

        marked = {h for h, row in self.registry.items() if is_critical(row.get("note") or "", policy)}
        hosts = {name(h) for h in policy["emergency"]["hosts"]} | marked
        ports = set(policy["emergency"]["ports"])
        rows = {**self.registry, **self.live}
        self.emergency = {h for h, row in rows.items() if h in hosts or port_of(row["upstream"]) in ports}
        self.emergency_ports = ports | {port_of(rows[h]["upstream"]) for h in self.emergency}
        self.emergency_hosts = hosts | self.emergency

    @staticmethod
    def _live(rows, policy):
        kinds = {"host": str, "upstream": str, "dns": str, "live": bool, "gate": bool, "persist": bool}
        found = {}
        for row in rows:
            if not isinstance(row, dict) or not all(fits(row.get(k), t) for k, t in kinds.items()):
                raise Refused("inventario-parcial")
            if not isinstance(row.get("alias_of"), (str, type(None))) or not name(row["host"]):
                raise Refused("inventario-parcial")
            if row.get("zone", policy["zone"]) != policy["zone"]:
                raise Refused("zona-divergente")
            if name(row["host"]) in found:
                raise Refused("inventario-contraditorio")
            port_of(row["upstream"])
            found[name(row["host"])] = row
        return found

    @staticmethod
    def _registry(rows):
        if not isinstance(rows, dict):
            raise Refused("inventario-parcial")
        found = {}
        for row in rows.values():
            if not isinstance(row, dict) or not all(fits(row.get(k), str) for k in ("host", "upstream")):
                raise Refused("inventario-parcial")
            if not all(isinstance(row.get(k), (str, type(None))) for k in ("note", "machine", "dns")):
                raise Refused("inventario-parcial")
            if name(row["host"]) in found:
                raise Refused("inventario-contraditorio")
            port_of(row["upstream"])
            found[name(row["host"])] = row
        return found

    def _router(self, router):
        pid, connections, routes = router.get("pid"), router.get("connections"), router.get("routes")
        if not fits(routes, [str]) or not fits(connections, int):
            raise Refused("inventario-parcial")
        if not fits(pid, int) or pid < 1 or router.get("ready") is not True or connections < 1:
            raise Refused("roteador-parado")
        # O gerenciador devolve sucesso mesmo quando a consulta de rotas falha pela metade. O roteador
        # diz por conta própria o que está servindo, e as duas listas precisam ser a mesma.
        hosts = {name(h) for h in routes}
        if len(hosts) != len(routes):
            raise Refused("inventario-contraditorio")
        if hosts != {h for h, row in self.live.items() if row["live"]}:
            raise Refused("inventario-parcial")

    def _agree(self, policy):
        known = {name(h) for h in policy["known_unregistered"]}
        for host, row in self.live.items():
            entry = self.registry.get(host)
            if entry is None:
                if host not in known and name(row.get("alias_of") or "") not in self.registry:
                    raise Refused("inventario-contraditorio")
                continue
            if port_of(entry["upstream"]) != port_of(row["upstream"]):
                raise Refused("inventario-contraditorio")
            if entry.get("dns") and entry["dns"] != row["dns"]:
                raise Refused("dns-divergente")
        for host, entry in self.registry.items():
            here = entry.get("machine") in (None, "", policy["machine"])
            if here and host not in self.live:
                raise Refused("inventario-contraditorio")

    def names(self):
        aliases = {name(row["alias_of"]) for row in self.live.values() if row.get("alias_of")}
        return set(self.live) | set(self.registry) | aliases

    def ports(self, skip=None):
        rows = [*self.live.items(), *self.registry.items()]
        return {port_of(row["upstream"]) for host, row in rows if host != skip}

    def counts(self):
        return len(self.live), len(self.registry), len(self.emergency)


# Regras ------------------------------------------------------------------------------------------


def check_proposal(policy, proposal):
    """Tudo o que se decide sem olhar o inventário."""
    codes = []
    zone, host = policy["zone"], proposal["host"]
    label = host[: -len(zone) - 1] if host.endswith("." + zone) else ""
    if host != policy["host"]:
        codes.append("nome-inesperado")
    if "*" in host or proposal["wildcard"] or proposal["dns"] != "cname":
        codes.append("curinga")
    if not re.fullmatch(r"(?!-)[a-z0-9-]{1,63}(?<!-)", label):
        codes.append("nome-invalido")
    if name(host) in {zone, "www." + zone, *(name(h) for h in policy["reserved_hosts"])}:
        codes.append("nome-reservado")
    if proposal["aliases"]:
        codes.append("alias")

    target = re.fullmatch(r"http://127\.0\.0\.1:([1-9][0-9]{0,4})", proposal["upstream"])
    if target is None:
        codes.append("destino-invalido")
    else:
        port = int(target[1])
        if port != policy["port"]:
            codes.append("porta-inesperada")
        if port in policy["reserved_ports"]:
            codes.append("porta-reservada")

    if proposal["login_exempt"]:
        codes.append("login-dispensado")
    if proposal["link_password"]:
        codes.append("senha-no-endereco")
    for field, code in (
        ("machine", "maquina-inesperada"),
        ("manager", "gerenciador-inesperado"),
        ("persist", "persistencia-inesperada"),
        ("note", "nota-inesperada"),
    ):
        if proposal[field] != policy[field]:
            codes.append(code)
    if is_critical(proposal["note"], policy):
        codes.append("destino-de-emergencia")
    return codes


def check_free(policy, proposal, inventory):
    """Nome e porta livres, longe de qualquer rota de emergência."""
    codes = []
    host = name(proposal["host"])
    if host in inventory.names():
        codes.append("nome-ocupado")
    if policy["port"] in inventory.ports():
        codes.append("porta-ocupada")
    if host in inventory.emergency_hosts or policy["port"] in inventory.emergency_ports:
        codes.append("destino-de-emergencia")
    return codes


def check_ours(policy, proposal, inventory, require_live=False):
    """A rota existe e é exatamente a que esta implantação criou."""
    host = name(proposal["host"])
    row, entry = inventory.live.get(host), inventory.registry.get(host)
    if row is None or entry is None:
        return ["rota-ausente"]
    codes = []
    if host in inventory.emergency_hosts or policy["port"] in inventory.emergency_ports:
        codes.append("destino-de-emergencia")
    ours = (
        row["upstream"] == entry["upstream"] == proposal["upstream"]
        and entry.get("machine") == policy["machine"]
        and entry.get("note") == policy["note"]
        and not row.get("alias_of")
    )
    if not ours:
        codes.append("rota-de-outro-dono")
    if row["dns"] != "cname":
        codes.append("dns-divergente")
    # A rota pode ter caído e ainda ser nossa. A queda impede a aprovação da publicação,
    # mas preservar a possibilidade de retirar essa única rota é parte da recuperação.
    if require_live and (not row["live"] or row.get("stale", False) is not False):
        codes.append("rota-inativa")
    if any(r.get("login_exempt", False) is not False for r in (row, entry)):
        codes.append("login-dispensado")
    if row["gate"] or entry.get("gate", False) is not False:
        codes.append("senha-no-endereco")
    if row["persist"] != policy["persist"] or entry.get("persist", row["persist"]) is not policy["persist"]:
        codes.append("persistencia-inesperada")
    if any(name(other.get("alias_of") or "") == host for other in inventory.live.values()):
        codes.append("alias")
    if policy["port"] in inventory.ports(skip=host):
        codes.append("porta-ocupada")
    return codes


def check_only_change(proposal, without, having):
    """Fora desta rota, os dois inventários são iguais, inclusive no que não é mostrado."""
    host = name(proposal["host"])
    same = all(
        before == {h: row for h, row in after.items() if h != host}
        for before, after in ((without.live, having.live), (without.registry, having.registry))
    )
    return [] if same else ["mudanca-inesperada"]


def judge(action, policy_raw, proposal_raw, inventory_raw, previous_raw=None):
    """Devolve os motivos de recusa, sem repetição, e as contagens do inventário."""
    codes, counts = [], None
    try:
        policy = read_policy(policy_raw)
        proposal = read_proposal(proposal_raw)
        codes += check_proposal(policy, proposal)
        inventory = Inventory(inventory_raw, policy)
        counts = inventory.counts()
        if action in ("publicar", "revertida"):
            codes += check_free(policy, proposal, inventory)
        else:
            codes += check_ours(policy, proposal, inventory, require_live=action == "publicada")
        if previous_raw is not None:
            previous = Inventory(previous_raw, policy)
            pair = (previous, inventory) if action == "publicada" else (inventory, previous)
            opposite = check_free if action == "publicada" else check_ours
            codes += opposite(policy, proposal, previous)
            codes += check_only_change(proposal, *pair)
    except Refused as refusal:
        codes.append(refusal.code)
    except Exception:  # Uma falha daqui não pode aprovar nada nem despejar a entrada na tela.
        codes.append("erro-interno")
    return list(dict.fromkeys(codes)), counts


def render(action, codes, counts):
    lines = [f"{'RECUSADO' if codes else 'APROVADO'}: {VERDICTS[action]}"]
    lines += [f"- {code}: {REASONS[code]}" for code in codes]
    if counts:
        lines.append("rotas vivas: {} · registradas: {} · de emergência: {}".format(*counts))
    return "\n".join(lines)


# Linha de comando --------------------------------------------------------------------------------


def read(path):
    if path == "-":
        return sys.stdin.buffer.read(MAX_INPUT + 1)
    with open(path, "rb") as file:
        return file.read(MAX_INPUT + 1)


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="verificar.py", description="Confere, sem rede, a publicação de uma única rota."
    )
    parser.add_argument(
        "acao",
        choices=sorted(VERDICTS),
        help="publicar ou reverter, antes de agir; publicada ou revertida, para conferir depois",
    )
    parser.add_argument("--politica", required=True, help="arquivo JSON com o que é permitido")
    parser.add_argument("--proposta", required=True, help="arquivo JSON com a rota")
    parser.add_argument("--inventario", default="-", help="inventário atual; padrão: entrada padrão")
    parser.add_argument("--antes", help="inventário anterior, exigido em publicada e revertida")
    args = parser.parse_args(argv)
    if (args.antes is None) == (args.acao in ("publicada", "revertida")):
        parser.error("--antes vale só, e sempre, para publicada e revertida")
    try:
        inputs = [read(p) for p in (args.politica, args.proposta, args.inventario)]
        previous = read(args.antes) if args.antes else None
    except OSError:
        parser.error("não foi possível ler um dos arquivos")
    codes, counts = judge(args.acao, *inputs, previous)
    sys.stdout.reconfigure(encoding="utf-8")
    print(render(args.acao, codes, counts))
    return 1 if codes else 0


if __name__ == "__main__":
    sys.exit(main())
