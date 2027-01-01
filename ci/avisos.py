"""Avisos das dependências nativas dos executáveis, sem caminhos da máquina de compilação."""

import json
from pathlib import Path
import shutil
import subprocess


def output(*command):
    return subprocess.check_output(command, encoding="utf-8").strip()


def read(file):
    return file.read_text(encoding="utf-8-sig").strip()


def dependencies(target, packages):
    """Cruza a árvore normal dos programas com os manifestos das versões exatas."""
    selected = [arg for package in packages for arg in ("-p", package)]
    tree = output("cargo", "tree", "--locked", "--target", target, "--prefix", "none",
                  "--format", "{p}", "--edges", "normal", *selected)
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                                 "--filter-platform", target))
    for item in metadata["packages"]:
        key = (item["name"], "v" + item["version"])
        if key in names:
            names.remove(key)
            if item["id"] not in metadata["workspace_members"]:
                yield item
    if names:
        raise ValueError(f"Faltam manifestos de {sorted(names)}")


# Textos que pertencem a partes da biblioteca e ficam fora da raiz do pacote.
EXTRAS = {
    "crc-catalog": ["LICENSES/Apache-2.0.txt", "LICENSES/MIT.txt"],
    "aws-lc-sys": ["aws-lc/LICENSE", "aws-lc/third_party/fiat/LICENSE"],
    "regex-syntax": ["src/unicode_tables/LICENSE-UNICODE"],
    "str0m": ["src/packet/LICENSE-APACHE.txt"],
    "tracing-core": ["src/spin/LICENSE"],
    "wayland-protocols": ["protocols/COPYING"],
    "wayland-protocols-plasma": ["plasma-wayland-protocols/COPYING.LIB"],
    "epaint_default_fonts": ["fonts/" + name for name in (
        "Hack-Regular.txt", "OFL.txt", "UFL.txt", "egui-icons.txt", "emoji-icon-font-mit-license.txt"
    )],
}

# O pacote de fontes traz os textos de licença em arquivos separados. Estes créditos
# ficam na tabela 'name' das próprias fontes.
FONTS = """Hack-Regular.ttf — Copyright (c) 2018 Source Foundry Authors / Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved.
NotoEmoji-Regular.ttf — Copyright 2013 Google Inc. All Rights Reserved. (OFL.txt)
Ubuntu-Light.ttf — Copyright 2011 Canonical Ltd. Licensed under the Ubuntu Font Licence 1.0 (UFL.txt)
egui-icons.ttf e emoji-icon-font.ttf — Copyright (c) 2014 John Slegers (emoji-icon-font-mit-license.txt)"""


def texts(item, paths):
    name, license_id = item["name"], item["license"]
    root = paths[name, item["version"]]
    sources = [file for file in sorted(root.iterdir()) if file.is_file() and
               file.name.lower().startswith(("license", "licence", "copying", "notice", "copyright"))]
    if not sources and name != "crc-catalog":
        if license_id in ("MIT OR Apache-2.0", "Apache-2.0", "Zlib OR Apache-2.0 OR MIT",
                          "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0"):
            # O mesmo texto acompanha o projeto sob a opção Apache.
            sources.append(Path("LICENSE"))
        elif license_id == "MIT" and (name.startswith("objc") or name in ("block2", "dispatch")):
            # As bibliotecas publicadas sem os arquivos da raiz mantêm o MIT original.
            sources.append(Path("packaging/objc2-LICENSE.txt"))
            if name != "dispatch":
                sources.append(Path("packaging/objc2-LICENSE.md"))
        elif name == "clipboard-win" and license_id == "BSL-1.0":
            sources.append(next(folder for (lib, _), folder in paths.items()
                                if lib == "error-code") / "LICENSE")
        else:
            raise ValueError(f"Falta o texto da licença de {name}")
    if name == "epaint_default_fonts":
        yield FONTS
    sources.extend(root / extra for extra in EXTRAS.get(name, ()))
    for file in sources:
        text = read(file)
        if not text:
            raise ValueError(f"Licença vazia em {name}")
        yield text


def write_notices(dest, target, packages):
    """Mantém os avisos individuais. Deduplica apenas textos idênticos."""
    items = sorted(dependencies(target, packages), key=lambda p: (p["name"], p["version"]))
    if not any(p["name"] == "epaint_default_fonts" for p in items):
        raise ValueError("É necessário conferir as fontes da interface")
    paths = {(p["name"], p["version"]): Path(p["manifest_path"]).parent for p in items}
    index = [
        "Kluser KVM — avisos de terceiros",
        "A biblioteca padrão do Rust tem avisos próprios em RUST.html.",
        "Os números entre colchetes apontam para os textos integrais a seguir.", ""
    ]
    documents = {}
    for item in items:
        numbers = [documents.setdefault(text, len(documents) + 1) for text in texts(item, paths)]
        refs = ", ".join(str(n) for n in dict.fromkeys(numbers))
        index.append(f"{item['name']} {item['version']} — {item['license']} [{refs}]")
    inter = read(Path(__file__).resolve().parents[1] / "crates/ui/fonts/OFL.txt")
    number = documents.setdefault(inter, len(documents) + 1)
    index.append(f"Inter.ttf — SIL Open Font License 1.1 [{number}]")
    (dest / "AVISOS.txt").write_text(
        "\n".join(index) + "".join(f"\n\n[{num}]\n{text}" for text, num in documents.items()) + "\n",
        encoding="utf-8",
    )
    sysroot = Path(output("rustc", "--print", "sysroot"))
    shutil.copyfile(sysroot / "share/doc/rust/COPYRIGHT-library.html", dest / "RUST.html")
    for file in ("LICENSE", "LICENSE-MIT"):
        shutil.copyfile(file, dest / file)
    print(f"Dependências {len(items)}, textos {len(documents)}", flush=True)
