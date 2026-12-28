"""Borda HTTPS de laboratório, só no cabo virtual privado do ensaio de instalação."""

from contextlib import contextmanager
import http.client
import http.server
import json
import os
from pathlib import Path
import re
import secrets
import socket
import ssl
import subprocess
import sys
import threading
import time

HOST = "192.0.2.2"
LOCAL = ("127.0.0.1", 19445)
SIGNAL = str(Path("target/debug/kluser-kvm-signal").resolve())
RELAY = str(Path("target/debug/examples/relay-deb").resolve())
QUIET = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def certificate():
    """Raiz descartável. Só as duas janelas dessa execução vão confiar nela."""
    def openssl(*args):
        subprocess.run(["openssl", *args], check=True, timeout=10, **QUIET)

    common = ["-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-noenc"]
    openssl("req", *common, "-x509", "-days", "1", "-subj", "/CN=Ensaio", "-keyout", "ca.key",
            "-out", "ca.pem", "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    openssl("req", *common, "-subj", "/CN=kvm.example.com", "-keyout", "tls.key", "-out", "pedido")
    Path("ext").write_text(f"subjectAltName=IP:{HOST}\nextendedKeyUsage=serverAuth\n"
                           "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n")
    openssl("x509", "-req", "-in", "pedido", "-days", "1", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-extfile", "ext", "-out", "tls.pem")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("tls.pem", "tls.key")
    Path("ca.key").unlink()
    Path("tls.key").unlink()
    return context


class Edge(http.server.ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        # O encerramento pode interromper um pedido de longa espera.
        # Não use o relatório padrão com o endereço e o conteúdo da exceção.
        if not isinstance(sys.exception(), (ConnectionError, ssl.SSLEOFError)):
            self.failed.set()


class Requests(http.server.BaseHTTPRequestHandler):
    # Nunca escrever a URL, dados de entrada ou credenciais no log do ensaio.
    def log_message(self, *args):
        pass

    def answer(self, status, headers=(), body=b""):
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def forward(self):
        length = int(self.headers.get("Content-Length", 0))
        if not 0 <= length <= 1_048_576:
            return self.answer(413)
        body = self.rfile.read(length)
        with self.server.lock:
            if self.command == "POST" and self.path == "/entrar":
                if body not in self.server.codes:
                    return self.answer(401)
                self.server.codes.remove(body)
                access = "porta=" + secrets.token_hex(16)
                self.server.allowed.add(access)
                return self.answer(303, [("Location", "/"), ("Set-Cookie", access + "; Secure; HttpOnly; Path=/")])
            allowed = self.headers.get("Cookie") in self.server.allowed
        if not allowed:
            return self.answer(401)
        # A porta local do sinalizador é o único destino, inclusive nos pedidos de longa espera.
        fields = ("Content-Type", "Accept", "Authorization")
        headers = {field: self.headers[field] for field in fields if field in self.headers}
        conn = http.client.HTTPConnection(*LOCAL, timeout=45)
        try:
            conn.request(self.command, self.path, body, headers)
            reply = conn.getresponse()
            self.answer(reply.status, [("Content-Type", reply.getheader("Content-Type", ""))], reply.read())
        finally:
            conn.close()

    do_GET = do_PUT = do_POST = forward


@contextmanager
def signal_server(command, origin):
    if os.getenv("KKVM_TESTE_ONLINE") != "relay":
        process = subprocess.Popen([*command, "servir", "--origem", origin, "--stun", "nenhum"],
                                   stdin=subprocess.DEVNULL, **QUIET)
        try:
            yield process
        finally:
            process.terminate()
            process.wait(timeout=5)
        return

    # O mesmo serviço recebe de um provedor de teste duas contas do coturn
    # desta execução. Fora deste diretório não há arquivos nem credenciais.
    subprocess.run([*command, "relay", "ligar"], check=True, timeout=10, **QUIET)
    config = Path("turn.conf").resolve()
    config.write_text("".join(f"user={secrets.token_hex(8)}:{secrets.token_hex(22)}\n" for _ in range(2)))
    turn = subprocess.Popen([
        "turnserver", "-c", config, "--listening-ip", HOST, "--relay-ip", HOST,
        "--lt-cred-mech", "--realm", "ensaio", "--user-quota", "1", "--no-cli",
        "--no-dtls", "--no-tls", "--no-tcp", "--no-tcp-relay", "--relay-threads", "1",
        "--log-file", "stdout", "--userdb", str(Path("turn.db").resolve()),
        "--pidfile", str(Path("turn.pid").resolve()),
    ], stdin=subprocess.DEVNULL, **QUIET)
    try:
        with subprocess.Popen([RELAY, origin], stdin=subprocess.PIPE, **QUIET) as process:
            try:
                yield process
            finally:
                process.stdin.close()
                if process.wait(timeout=8) or turn.poll() is not None:
                    raise RuntimeError("Falhou o coturn ou a emissão das duas credenciais")
    finally:
        turn.terminate()
        turn.wait(timeout=5)
        config.unlink()


def main():
    home = Path.home()
    if os.geteuid() == 0 or os.getenv("KKVM_VM_DESCARTAVEL") != "1" or not (home / "privado").is_file():
        raise SystemExit(2)
    os.umask(0o077)
    os.chdir(home)
    tls = certificate()
    print("pronta", flush=True)
    line = sys.stdin.readline()
    if not line:
        return
    keys = json.loads(line)
    if len(keys) != 2 or len(set(keys)) != 2 or not all(re.fullmatch("[0-9a-f]{64}", k) for k in keys):
        raise RuntimeError("Esperava duas chaves públicas diferentes")
    command = [SIGNAL, "--pasta", str(home / "registro")]
    for key, name in zip(keys, ("Mesa", "Sala")):
        try:
            subprocess.run([*command, "registrar", key, "--nome", name], check=True, timeout=10, **QUIET)
        except subprocess.SubprocessError:
            raise RuntimeError("Cadastro recusado ou sem resposta") from None
    subprocess.run([*command, "permitir", "Mesa", "Sala"], check=True, timeout=10, **QUIET)
    with Edge((HOST, 0), Requests) as server:
        origin = f"https://{HOST}:{server.server_port}"
        with signal_server(command, origin) as process:
            # Espere a escuta do sinalizador antes de entregar os códigos.
            until = time.monotonic() + 8
            while True:
                if process.poll() is not None or time.monotonic() >= until:
                    raise RuntimeError("O sinalizador local não abriu")
                try:
                    with socket.create_connection(LOCAL, timeout=1):
                        break
                except ConnectionRefusedError:
                    time.sleep(0.05)
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            server.lock = threading.Lock()
            server.failed = threading.Event()
            server.allowed = set()
            # Dublê do formulário da borda, com dois códigos distintos de uso único.
            codes = [str(n) for n in secrets.SystemRandom().sample(range(100000, 1000000), 2)]
            server.codes = {f"codigo={code}".encode() for code in codes}
            threading.Thread(target=server.serve_forever, daemon=True).start()
            print(json.dumps([origin, *codes]), flush=True)
            sys.stdin.read()
            server.shutdown()
            if server.failed.is_set() or process.poll() is not None or server.codes or len(server.allowed) != 2:
                raise RuntimeError("O sinalizador ou a entrada de uma das pontas falhou")


if __name__ == "__main__":
    main()
