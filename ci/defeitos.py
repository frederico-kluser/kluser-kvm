"""Ensaio temporário das 27 variações ainda não confirmadas da bancada de vídeo."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
if sys.platform != "win32" or os.getenv("RUNNER_ENVIRONMENT") != "github-hosted":
    raise SystemExit("Exige um runner Windows hospedado e descartável")
os.environ["CARGO_INCREMENTAL"] = "1"
os.environ["CARGO_PROFILE_TEST_DEBUG"] = "0"
os.environ["CARGO_PROFILE_DEV_DEBUG"] = "0"


def build(folder, helper=False):
    program = "kluser-kvm-captura" if helper else "kkvm_media_windows"
    args = ["build", "--bin", program] if helper else ["test", "--lib", "--no-run"]
    cmd = ["cargo", *args, "--locked", "-p", "kkvm-media-windows", "--message-format=json"]
    data = subprocess.run(cmd, cwd=folder, capture_output=True, timeout=240, check=True)
    for line in data.stdout.splitlines():
        obj = json.loads(line)
        if obj.get("executable") and obj["target"]["name"] == program:
            return obj["executable"]
    raise RuntimeError("Executável de teste ausente")


def run(exe, tests):
    proc = subprocess.run([exe, "--test-threads=1", *tests], timeout=135, capture_output=True)
    log = proc.stdout.decode("utf-8", errors="replace")
    for line in log.splitlines():
        if line.startswith("thread '") and " panicked at crates" in line:
            print(line.split("panicked at ")[1], flush=True)
    if proc.returncode == 0 and re.search(r"test result: ok\. [1-9]", log):
        return "passou"
    failed = re.findall(r"^    ([a-z0-9_:]+)\r?$", log.split("\nfailures:")[-1], re.M)
    matches = [name for name in failed if any(test in name for test in tests)]
    if proc.returncode == 101 and matches and "test result: FAILED" in log:
        return "detectado por " + ", ".join(matches)
    raise RuntimeError(f"Resultado inconclusivo, código {proc.returncode}")


def main(folder):
    rows = json.loads((ROOT / "ci/defeitos.json").read_text(encoding="utf-8"))
    assert len(rows) == len({row["name"] for row in rows}) == 27
    shutil.copytree(ROOT, folder, ignore=shutil.ignore_patterns(".git", "target", "dist", ".private"))
    os.environ["CARGO_TARGET_DIR"] = str(folder / "target")
    build(folder, True)
    exe = build(folder)
    filters = sorted(set(t for row in rows for t in row["tests"]))
    clean = run(exe, filters)
    if clean != "passou":
        raise RuntimeError(f"Falha sem alteração, {clean}")
    print("Controle inicial aprovado", flush=True)
    misses = []
    for row in rows:
        name = row["name"]
        source = (folder / row["file"]).resolve()
        assert source.is_relative_to(folder / "crates/media-windows/src")
        original = source.read_text(encoding="utf-8")
        assert original.count(row["before"]) == 1, name
        try:
            source.write_text(original.replace(row["before"], row["after"]), encoding="utf-8")
            if row["helper"]:
                build(folder, True)
            exe = build(folder)
            verdict = run(exe, row["tests"])
        except (subprocess.SubprocessError, RuntimeError) as error:
            verdict = "inconclusivo " + type(error).__name__
        finally:
            source.write_text(original, encoding="utf-8")
            if row["helper"]:
                build(folder, True)
        print(f"Prova {name} {verdict}", flush=True)
        if not verdict.startswith("detectado por"):
            misses.append(name)
    for entry in rows:
        file = entry["file"]
        if (ROOT / file).read_text(encoding="utf-8") != (folder / file).read_text(encoding="utf-8"):
            raise RuntimeError("A cópia não foi restaurada")
    # Os dois executáveis compartilham a mesma biblioteca. Recompile ambos
    # para provar o controle final sem aproveitar objetos da última variante.
    subprocess.run(["cargo", "clean", "-p", "kkvm-media-windows"], cwd=folder, check=True)
    build(folder, True)
    clean = run(build(folder), filters)
    if clean != "passou":
        raise RuntimeError(f"Falha após restaurar, {clean}")
    print("Controle final aprovado", flush=True)
    if misses:
        raise SystemExit("Falta confirmar " + ", ".join(misses))


with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as temp:
    main(Path(temp).resolve() / "src")
