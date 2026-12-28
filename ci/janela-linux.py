"""Diálogo entre duas instalações em dois servidores X e redes virtuais distintas."""

from contextlib import ExitStack, contextmanager
import json
import os
import queue
import re
import select
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

SCRIPT = Path(__file__).resolve()
APP = "/usr/bin/kluser-kvm"
PROBE = "target/debug/kkvm-lab-window"


def walk(item):
    yield item
    for child in item:
        if child:
            yield from walk(child)


class Window:
    def __init__(self):
        import pyatspi
        from Xlib import display

        self.portal = None
        if os.environ.get("KKVM_TESTE_PORTAL"):
            self.portal = subprocess.Popen(
                ["bash", "ci/seletor-linux.sh"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL
            )
            self.wait_marker("seletor-pronto")
        subprocess.run(
            ["gnome-keyring-daemon", "--unlock", "--components=secrets"],
            input=os.urandom(24).hex().encode(),
            stdout=subprocess.DEVNULL,
            check=True,
        )
        subprocess.run(
            [
                "gdbus",
                "call",
                "--session",
                "--dest",
                "org.a11y.Bus",
                "--object-path",
                "/org/a11y/bus",
                "--method",
                "org.freedesktop.DBus.Properties.Set",
                "org.a11y.Status",
                "IsEnabled",
                "<true>",
            ],
            stdout=subprocess.DEVNULL,
            check=True,
        )
        self.x = display.Display()
        self.bus = pyatspi.Registry.getDesktop(0)
        self.program = subprocess.Popen(
            [APP, "--dados", str(Path.home() / "dados")],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.probe = None

    def wait_marker(self, marker):
        for _ in range(300):
            if (Path.home() / marker).is_file():
                return
            if self.portal.poll() is not None:
                break
            time.sleep(0.04)
        raise RuntimeError("O seletor privado não respondeu")

    def entries(self):
        """O barramento é privado e cada consulta se limita ao processo lançado aqui."""
        for app in self.bus:
            if app.get_process_id() != self.program.pid:
                continue
            yield from walk(app)

    def find(self, label, role=None):
        import pyatspi

        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            self.check()
            for obj in self.entries():
                if not obj.name or label not in obj.name:
                    continue
                if role and (
                    obj.getRoleName() not in role or not obj.getState().contains(pyatspi.STATE_ENABLED)
                ):
                    continue
                return obj
            time.sleep(0.08)
        raise RuntimeError(f"Controle ausente na janela de ensaio {label}")

    def press(self, label):
        # A janela desativa os botões de consentimento por 600 ms após a troca de tela.
        time.sleep(0.65)
        target = self.find(label, ("button", "toggle button", "check box", "combo box", "list item"))
        action = target.queryAction()
        if not action.nActions or action.getName(0) != "click" or not action.doAction(0):
            raise RuntimeError(f"O botão {label} não aceitou a ação")
        time.sleep(0.12)
        return True

    def registration_key(self):
        from Xlib import X

        self.press("Copiar chave pública")
        clipboard, utf, result = map(self.x.intern_atom, ("CLIPBOARD", "UTF8_STRING", "CHAVE"))
        reader = self.x.screen().root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
        try:
            reader.convert_selection(clipboard, utf, result, X.CurrentTime)
            self.x.flush()
            end = time.monotonic() + 4
            while time.monotonic() < end:
                if not self.x.pending_events():
                    time.sleep(0.02)
                    continue
                event = self.x.next_event()
                if event.type == X.SelectionNotify and event.selection == clipboard:
                    data = reader.get_full_property(result, utf)
                    if data and re.fullmatch(rb"[0-9a-f]{64}", data.value):
                        return data.value.decode("ascii")
                    break
            raise RuntimeError("A cópia não retornou a chave pública")
        finally:
            reader.destroy()

    def fill(self, value):
        """Há só um campo em cada etapa. Digitação restrita ao Xvfb do painel."""
        from Xlib import X, XK
        from Xlib.ext import xtest

        self.focus(True)
        fields = [entry for entry in self.entries() if entry.getRoleName() in ("text", "password text", "entry")]
        if len(fields) != 1 or not fields[0].queryComponent().grabFocus():
            raise RuntimeError("Falha ao focar o campo de entrada")
        time.sleep(0.15)
        shift = self.x.keysym_to_keycode(XK.XK_Shift_L)
        for char in value:
            code, level = next((code, level) for code, level in self.x.keysym_to_keycodes(ord(char)) if level < 2)
            if level:
                xtest.fake_input(self.x, X.KeyPress, shift)
            xtest.fake_input(self.x, X.KeyPress, code)
            xtest.fake_input(self.x, X.KeyRelease, code)
            if level:
                xtest.fake_input(self.x, X.KeyRelease, shift)
        self.x.sync()
        return True

    def locate(self, app):
        from Xlib import X

        pid = self.x.intern_atom("_NET_WM_PID")
        for _ in range(100):
            for child in self.x.screen().root.query_tree().children:
                owner = child.get_full_property(pid, X.AnyPropertyType)
                if (
                    owner
                    and owner.value[0] == app.pid
                    and child.get_attributes().map_state == X.IsViewable
                    and child.get_geometry().width >= 320
                ):
                    return child
            time.sleep(0.05)
        raise RuntimeError("A janela esperada não apareceu")

    def focus(self, panel):
        from Xlib import X

        child = self.locate(self.program if panel else self.probe)
        if not panel:
            child.configure(x=400, y=250)
            self.x.screen().root.warp_pointer(720, 450)
        child.configure(stack_mode=X.Above)
        child.set_input_focus(X.RevertToParent, X.CurrentTime)
        self.x.sync()
        if self.x.get_input_focus().focus != child:
            raise RuntimeError("Não foi possível focar a janela")
        return True

    def open_probe(self):
        if self.probe is not None:
            return self.focus(False)
        self.probe = subprocess.Popen(
            [PROBE, "--segundos", "60", "--sem-moldura"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            text=True,
        )
        self.observed = queue.Queue()

        def read():
            for line in self.probe.stdout:
                if line.startswith(("tecla ", "botao ")):
                    self.observed.put(line)

        threading.Thread(target=read, daemon=True).start()
        return self.focus(False)

    def input(self, step):
        """Mesma sequência do teste de duas mesas, incluindo a saída com Shift pressionado."""
        from Xlib.protocol import rq

        # O adaptador ignora a entrada aplicada por outro programa. Use apenas
        # os dispositivos do Xvfb e o campo deviceid que python-xlib omite.
        class FromXvfb(rq.Request):
            _request = rq.Struct(
                rq.Card8("opcode"),
                rq.Opcode(2),
                rq.RequestLength(),
                rq.Card8("kind"),
                rq.Card8("detail"),
                rq.Pad(6),
                rq.Window("root"),
                rq.Pad(19),
                rq.Card8("device"),
            )

        self.x.xinput_query_version()
        devices = {d.name: d.deviceid for d in self.x.xinput_query_device(0).devices}
        first = self.x.query_extension("XInputExtension").first_event

        def emit(code, kind, device):
            FromXvfb(
                display=self.x.display,
                opcode=self.x.display.get_extension_major("XTEST"),
                root=self.x.screen().root,
                kind=first + kind,
                detail=code,
                device=devices["Xvfb " + device],
            )

        if not self.probe or self.probe.poll() is not None:
            raise RuntimeError("A janela de ensaio fechou")

        def key(code, down):
            emit(code, 1 if down else 2, "keyboard")

        def tap(code):
            key(code, True)
            key(code, False)

        def expect(*wanted):
            for item in wanted:
                if not self.observed.get(timeout=4).startswith(item):
                    raise RuntimeError("Ordem das transições incorreta")

        if step == "sair":
            tap(74)
        elif step == "enviar":
            key(50, True)
            tap(38)
            emit(3, 3, "mouse")
            emit(3, 4, "mouse")
        elif step == "conferir":
            expect(
                "tecla ShiftLeft desce 0",
                'tecla KeyA desce 0 "A"',
                "tecla KeyA sobe",
                "botao Right desce",
                "botao Right sobe",
            )
        elif step == "soltou":
            expect("tecla ShiftLeft sobe")
            # Bit correspondente ao código X11 50 (Shift esquerdo).
            if self.x.query_keymap()[50 // 8] & (1 << (50 % 8)):
                raise RuntimeError("O modificador ficou preso no destino")
        elif step == "soltar":
            key(50, False)
        elif step == "local":
            tap(56)
            self.x.sync()
            expect("tecla KeyB desce", "tecla KeyB sobe")
        else:
            raise ValueError("Passo desconhecido")
        self.x.sync()
        return True

    def close(self):
        from Xlib import X, protocol

        child = self.locate(self.program)
        if child.get_wm_name() != "Kluser KVM":
            raise RuntimeError("Janela inesperada ao fechar o painel")
        child.send_event(
            protocol.event.ClientMessage(
                window=child,
                client_type=self.x.intern_atom("WM_PROTOCOLS"),
                data=(32, [self.x.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0]),
            )
        )
        self.x.flush()
        if self.portal:
            (Path.home() / "concluir").touch()
            if self.portal.wait(timeout=8):
                raise RuntimeError("Falha no seletor privado")
            self.wait_marker("seletor-conferido")
        if self.program.wait(timeout=10):
            raise RuntimeError("Falha ao fechar a janela")
        return True

    def finish(self):
        for program in (self.probe, self.program, self.portal):
            if program and program.poll() is None:
                program.kill()
                program.wait(timeout=5)
        self.x.close()

    def handle(self, request):
        from gi.repository import GLib

        # O AT-SPI pode invalidar um elemento no meio da troca de tela.
        # Só refaça consultas, nunca o clique nem a entrada.
        for attempt in range(12):
            self.check()
            try:
                return self.action(request)
            except (GLib.GError, IndexError):
                if request[0] not in ("see", "shows", "screen", "number") or attempt == 11:
                    raise
                time.sleep(0.05)

    def action(self, request):
        if request[0] == "see":
            self.find(request[1])
            return True
        if request[0] == "registration":
            return self.registration_key()
        if request[0] == "fill":
            return self.fill(request[1])
        if request[0] == "press":
            return self.press(request[1])
        if request[0] == "private":
            if (Path.home() / "pedido").exists():
                raise RuntimeError("O seletor apareceu antes do aceite")
            return True
        if request[0] == "choose":
            self.wait_marker("pedido")
            (Path.home() / "autorizar").touch()
            return True
        if request[0] == "screen":
            return any((item.name or "").startswith("Tela de ") for item in self.entries())
        if request[0] == "number":
            self.find("Compare estes números")
            code = [obj.name for obj in self.entries() if re.fullmatch(r"[0-9]{5}", obj.name or "")]
            if len(code) != 12:
                raise RuntimeError("Número de confirmação incompleto")
            return code
        if request[0] == "shows":
            return any(obj.name == request[1] for obj in self.entries())
        if request[0] == "focus":
            return self.focus(request[1])
        if request[0] == "probe":
            return self.open_probe()
        if request[0] == "input":
            return self.input(request[1])
        if request[0] == "close":
            return self.close()
        raise ValueError("Solicitação desconhecida")

    def check(self):
        if self.program.poll() is not None:
            raise RuntimeError(f"O painel encerrou antes da hora, código {self.program.returncode}")


def worker():
    if (
        os.geteuid() == 0
        or not re.fullmatch(r":\d+", os.getenv("DISPLAY", ""))
        or os.environ["HOME"] != os.environ["XDG_RUNTIME_DIR"]
        or not (Path.home() / "privado").is_file()
        or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
    ):
        raise SystemExit(2)
    window = Window()
    try:
        for line in sys.stdin:
            command = json.loads(line)
            answer = window.handle(command)
            # Os números e as chaves públicas passam somente pelo pipe privado da bancada.
            print("@ui " + json.dumps(answer), flush=True)
            if command == ["close"]:
                return
    finally:
        window.finish()


class Side:
    def __init__(self, zone, index, authority=None):
        import pwd

        user = os.environ["SUDO_USER"]
        identity = pwd.getpwnam(user)
        self.home = tempfile.TemporaryDirectory()
        lab = Path(self.home.name)
        (lab / "privado").touch()
        os.chown(lab, identity.pw_uid, identity.pw_gid)
        # O privilégio para entrar na rede não se estende aos programas da bancada.
        enter = ["ip", "netns", "exec", f"{zone}-{index}"]
        if authority:
            # A internet ignora interfaces virtuais. Só neste espaço de montagem,
            # apresente o cabo de ensaio como Ethernet. Endereços, rotas e tráfego
            # continuam vindos do kernel, sem tocar no sysfs do hospedeiro.
            enter += [
                "unshare", "--mount", "--propagation", "private", "--",
                "sh", "-ec", """
                mount -t tmpfs -o nodev,nosuid,noexec,size=64k tmpfs /sys/class/net
                mkdir -p /sys/class/net/kkvm0/device
                echo 1 > /sys/class/net/kkvm0/type
                mount -o remount,ro,nodev,nosuid,noexec /sys/class/net
                exec "$@"
                """, "placa",
            ]
        enter += ["runuser", "-u", user, "--"]
        env = [
            "env",
            "-i",
            "PATH=/usr/bin:/bin",
            "LANG=C.UTF-8",
            "XDG_SESSION_TYPE=x11",
            "KKVM_VM_DESCARTAVEL=1",
            f"HOME={lab}",
            f"XDG_RUNTIME_DIR={lab}",
            "LP_NUM_THREADS=2",
            "GTK_A11Y=atspi",
        ]
        if authority:
            env.append(f"SSL_CERT_FILE={authority}")
        if index == 2:
            env.append(f"KKVM_TESTE_PORTAL={os.environ['KKVM_TESTE_PORTAL']}")
        screen = ["xvfb-run", "-a", "-n", str(210 + index), "-s", "-screen 0 1440x900x24 -nolisten tcp"]
        program = ["dbus-run-session", "--", sys.executable, "-IB", SCRIPT, "janela"]
        self.process = subprocess.Popen(
            enter + env + screen + program,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )

    def ask(self, *command):
        print(json.dumps(command), file=self.process.stdin, flush=True)
        if not select.select([self.process.stdout], [], [], 20)[0]:
            raise TimeoutError("O painel não respondeu")
        for line in self.process.stdout:
            if line.startswith("@ui "):
                answer = json.loads(line[4:])
                if command == ("close",) and self.process.wait(timeout=12):
                    raise RuntimeError("O processo que acompanhou a janela falhou")
                return answer
        step = command[0] if command[0] == "fill" else command
        raise RuntimeError(f"Falhou o passo de ensaio {step}")

    def finish(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=15)
        finally:
            self.home.cleanup()


def exercise(a, b, video, online=False, relay=False):
    if not online:
        a.ask("see", "Pronto para receber")
    if video:
        a.ask("press", "Pedir também a imagem da tela")
    if relay:
        a.ask("press", "Usar só relay")
        a.ask("see", "O relay oculta seu endereço")
    a.ask("press", "Controlar: ")
    b.ask("see", "quer usar este computador")
    if video:
        b.ask("press", "Imagem da tela")
        b.ask("private")
    b.ask("press", "Permitir")
    if video:
        a.ask("see", "Teclado, mouse e imagem da tela permitidos.")
        if a.ask("screen"):
            raise RuntimeError("Imagem antes da escolha da fonte")
        b.ask("choose")
        a.ask("see", "A imagem está chegando.")
        b.ask("see", "A imagem desta tela aparece em")
    else:
        a.ask("see", "Teclado e mouse permitidos.")
    for side in (a, b):
        side.ask("probe")
    a.ask("press", "Testar a tecla")
    a.ask("see", "Aperte e solte F8.")
    a.ask("input", "sair")
    a.ask("see", "F8 funciona neste teclado.")
    a.ask("focus", True)
    a.ask("press", "Começar a controlar")
    a.ask("see", "Controlando ")
    b.ask("see", "está usando este computador")
    if online:
        for side in (a, b):
            side.ask("see", "Internet · relay UDP" if relay else "Internet · direta")
    if a.ask("screen") != video:
        raise RuntimeError("O visor diverge da permissão")
    a.ask("input", "enviar")
    b.ask("input", "conferir")
    a.ask("input", "sair")
    b.ask("input", "soltou")
    a.ask("see", "Você encerrou o controle.")
    b.ask("see", "encerrou o controle.")
    if a.ask("screen"):
        raise RuntimeError("O visor permaneceu aberto após o término")
    a.ask("input", "soltar")
    for side in (a, b):
        side.ask("focus", False)
        side.ask("input", "local")
    mode = "com vídeo" if video else "sem vídeo"
    route = "online por relay UDP" if relay else "online direta" if online else "local"
    print(f"Sessão {route} {mode}, entrada, saída e soltura conferidas", flush=True)
    for side in (a, b):
        side.ask("press", "Fechar")
        if online:
            side.ask("press", "Internet")
            side.ask("see", "Entrar no servidor")


@contextmanager
def edge(zone, mode):
    import pwd

    user = os.environ["SUDO_USER"]
    identity = pwd.getpwnam(user)
    with tempfile.TemporaryDirectory() as directory:
        lab = Path(directory)
        (lab / "privado").touch()
        os.chown(lab, identity.pw_uid, identity.pw_gid)
        program = [
            "ip", "netns", "exec", f"{zone}-2", "runuser", "-u", user, "--",
            "env", "-i", "PATH=/usr/bin:/bin", "LANG=C.UTF-8", f"HOME={lab}", "KKVM_VM_DESCARTAVEL=1",
            f"KKVM_TESTE_ONLINE={mode}", sys.executable, "-IB", SCRIPT.with_name("borda-linux.py"),
        ]
        with subprocess.Popen(program, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as server:
            if server.stdout.readline().strip() != "pronta":
                raise RuntimeError("A borda de ensaio não abriu")
            yield server, lab / "ca.pem"
            server.stdin.close()
            if server.wait(timeout=12):
                raise RuntimeError("A borda de ensaio não terminou normalmente")


def login(a, b, server):
    for side in (a, b):
        side.ask("press", "Internet")
        side.ask("see", "Entrar no servidor")
    print(json.dumps([a.ask("registration"), b.ask("registration")]), file=server.stdin, flush=True)
    origin, first, second = json.loads(server.stdout.readline())
    for side, code in [(a, first), (b, second)]:
        side.ask("fill", origin)
        side.ask("press", "Entrar no servidor")
        side.ask("see", "Código de uso único do autenticador")
        side.ask("fill", code)
        side.ask("press", "Enviar código")
        side.ask("see", "Nenhum par visível")
    print("Duas chaves cadastradas e dois códigos aceitos na borda HTTPS privada", flush=True)
    b.ask("press", "Ficar visível por 2 minutos")
    b.ask("see", "Visível para seus pares")
    a.ask("press", "Atualizar pares")
    a.ask("see", "Controlar: ")


def only_turn(zone):
    # Depois do pareamento local, só a porta do coturn pode trocar UDP com A.
    # Nenhuma regra sobrevive ao espaço de rede. A borda HTTPS usa TCP.
    rules = """
        table inet ensaio {
          chain saida {
            type filter hook output priority 0;
            ip daddr 192.0.2.2 udp dport 3478 accept
            meta l4proto udp drop
          }
          chain entrada {
            type filter hook input priority 0;
            ip saddr 192.0.2.2 udp sport 3478 accept
            meta l4proto udp drop
          }
        }
    """
    subprocess.run(["ip", "netns", "exec", f"{zone}-1", "nft", "-f", "-"],
                   input=rules, text=True, check=True, timeout=5)


def run(zone):
    """Cada Xvfb tem seu próprio cofre, barramento, rede e diretório de dados."""
    if not re.fullmatch(r"kkvm-\d+", zone) or os.geteuid() != 0:
        raise SystemExit(2)
    with ExitStack() as cleanup:
        server, authority = None, None
        mode = os.getenv("KKVM_TESTE_ONLINE", "0")
        if mode not in ("0", "1", "relay"):
            raise SystemExit(2)
        if mode != "0":
            server, authority = cleanup.enter_context(edge(zone, mode))
        a = Side(zone, 1, authority)
        cleanup.callback(a.finish)
        b = Side(zone, 2, authority)
        cleanup.callback(b.finish)
        for side in (a, b):
            side.ask("press", "Rede usada pelos dois computadores")
            side.ask("press", "kkvm0 (")
        b.ask("press", "Receber")
        b.ask("press", "Ficar visível por 2 minutos")
        b.ask("see", "Visível como")
        a.ask("press", "Procurar na rede")
        a.ask("press", "Parear: ")
        if a.ask("number") != b.ask("number"):
            raise RuntimeError("O número não coincide")
        for side in (a, b):
            side.ask("press", "É igual")
        for side in (a, b):
            side.ask("see", "está pareado com este computador")
            side.ask("press", "Fechar")
        print("Duas janelas instaladas, descoberta e pareamento conferidos", flush=True)
        if server:
            if mode == "relay":
                only_turn(zone)
            login(a, b, server)
            exercise(a, b, video=True, online=True, relay=mode == "relay")
        else:
            exercise(a, b, video=True)
            if a.ask("shows", "Parar de procurar"):
                a.ask("press", "Parar de procurar")
            a.ask("press", "Receber")
            a.ask("press", "Ficar visível por 2 minutos")
            a.ask("see", "Visível como")
            b.ask("press", "Controlar")
            b.ask("press", "Procurar na rede")
            exercise(b, a, video=False)
        b.ask("close")
        a.ask("close")


if __name__ == "__main__":
    if len(sys.argv) != 2 or (
        os.getenv("KKVM_VM_DESCARTAVEL") != "1" and os.getenv("RUNNER_ENVIRONMENT") != "github-hosted"
    ):
        raise SystemExit(2)
    if sys.argv[1] == "janela":
        worker()
    else:
        run(sys.argv[1])
