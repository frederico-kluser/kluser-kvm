# Compilar e verificar

Comece em uma cópia limpa do repositório, na raiz. O arquivo
[`rust-toolchain.toml`](../rust-toolchain.toml) fixa Rust 1.98.1, Clippy e rustfmt.
Use o `Cargo.lock` da mesma revisão. O Linux usa as versões publicadas de
zbus 5 e 6 com as correções de [D-Bus](https://rustsec.org/advisories/RUSTSEC-2026-0740.html)
e [zvariant](https://rustsec.org/advisories/RUSTSEC-2026-0741.html).
O [teste de cabeçalho](../crates/platform-linux/tests/cabecalho.rs) cobre
a compatibilidade da série 5 usada pela acessibilidade e pelo cofre.

## Ambiente

| Sistema | Alvo nativo | Preparação |
|---|---|---|
| Windows x64 | `x86_64-pc-windows-msvc` | Ferramentas C++ do Visual Studio, Windows SDK, CMake, Python 3 e rustup com MSVC. Para o ensaio de instalação, PowerShell 7. Para o MSI, LLVM com `clang-cl` no `PATH` e WiX 3 com `candle.exe` e `light.exe`. |
| macOS em Apple Silicon | `aarch64-apple-darwin` | Ferramentas de linha de comando do Xcode, Python 3 e rustup. Para o PKG, `codesign` e `pkgbuild`. |
| Ubuntu 26.04 | `x86_64-unknown-linux-gnu` ou `aarch64-unknown-linux-gnu` | Compilador C/C++, CMake, Python 3, rustup e as bibliotecas abaixo. Para o DEB, `dpkg-dev` e `desktop-file-utils`. |

Em uma VM limpa do Ubuntu, o mesmo preparo do job de testes instala também as
dependências dos portais, de X11, do GStreamer, do PipeWire e do cofre. O script usa
`sudo` e pode trocar um espelho lento da imagem do runner.

```sh
sudo apt-get update
sudo apt-get install -y build-essential cmake python3
GITHUB_JOB=testes ci/dependencias-linux.sh
```

## Verificações de desenvolvimento

Execute em cada alvo nativo. Se ainda não tiver `cargo-deny`, a versão usada
localmente pode ser instalada com `cargo install cargo-deny --locked --version 0.22.3`.
Para a conferência das matrizes e dos guias, use Python 3.9 ou mais recente.
No Windows, o comando do interpretador pode ser `python`.

```sh
rustup toolchain install
rustc -vV
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-fail-fast
cargo deny check
python3 -B ci/test_evidencias.py
python3 -B ci/evidencias.py
```

O [CI](../.github/workflows/ci.yml) verifica também o código específico de cada
sistema. A compilação cruzada não exercita o seletor, os codecs, a injeção de entrada
ou o cofre. Deixe `KKVM_ENSAIO_REAL` desativada. Os ensaios de dispositivos e janelas
do sistema ficam nos runners hospedados e nos roteiros separados de laboratório.
O [método de medição](medicao.md) explica os limites dos resultados.

## Conferir as telas e o movimento

Com um adaptador gráfico, inclusive por software, a bancada desenha as telas
nos temas claro e escuro. A segunda execução grava 144 quadros da abertura,
da cópia e do preenchimento do campo. Usa dados fictícios, um ponteiro
simulado e um relógio de 30 quadros por segundo. Nenhuma sessão é iniciada.

```sh
KKVM_TELAS=reports/local/telas cargo test --locked -p kkvm-ui --test telas -- --ignored --exact desenho::gravar_imagens
KKVM_TELAS=reports/local/quadros cargo test --locked -p kkvm-ui --test telas -- --ignored --exact desenho::gravar_movimento
```

Para assistir à sequência, use o FFmpeg com o codificador libx264. O recorte
remove a margem externa da bancada.

```sh
ffmpeg -framerate 30 -i reports/local/quadros/%03d.png -vf 'crop=iw-24:ih-24:12:12,format=yuv420p' -c:v libx264 -crf 15 -movflags +faststart -an reports/local/interface.mp4
```

## Windows

Abra o terminal de ferramentas nativas x64 e inicie o PowerShell nessa sessão.
Confirme `host: x86_64-pc-windows-msvc` na saída de `rustc -vV`. O projeto usa o
vinculador do MSVC. Mantenha os executáveis da janela, da entrada e da captura juntos.

```powershell
rustup toolchain install
rustc -vV
cargo build --release --locked -p kkvm-desktop -p kkvm-agent-app -p kkvm-media-windows
& .\target\release\kluser-kvm.exe --version
& .\target\release\kluser-kvm.exe diagnostico
python -B ci/pacote.py
```

Ao montar o MSI, a receita usa o `clang-cl` para remover o prefixo dos caminhos
de origem das bibliotecas em C, além do remapeamento aplicado pelo Rust. Os dados
de depuração referenciam só o nome do PDB. A montagem é interrompida se algum
programa ainda contiver os caminhos locais verificados, em UTF-8 ou UTF-16LE.

A receita de instalação procura o WiX no `PATH`, depois em `WIX` e por último no
diretório padrão da série 3. O diagnóstico mostra se a edição do Windows oferece a
Media Foundation. Sem ela, a imagem pode ficar indisponível.

## macOS e Linux

```sh
rustup toolchain install
cargo build --release --locked -p kkvm-desktop -p kkvm-agent-app
if [ "$(uname -s)" = Linux ]; then
  cargo build --release --locked -p kkvm-imagem-linux
fi
./target/release/kluser-kvm --version
./target/release/kluser-kvm diagnostico
python3 -B ci/pacote.py
```

Para testar o painel sem instalar, execute `kluser-kvm` sem argumentos na
pasta de saída. Não conceda permissões em uma máquina de uso diário só para
conferir a compilação. Use [permissões](permissoes.md) para entender os pedidos.

## Tamanho e tempo

[`ci/pacote.py`](../ci/pacote.py) compila os binários de distribuição em `release`,
remapeia caminhos locais e mede o tempo do Cargo com relógio monotônico. Depois
registra os tamanhos em bytes de cada programa e do instalador. O macOS aplica
`strip` do sistema às cópias antes da assinatura local. Para medir uma compilação
fria, use um `CARGO_TARGET_DIR` novo com as dependências já baixadas. Não compare
uma execução que reutilizou artefatos com uma compilação fria.

Na revisão `0db260b`, com o cache do CI, medimos os seguintes valores.
O tamanho é o do instalador completo. O tempo inclui a compilação dos auxiliares.

| Runner | Tempo do Cargo | Instalador em bytes |
|---|---:|---:|
| Windows Server 2025 x64 | 505,9 s | 12.529.664 |
| macOS 26 arm64 | 252,4 s | 10.997.005 |
| Ubuntu 26.04 x64 | 330,2 s | 13.446.032 |

As [medições por sistema](../reports/instalacao-final.md) identificam os executáveis,
a execução e as limitações. A [receita de instalação](instalar.md) explica como
verificar e remover os pacotes. Não edite a versão ou o histórico de mudanças à mão.
