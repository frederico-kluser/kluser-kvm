#!/usr/bin/env python3
"""Monta um instalador nativo. A opção de instalação é só para máquinas descartáveis."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time

from avisos import output, write_notices

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "packaging"
DIST = ROOT / "dist"
NAME = "Kluser KVM"
IDENTIFIER = "app.kluser.kvm"
VERSION = (ROOT / "version.txt").read_text(encoding="ascii").strip()
DOCUMENTS = ["AVISOS.txt", "RUST.html", "LICENSE", "LICENSE-MIT"]
WINDOWS = sys.platform == "win32"
MAC = sys.platform == "darwin"
LINUX = sys.platform == "linux"
PROGRAMS = ["kluser-kvm", "kluser-kvm-agent"]
PACKAGES = ["kkvm-desktop", "kkvm-agent-app"]
if LINUX:
    PROGRAMS.append("kluser-kvm-imagem")
    PACKAGES.append("kkvm-imagem-linux")
elif WINDOWS:
    PROGRAMS.append("kluser-kvm-captura")
    PACKAGES.append("kkvm-media-windows")
    PROGRAMS = [name + ".exe" for name in PROGRAMS]


def run(*command, **options):
    subprocess.run(command, check=True, **options)


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def build(target):
    start = time.monotonic()
    args = [arg for package in PACKAGES for arg in ("-p", package)]
    meta = json.loads(output("cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"))
    dest = Path(meta["target_directory"]) / "release"
    # Evita levar caminhos locais, por exemplo nas mensagens de pânico da biblioteca padrão.
    env = os.environ.copy()
    home = Path.home()
    cargo = Path(env.get("CARGO_HOME", home / ".cargo")).resolve()
    folders = [(home, "/home"), (cargo, "/cargo"), (ROOT, "/src"), (dest, "/build")]
    maps = [f"{prefix}={label}" for folder, label in folders
            for prefix in sorted({str(folder), folder.as_posix()})]
    flags = [f"--remap-path-prefix={mapping}" for mapping in maps]
    if MAC:
        # A instalação mínima de Rust pode vir sem a biblioteca de rust-objcopy.
        # O strip nativo é aplicado às cópias, antes de assinar o bundle.
        env["CARGO_PROFILE_RELEASE_STRIP"] = "none"
    if WINDOWS:
        flags.append("-Clink-arg=/PDBALTPATH:%_PDB%")
        # __FILE__ nas bibliotecas em C também precisa perder os diretórios da máquina.
        check(shutil.which("clang-cl"), "Instale o LLVM com clang-cl no PATH")
        suffix = target.replace("-", "_")
        env["CC_SHELL_ESCAPED_FLAGS"] = "1"
        for compiler in ("CC", "CXX"):
            env[f"{compiler}_{suffix}"] = "clang-cl"
        for key in ("CFLAGS", "CXXFLAGS"):
            env[f"{key}_{suffix}"] = shlex.join([f"/clang:-ffile-prefix-map={m}" for m in maps])
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    print(f"Compilando para {target}", flush=True)
    run("cargo", "build", "--locked", "--release", *args, env=env)
    sizes = [file.stat().st_size for file in (dest / name for name in PROGRAMS)]
    print(f"Compilação {target}, tempo {time.monotonic() - start:.1f} s, bytes {sizes}", flush=True)
    return dest


def copy_programs(binaries, files):
    for name in PROGRAMS:
        file = files / name
        shutil.copy(binaries / name, file)
        if MAC:
            run("xcrun", "strip", "-S", "-x", file)
        data = file.read_bytes()
        cargo = Path(os.getenv("CARGO_HOME", Path.home() / ".cargo")).resolve()
        for label, folder in [("build", binaries), ("projeto", ROOT), ("cargo", cargo), ("home", Path.home())]:
            for charset in ("utf-8", "utf-16le"):
                count = sum(data.count(prefix.encode(charset)) for prefix in {str(folder), folder.as_posix()})
                check(not count, f"Caminho local em {name}, ocorrências em {label} ({charset}) {count}")
    print("Executáveis no pacote, bytes", [(files / name).stat().st_size for name in PROGRAMS], flush=True)


def native_target():
    target = next(line[6:] for line in output("rustc", "-vV").splitlines() if line.startswith("host: "))
    allowed = {"x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-unknown-linux-gnu",
               "aarch64-unknown-linux-gnu"}
    check(target in allowed, "Plataforma sem receita de instalação")
    check(re.fullmatch(r"\d+\.\d+\.\d+", VERSION), "Confira a versão gerada em version.txt")
    check(not os.getenv("CARGO_BUILD_TARGET"), "O instalador exige compilação nativa")
    return target


def linux_package(work, files, package):
    root = work / "root"
    (root / "opt").mkdir(parents=True)
    (root / "DEBIAN").mkdir()
    files.rename(root / "opt/kluser-kvm")
    binary = root / "usr/bin/kluser-kvm"
    binary.parent.mkdir(parents=True)
    binary.symlink_to("/opt/kluser-kvm/kluser-kvm")
    for folder, name in [("applications", "kluser-kvm.desktop"),
                         ("icons/hicolor/scalable/apps", "kluser-kvm.svg")]:
        to = root / "usr/share" / folder
        to.mkdir(parents=True)
        shutil.copyfile(ASSETS / name, to / name)
    # Resolve os símbolos desta compilação. As bibliotecas abertas em tempo de execução
    # e os módulos do GStreamer não aparecem na tabela de dependências ELF.
    (work / "debian").mkdir()
    (work / "debian/control").write_text("Source: kluser-kvm\n\nPackage: kluser-kvm\nArchitecture: any\n")
    programs = [root / "opt/kluser-kvm" / name for name in PROGRAMS]
    result = subprocess.check_output(["dpkg-shlibdeps", "-O", *programs], cwd=work, encoding="ascii")
    deps = next(row.split("=", 1)[1] for row in result.splitlines() if row.startswith("shlibs:Depends="))
    extra = ["libx11-xcb1", "libxcursor1", "libxi6", "libxkbcommon-x11-0", "libwayland-client0",
             "libvulkan1", "gstreamer1.0-plugins-base", "gstreamer1.0-plugins-good",
             "gstreamer1.0-plugins-ugly", "gstreamer1.0-libav", "gstreamer1.0-pipewire"]
    (root / "DEBIAN/control").write_text(
        f"Package: kluser-kvm\nVersion: {VERSION}\nArchitecture: {output('dpkg', '--print-architecture')}\n"
        "Section: net\nPriority: optional\nMaintainer: Kluser KVM <maintainers@kvm.example.com>\n"
        f"Depends: {deps}, {', '.join(extra)}\n"
        "Recommends: xdg-desktop-portal, wireplumber, default-dbus-session-bus | dbus-session-bus\n"
        "Description: Controle de teclado e mouse entre dois computadores com consentimento\n",
        encoding="utf-8",
    )
    run("dpkg-deb", "--root-owner-group", "-Zxz", "-z5", "--build", root, package)
    run("dpkg-deb", "--info", package)


def mac_package(work, files, package):
    root = work / "root"
    app = root / (NAME + ".app")
    contents = app / "Contents"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    for name in DOCUMENTS:
        (files / name).rename(resources / name)
    files.rename(contents / "MacOS")
    shutil.copyfile(ASSETS / "kluser-kvm.icns", resources / "kluser-kvm.icns")
    info = {
        "CFBundleDisplayName": NAME, "CFBundleName": NAME, "CFBundleIdentifier": IDENTIFIER,
        "CFBundleVersion": VERSION, "CFBundleShortVersionString": VERSION,
        "CFBundlePackageType": "APPL", "CFBundleExecutable": PROGRAMS[0],
        "CFBundleIconFile": "kluser-kvm.icns", "LSMinimumSystemVersion": "14.0",
        "NSHighResolutionCapable": True, "NSBonjourServices": ["_kluser-kvm._tcp"],
        "NSLocalNetworkUsageDescription": "Encontre o computador escolhido e se conecte pela rede local.",
        "NSInputMonitoringUsageDescription": "Use o teclado e o mouse nesta sessão de controle.",
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    # A assinatura ad hoc muda a cada compilação. Uma identidade de assinatura
    # estável permite ao macOS reconhecer as atualizações locais do aplicativo.
    signer = os.environ.get("KKVM_MAC_SIGN_IDENTITY") or "-"
    run("codesign", "--force", "--sign", signer, "--timestamp=none", "--identifier",
        IDENTIFIER + ".agent", contents / "MacOS" / PROGRAMS[1])
    run("codesign", "--force", "--sign", signer, "--timestamp=none", app)
    run("codesign", "--verify", "--deep", "--strict", app)
    # Uma cópia em outra pasta nunca deve ser escolhida como destino da instalação.
    config = work / "apps.plist"
    run("pkgbuild", "--analyze", "--root", root, config)
    bundles = plistlib.loads(config.read_bytes())
    check(len(bundles) == 1, "Esperava um aplicativo")
    bundles[0].update(BundleIsRelocatable=False, BundleOverwriteAction="upgrade")
    config.write_bytes(plistlib.dumps(bundles))
    run("pkgbuild", "--root", root, "--install-location", "/Applications", "--component-plist",
        config, "--identifier", IDENTIFIER, "--version", VERSION, package)


def wix(command):
    binary = command + ".exe"
    path = shutil.which(binary)
    if path:
        return Path(path)
    tools = Path(os.environ["ProgramFiles(x86)"])
    if "WIX" in os.environ:
        return Path(os.environ["WIX"]) / "bin" / binary
    return next(tools.glob("WiX Toolset v3*/bin/" + binary))


def windows_package(work, files, package):
    obj = work / "windows.wixobj"
    run(wix("candle"), "-nologo", "-arch", "x64", "-out", obj, f"-dVersion={VERSION}",
        f"-dFiles={files}", f"-dAssets={ASSETS}", ASSETS / "windows.wxs", timeout=60)
    run(wix("light"), "-nologo", "-spdb", "-out", package, obj, timeout=180)


def window_test(exe):
    """Confere a janela desta instância e pede para fechá-la, sem capturar imagem."""
    with tempfile.TemporaryDirectory() as folder:
        if MAC:
            probe = Path(folder) / "janela"
            run("swiftc", ROOT / "ci/janela-macos.swift", "-o", probe, timeout=120)
            command = [probe]
        else:
            command = ["pwsh", "-NoProfile", "-NonInteractive", "-File", ROOT / "ci/janela-windows.ps1"]
        process = subprocess.Popen([exe, "--dados", Path(folder) / "dados"],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            run(*command, str(process.pid), timeout=40)
            check(process.wait(timeout=15) == 0, "O painel terminou com erro")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)
        print("Abertura e fechamento do painel instalado conferidos", flush=True)


def verify_installed(exe, docs):
    for name in PROGRAMS:
        check((exe.parent / name).is_file(), f"Falta o programa {name}")
    for name in DOCUMENTS:
        check((docs / name).stat().st_size > 100, f"Falta o aviso {name}")
    expected = ["Inter.ttf", "The Inter Project Authors", "Ubuntu-Light.ttf", "NotoEmoji-Regular.ttf", "Hack-Regular.ttf", "egui-icons.ttf",
                "UBUNTU FONT LICENCE", "SIL OPEN FONT LICENSE", "John Slegers", "aws-lc-sys"]
    notices = (docs / "AVISOS.txt").read_text(encoding="utf-8")
    check(all(value in notices for value in expected), "Avisos incompletos")
    version = subprocess.check_output([exe, "--version"], timeout=15).strip()
    check(version == f"{NAME} {VERSION}".encode(), "A versão deve coincidir com version.txt")
    report = subprocess.check_output([exe, "diagnostico"], timeout=60).decode("utf-8")
    check(report.startswith(f"{NAME} {VERSION} (") and "Imagem da tela:" in report and
          "Sessão gráfica:" in report, "O diagnóstico não obteve resposta dos processos instalados")
    if LINUX or WINDOWS:
        check("Imagem da tela: mostra a daqui, sim; abre a de outro, sim" in report,
              "O auxiliar de imagem não encontrou os codecs")
    if MAC or WINDOWS:
        window_test(exe)
    print("Versão, diagnóstico, auxiliares e avisos conferidos", flush=True)


def exercise_linux():
    """O painel da bancada usa o agente e o processo de vídeo do DEB instalado."""
    env = dict(os.environ, KKVM_PACOTE_LINUX="1", CARGO_TERM_COLOR="never")
    for key in ("KKVM_PERFIL_VIDEO", "KKVM_VIDEO_SEGUNDOS", "KKVM_SUPERFICIE"):
        env.pop(key, None)
    run("cargo", "build", "--locked", "-p", "kkvm-lab-window", "-p", "kkvm-signal", env=env)
    run("cargo", "build", "--locked", "-p", "kkvm-signal", "--example", "relay-deb", env=env)
    run("cargo", "test", "--locked", "-p", "kkvm-lan-sim", "--test", "sessoes", "--no-run", env=env)
    built = output("cargo", "test", "--locked", "-p", "kkvm-imagem-linux", "--test", "portal",
                   "--no-run", "--message-format=json-render-diagnostics")
    portal, = [item["executable"] for item in map(json.loads, built.splitlines())
               if item.get("executable") and item["target"]["name"] == "portal"]
    checks = [
        (["cargo", "test", "--locked", "-p", "kkvm-lan-sim", "--test", "sessoes",
          "--", "--ignored", "--exact", "mesas::duas_mesas_x11"], "controle nos dois sentidos"),
        (["ci/imagem-linux.sh"], "portal, PipeWire e codecs"),
    ]
    for command, name in checks:
        result = subprocess.check_output(command, env=env, timeout=180, text=True)
        check("test result: ok. 1 passed;" in result, f"O ensaio de {name} não rodou")
        print(f"DEB instalado, {name} conferido", flush=True)
    run("sudo", "-n", "--preserve-env=RUNNER_ENVIRONMENT,KKVM_VM_DESCARTAVEL",
        "ci/instalado.sh", portal, timeout=420)


def installation_test(package):
    """Instalações temporárias em runners hospedados e VMs de laboratório."""
    if MAC:
        app = Path("/Applications/Kluser KVM.app")
        check(not os.path.lexists(app) and subprocess.run(
            ["pkgutil", "--pkg-info", IDENTIFIER], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL).returncode != 0, "Há uma instalação anterior")
        run("sudo", "-n", "installer", "-pkg", package, "-target", "/")
        try:
            run("codesign", "--verify", "--deep", "--strict", app)
            check((app / "Contents/Resources/kluser-kvm.icns").is_file(), "Falta o ícone")
            verify_installed(app / "Contents/MacOS/kluser-kvm", app / "Contents/Resources")
        finally:
            run("sudo", "-n", "rm", "-rf", app)
            run("sudo", "-n", "pkgutil", "--forget", IDENTIFIER)
        installed = [app]
    elif LINUX:
        dest = Path("/opt/kluser-kvm")
        link = Path("/usr/bin/kluser-kvm")
        installed = [dest, link, Path("/usr/share/applications/kluser-kvm.desktop"),
                     Path("/usr/share/icons/hicolor/scalable/apps/kluser-kvm.svg")]
        check(not any(os.path.lexists(p) for p in installed) and subprocess.run(
            ["dpkg-query", "-s", "kluser-kvm"], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL).returncode != 0, "Há uma instalação anterior")
        run("sudo", "-n", "dpkg", "--install", package)
        try:
            check(link.resolve() == dest / "kluser-kvm", "Atalho incorreto")
            check(all(p.exists() for p in installed), "Faltam entradas do menu")
            run("desktop-file-validate", installed[2])
            verify_installed(link.resolve(), dest)
            run(link, "--version", timeout=15)
            exercise_linux()
        finally:
            run("sudo", "-n", "dpkg", "--purge", "kluser-kvm")
    else:
        dest = Path(os.environ["ProgramFiles"]) / NAME
        shortcut = Path(os.environ["ProgramData"]) / "Microsoft/Windows/Start Menu/Programs/Kluser KVM.lnk"
        installed = [dest, shortcut]
        check(not any(os.path.lexists(p) for p in installed), "Há uma instalação anterior")
        run("msiexec.exe", "/i", package, "/qn", "/norestart", timeout=180)
        try:
            check(shortcut.is_file(), "Falta o atalho do menu Iniciar")
            verify_installed(dest / PROGRAMS[0], dest)
        finally:
            run("msiexec.exe", "/x", package, "/qn", "/norestart", timeout=180)
    check(not any(os.path.lexists(p) for p in installed), "A remoção deixou arquivos instalados")
    print("Remoção conferida", flush=True)


def main():
    if WINDOWS:
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--testar", action="store_true", help="instalar, conferir e remover")
    args = parser.parse_args()
    if args.testar and not (os.getenv("RUNNER_ENVIRONMENT") == "github-hosted" or
                            os.getenv("KKVM_VM_DESCARTAVEL") == "1"):
        parser.error("O teste de instalação só roda em uma máquina descartável")
    os.chdir(ROOT)
    target = native_target()
    binaries = build(target)
    DIST.mkdir(exist_ok=True)
    extension = "deb" if LINUX else "pkg" if MAC else "msi"
    filename = f"kluser-kvm-{VERSION}-{target}.{extension}"
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        files = work / "files"
        files.mkdir()
        copy_programs(binaries, files)
        write_notices(files, target, PACKAGES)
        package = work / filename
        if LINUX:
            linux_package(work, files, package)
        elif MAC:
            mac_package(work, files, package)
        else:
            windows_package(work, files, package)
        print(f"Instalador {filename}, bytes {package.stat().st_size}", flush=True)
        if args.testar:
            installation_test(package)
        digest = sha256(package.read_bytes()).hexdigest()
        shutil.copyfile(package, DIST / filename)
        (DIST / (filename + ".sha256")).write_text(f"{digest}  {filename}\n", encoding="ascii")


if __name__ == "__main__":
    main()
