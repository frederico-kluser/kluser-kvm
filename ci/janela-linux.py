"""Abre e fecha o aplicativo instalado em uma sessão X11 descartável, sem entrada física."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def window():
    from Xlib import X, display, protocol

    connection = display.Display()
    root = connection.screen().root
    pid = connection.intern_atom("_NET_WM_PID")
    with subprocess.Popen(["/usr/bin/kluser-kvm", "--dados", str(Path.home() / "teste")]) as app:
        try:
            deadline = time.monotonic() + 25
            while app.poll() is None and time.monotonic() < deadline:
                for child in root.query_tree().children:
                    owner = child.get_full_property(pid, X.AnyPropertyType)
                    if owner is None or owner.value[0] != app.pid:
                        continue
                    if child.get_attributes().map_state != X.IsViewable:
                        continue
                    # A janela que só exibe uma falha de abertura mede 420 por 200.
                    size = child.get_geometry()
                    if child.get_wm_name() != "Kluser KVM" or size.width < 600 or size.height < 500:
                        continue
                    child.send_event(protocol.event.ClientMessage(
                        window=child, client_type=connection.intern_atom("WM_PROTOCOLS"),
                        data=(32, [connection.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0]),
                    ))
                    connection.flush()
                    if app.wait(timeout=10) != 0:
                        raise RuntimeError("O fechamento da janela falhou")
                    print("Janela principal aberta e encerrada no Xvfb")
                    return
                time.sleep(0.1)
            raise RuntimeError("A janela principal não apareceu no Xvfb")
        finally:
            if app.poll() is None:
                app.kill()
                app.wait(timeout=5)
            connection.close()


if __name__ == "__main__":
    if not (os.getenv("RUNNER_ENVIRONMENT") == "github-hosted" or os.getenv("KKVM_VM_DESCARTAVEL") == "1"):
        sys.exit("O teste da janela exige uma máquina descartável")
    if len(sys.argv) == 1:
        with tempfile.TemporaryDirectory() as lab:
            env = dict(HOME=lab, XDG_RUNTIME_DIR=lab, PATH="/usr/bin:/bin", LANG="C.UTF-8",
                       KKVM_VM_DESCARTAVEL="1", XDG_SESSION_TYPE="x11")
            subprocess.run(["timeout", "45", "xvfb-run", "-a", "-s", "-screen 0 1440x900x24 -nolisten tcp",
                            "dbus-run-session", "--", sys.executable, "-B", __file__, lab],
                           env=env, check=True)
    elif sys.argv[1:] == [os.getenv("HOME")] and os.getenv("XDG_RUNTIME_DIR") == os.getenv("HOME"):
        window()
    else:
        sys.exit(2)
