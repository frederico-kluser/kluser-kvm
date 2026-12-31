# Kluser KVM

[![CI](https://github.com/frederico-kluser/kluser-kvm/actions/workflows/ci.yml/badge.svg)](https://github.com/frederico-kluser/kluser-kvm/actions/workflows/ci.yml)
[![Licença](https://img.shields.io/badge/licen%C3%A7a-MIT%20OU%20Apache--2.0-blue)](#licença)

O teclado e o mouse de um computador controlando outro, por software, com consentimento de quem está
do outro lado. Funciona na rede local sem internet e, se você quiser, pela internet com um
sinalizador próprio. O retorno de tela é opcional e começa sempre desligado.

> *English summary: a consent-first software KVM written in Rust. One computer's keyboard and mouse
> control another over the LAN (no cloud, no account) or over the internet through a signaling server
> you host. Screen sharing is optional and off by default. The interface and docs are in Brazilian
> Portuguese.*

**Compilação de teste, sem versão pública.** Linux e macOS já trocaram os papéis
[no mesmo Wi-Fi](reports/lan-dupla.md), com teclado, mouse e imagem simulados.
A validação com periféricos físicos continua [pendente](DEPENDENCIA-TECNICA.md).
Consulte o [roadmap](ROADMAP.md), o [estado de cada recurso](docs/estado.md)
e a [decisão de entrega](reports/decisao-final.md).

## Como funciona

1. No computador que vai **receber**, abra o programa e fique visível na rede por dois minutos.
2. No computador que tem o teclado e o mouse, escolha **controlar** e selecione o outro. Na primeira
   vez, confira o mesmo número de segurança nas duas telas.
3. Quem recebe decide se permite teclado e mouse e, separadamente, a imagem de um monitor.
   A autorização vale só para aquela sessão.
4. Teste a **tecla de saída** (F8 ou outra que você escolher) antes de iniciar. Use-a para voltar
   ao controle local. O próprio computador que controla toma essa decisão antes de enviar qualquer
   pacote, inclusive quando a conexão cai ou o outro computador trava.

Para uma demonstração segura, siga o [roteiro em uma VM](docs/operacao.md). Para preparar uma
bancada, consulte a [compatibilidade](docs/compatibilidade.md), a [instalação](docs/instalar.md)
e as [permissões](docs/permissoes.md). Há guias para [rede local](docs/suporte-lan.md),
[internet](docs/suporte-online.md) e [retorno de tela](docs/video.md).

## O que ele não faz, de propósito

Não captura fora de uma sessão visível, não grava entrada nem tela, não envia telemetria, não acessa
computador sem uma pessoa presente para aprovar e não contorna telas protegidas do sistema. Também
não tem áudio, área de transferência, transferência de arquivos nem terminal.

## Arquitetura em uma tela

| Parte | Onde | Responsabilidade |
|---|---|---|
| Protocolo | `crates/wire` | Pacotes binários pequenos, com limites e versão |
| Sessão | `crates/session` | Máquina de estados pura: quem pode, quando, e por que terminou |
| Fluxo de entrada | `crates/input-flow` | Cliques e arrastes na posição certa mesmo com perda e reordenação |
| Teclas | `crates/input-map` | Teclas físicas HID nos três sistemas, com ABNT2, ISO e ANSI |
| Saída física | `crates/guard` | Tecla de saída e supervisão, sem depender de rede ou interface |
| Recepção | `crates/receiver` | Aplica o autorizado e solta tudo o que pressionou |
| Contratos de sistema | `crates/platform` | O que cada adaptador precisa oferecer |
| Processo de entrada | `crates/{agent,ipc}` | Processo mínimo, um por sessão, que captura e aplica. O painel só repassa pacotes prontos |
| Identidade e negociação | `crates/{identity,pairing,signaling-protocol}` | Chave da instalação, número de segurança e envelopes assinados |
| Conexão | `crates/{transport,net}` | ICE, DTLS e SCTP presos à rede escolhida, com repetição própria das transições |
| Rede local | `crates/{discovery,lan-signaling}` | Anúncio por mDNS e contato direto, sem servidor |
| Internet | `apps/signal`, `crates/online` | Convites assinados, renovação da autorização e credenciais temporárias de relay |
| Imagem | `crates/media`, `crates/media-*`, `apps/imagem-linux` | Escolha da fonte, codecs nativos, adaptação à rede e decodificação |
| Motor do aplicativo | `crates/engine` | Liga rede, pareamento e sessão, em uma thread própria. A interface só pede e mostra |
| Interface | `crates/ui`, `apps/desktop` | Telas para teclado, mouse e leitor de tela, e o programa `kluser-kvm` |
| Ensaios | `crates/{lab,workbench}`, `apps/lab-window` | Computadores simulados, rede ruim e a janela para ensaios com dispositivos reais |

O núcleo (as sete primeiras linhas) não tem `unsafe`, não conhece interface gráfica nem rede, e é
testado com dispositivos simulados. Um teste de arquitetura impede que isso mude por acidente.

## Desenvolver

Prepare as [dependências da plataforma](docs/build.md) antes de compilar. No Linux, isso inclui
as bibliotecas de desenvolvimento do GStreamer.

```bash
rustup toolchain install
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python3 -B ci/evidencias.py
```

Veja [`CONTRIBUTING.md`](CONTRIBUTING.md) para o fluxo de contribuição e
[`SECURITY.md`](SECURITY.md) para relatar uma vulnerabilidade em particular.

## Licença

À sua escolha, [MIT](LICENSE-MIT) ou [Apache-2.0](LICENSE). Contribuições são aceitas nos mesmos
termos.
