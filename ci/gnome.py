"""Observa o ciclo dos pedidos e opera o seletor no GNOME virtual de ci/gnome.sh."""
import os
from pathlib import Path
import sys
import time


lab = Path(os.environ["XDG_RUNTIME_DIR"])
if not (
    os.environ.get("KKVM_VM_DESCARTAVEL") == "1"
    and os.environ.get("WAYLAND_DISPLAY") == "kkvm-test"
    and os.environ.get("HOME") == str(lab)
    and not os.environ.get("DISPLAY")
    and (lab / "portal-privado").is_file()
):
    raise SystemExit("Exige o barramento e o GNOME sem tela de ci/gnome.sh")


def observe():
    """O perfil do D-Bus só traz cabeçalhos. Guarde apenas contagens."""
    counts = {}
    markers = {
        ("impl.portal.InputCapture", "CreateSession"): "capturar",
        ("portal.InputCapture", "Enable"): "borda",
        ("impl.portal.RemoteDesktop", "Start"): "receber",
        ("impl.portal.Request", "Close"): "cancelar",
        ("impl.portal.ScreenCast", "Start"): "mostrar",
        ("portal.ScreenCast", "OpenPipeWireRemote"): "abrir",
    }
    for line in sys.stdin:
        fields = line.split()
        if fields[0:1] == ["#type"]:
            (lab / "observando").touch()
        if len(fields) != 8 or fields[0] != "mc":
            continue
        marker = markers.get((fields[6].removeprefix("org.freedesktop."), fields[7]))
        if marker:
            counts[marker] = counts.get(marker, 0) + 1
            (lab / f"{marker}-{counts[marker]}").touch()


def walk(item):
    yield item
    for child in item:
        if child:
            yield from walk(child)


def wait_for(marker):
    for _ in range(800):
        if (lab / marker).exists():
            return
        time.sleep(0.04)
    raise SystemExit(f"O pedido {marker} não chegou ao portal")


def find(title, role, label):
    import pyatspi

    for _ in range(100):
        for app in pyatspi.Registry.getDesktop(0):
            if app.name != "xdg-desktop-portal-gnome":
                continue
            for window in app:
                if window.name != title:
                    continue
                for item in walk(window):
                    if item.getRoleName() != role or item.name != label:
                        continue
                    state = item.getState()
                    if (
                        state.contains(pyatspi.STATE_SENSITIVE)
                        and state.contains(pyatspi.STATE_SHOWING)
                        and item.queryAction().nActions
                    ):
                        return item
        time.sleep(0.04)
    raise SystemExit(f"O seletor virtual não ofereceu {label}")


def press(label, title="Share Screen", forbidden=None):
    action = find(title, "button", label).queryAction()
    if forbidden and (lab / forbidden).exists():
        raise SystemExit("Acesso antes da confirmação")
    if not action.nActions or action.getName(0) != "click" or not action.doAction(0):
        raise SystemExit(f"O seletor virtual não aceitou {label}")


def allow(marker, title, label):
    import pyatspi

    wait_for(marker)
    switch = find(title, "switch", label)
    if not switch.getState().contains(pyatspi.STATE_CHECKED):
        action = switch.queryAction()
        if not action.nActions or action.getName(0) != "toggle" or not action.doAction(0):
            raise SystemExit("O portal não aceitou a troca")
    press("Share", title)


def control():
    allow("receber-2", "Remote Desktop", "Allow Remote Interaction")
    allow("capturar-2", "Capture Input", "Allow Remote Input Capturing")


def answer():
    # O compositor tem uma única tela, já selecionada pelo GNOME 50.
    for index, label in enumerate(["Cancel", "Share", "Cancel"], 1):
        wait_for(f"mostrar-{index}")
        press(label, forbidden="abrir-2" if index == 3 else "abrir-1")


if __name__ == "__main__":
    {"observar": observe, "responder": answer, "aceitar": control}[sys.argv[1]]()
