"""Executa o sinalizador em loopback. As rotas existem apenas na memória deste teste."""

from http.client import HTTPConnection
import json
import os
from queue import Queue
import re
import subprocess
import tempfile
from threading import Thread
import unittest

from test_verificar import judge, load, patched, published


@unittest.skipUnless(os.getenv("KKVM_PILOTO"), "cargo test -p kkvm-signal --test preflight")
class Pilot(unittest.TestCase):
    def test_retirar_a_rota_antes_de_parar_o_servico(self):
        with tempfile.TemporaryDirectory() as home:
            env = os.environ.copy()
            for key in ("KLUSER_KVM_TURN_ID", "KLUSER_KVM_TURN_CHAVE"):
                env.pop(key, None)
            command = [
                env["KKVM_PILOTO"], "--pasta", home, "servir", "--porta", "0",
                "--origem", "https://kvm.example.com", "--stun", "nenhum",
            ]
            with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as child:
                try:
                    lines = Queue()
                    Thread(target=lambda: lines.put(child.stdout.readline()), daemon=True).start()
                    line = lines.get(timeout=10)
                    match = re.fullmatch(rb"porta=(\d+)", line.strip())
                    self.assertIsNotNone(match, "o serviço precisa estar em loopback")
                    self.exercise(int(match.group(1)))
                finally:
                    if child.poll() is None:
                        child.terminate()
                        try:
                            child.wait(timeout=5)
                        except subprocess.TimeoutExpired:
                            child.kill()
                            child.wait(timeout=5)
                self.assertIsNotNone(child.returncode)

    def exercise(self, port):
        host = "kvm.example.com"
        upstream = f"http://127.0.0.1:{port}"
        before = load("inventario")
        after = patched(published(), {
            "live": {host: {"upstream": upstream}},
            "registry": {"routes": {"kvm": {"upstream": upstream}}},
        })

        def check(action, current, previous=None):
            codes, _ = judge(action, current, previous, {"port": port}, {"upstream": upstream})
            self.assertEqual(codes, [], action)

        def gate(inventory, admitted):
            # Representa a decisão da borda. Nenhum nome de domínio é resolvido.
            if host not in inventory["router"]["routes"]:
                return 404
            if not admitted:
                return 403
            client = HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                client.request("POST", "/v1/challenge")
                response = client.getresponse()
                self.assertEqual(response.getheader("Cache-Control"), "no-store")
                self.assertEqual(response.getheader("Content-Type"), "application/vnd.kluser-kvm.signal.v1+json")
                self.assertTrue(json.loads(response.read(8192)).get("challenge"))
                return response.status
            finally:
                client.close()

        check("publicar", before)
        self.assertEqual(gate(before, True), 404)
        check("publicada", after, before)
        self.assertEqual(gate(after, False), 403)
        self.assertEqual(gate(after, True), 200)
        check("reverter", after)
        restored = patched(after, {
            "registry": {"routes": {"kvm": None}},
            "live": {host: None},
            "router": {"routes": [other for other in after["router"]["routes"] if other != host]},
        })
        check("revertida", restored, after)
        self.assertTrue(restored == before, "as outras rotas devem permanecer intactas")
        self.assertEqual(gate(restored, True), 404)
