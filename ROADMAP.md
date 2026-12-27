# Roadmap

**Desenvolvimento pausado em 27 de dezembro de 2026.** Esta página diz onde o projeto parou, o que falta e
por onde retomar. O que já foi comprovado, em qual sistema e com qual evidência, está em
[`docs/estado.md`](docs/estado.md).

## Onde parou

A `main` tem o programa para macOS e Windows: descoberta na rede local, pareamento, sessão, captura e aplicação
de teclado e mouse, tecla de saída, telas e visor da imagem. Tem também o sinalizador do modo online e o cliente
dele, ainda sem ligação com o programa. Tudo foi testado com teclado, mouse e imagem simulados.

**Ninguém usou o programa ainda entre dois computadores de verdade**, e a janela nunca foi aberta em um monitor.
Esse é o primeiro passo ao retomar, antes de qualquer função nova.

## Trabalho começado, fora da `main`

Está tudo em commit e publicado no GitHub, um ramo por assunto. **Não apague estes ramos antes de juntá-los:** o
código deles não está na `main`.

| Ramo | Commit | O que tem | O que falta para entrar |
|---|---|---|---|
| `feat/adaptador-linux` (#6) | `2e64a2b` | Teclado e mouse em X11 e Wayland | CI verde no último commit, e corrigir a descrição do PR: `LocalSink` ganhou `stop` |
| `feat/imagem-macos` (#17) | `2fa220e` | Captura, compressão e decodificação da tela no macOS | CI verde no último commit |
| `feat/internet` (#20) | `3639455` | Conexão direta ou por relay entre redes diferentes | CI verde, que o macOS nunca teve neste ramo, e `reports/wan-sim.md` |
| `feat/adaptacao` (#21) | `93169bd` | A imagem piora ou para quando a rede encolhe, e o teclado passa na frente | CI verde, `reports/congestionamento.md` e as páginas `docs/video.md` e `docs/adr/rtc.md` |
| `feat/imagem-windows` (#22) | `907df22` | Captura, compressão e decodificação da tela no Windows | CI verde, um teste que trava em `--release` e as lacunas marcadas com `§` em `reports/video-win.md` |
| `feat/imagem-linux` | `b207ca2` | Esboço da captura de tela no Linux | **Não compila.** Faltam o portal, a abertura, a exibição e os testes |

Para abrir um deles:

```bash
git fetch origin
git switch feat/adaptador-linux
```

Se um ramo com PR for apagado por engano, `git fetch origin pull/6/head`, com o número do PR, traz o código de
volta. O `feat/imagem-linux` não tem PR, então o ramo é a única cópia publicada.

Os ramos de ensaio não entram na `main`, mas cinco guardam código que só existe neles:

- `test/ensaio-imagem-macos` (`5489e60`): o programa que aperta o seletor do sistema sozinho e a tela virtual, em
  `crates/media-macos/tests/sonda`.
- `test/ensaio-imagem-windows` (`56d3029`), `-b` (`87d8e5f`), `-c` (`11766a5`) e `-d` (`70d7e4d`): ensaios extras do
  Windows e a lista de defeitos postos de propósito.

## O que falta

Os códigos entre parênteses são os das tarefas do plano.

### 1. Controle na rede local

- [ ] Usar o programa entre dois computadores de verdade, primeiro macOS e Linux, nos dois sentidos e com a
      internet desligada: `reports/m1-lan.md` (N08).
- [ ] Repetir nos três sistemas: `reports/lan-matrix.csv` e `docs/suporte-lan.md` (N09).
- [ ] Medir a descoberta na rede em 30 tentativas; a meta é 95% delas em até 3 segundos (L01).
- [ ] Conferir com teclado, mouse e trackpad físicos o que só foi testado com entrada simulada (N01 a N07).
- [ ] Testar no Linux o GNOME, um teclado tirado da tomada e um monitor de verdade (N03, N04, N07).
- [ ] Testar o cofre de senhas de cada sistema, com `crates/identity/examples/cofre.rs` (S01).
- [ ] Escrever `docs/permissoes.md`, com a permissão nova do macOS 27.3 (F06).
- [ ] Escrever `docs/build.md`, com a receita do Windows, o tamanho e o tempo de compilação (F02, F05).
- [ ] Pedir ao Windows um relógio de 1 ms durante a sessão (Q01).

### 2. Retorno de tela

- [ ] Terminar a captura e os codificadores dos três sistemas (V02, V03, V04).
- [ ] Ligar cada um ao programa: hoje `apps/desktop` não preenche `Config.studio`, então ninguém consegue
      compartilhar a tela.
- [ ] Incluir `kkvm-media-macos` e `kkvm-media-windows` no lint de cada sistema, no CI.
- [ ] Conferir que cada sistema abre o vídeo dos outros dois.
- [ ] Terminar a adaptação à rede (V07).
- [ ] Medir da captura até a tela em dois computadores, sem internet: `reports/m2-video-lan.md` (V06).
- [ ] Matriz de vídeo e ensaio prolongado: `reports/matriz-final.csv` e `reports/benchmark-video.md` (Q04).

### 3. Pela internet

- [ ] Ligar a conexão ao motor e às telas: endereço do servidor, código de entrada, escolha entre direta e só por
      relay, e o aviso de qual caminho está em uso (W05).
- [ ] Renovar a autorização a cada 15 segundos e encerrar em até 45 sem renovação (W05).
- [ ] Implantar um sinalizador real em uma única rota, com a volta atrás ensaiada antes: `ops/deploy-signal.md` e
      `reports/piloto-online.md` (W06).
- [ ] Testar com um relay contratado e duas redes independentes: `reports/wan-matrix.csv` e
      `docs/suporte-online.md` (W07).

### 4. Qualidade

- [ ] Medir a entrada em computadores reais: `reports/benchmark-input.md` (Q01).
- [ ] Travar interface, processo de entrada e rede, ao menos cem vezes: `reports/recuperacao.md` (Q02).
- [ ] Revisar segurança e privacidade com a conexão online e a imagem ligadas: `reports/revisao-seguranca.md` (Q03).

### 5. Entrega

- [ ] Instaladores, ícone e avisos de terceiros, inclusive os das fontes embutidas: `docs/instalar.md` (R01).
- [ ] Versão candidata: `docs/compatibilidade.md` e `reports/instalacao-final.md` (R02).
- [ ] Demonstração final: `docs/operacao.md` e `reports/decisao-final.md` (R03).
- [ ] Publicar a primeira versão. O PR #2, da automação de versões, fica aberto até lá.

## Por onde retomar

1. Levar para a `main` os ramos da tabela, um por vez e nessa ordem. O `feat/adaptacao` conflita com
   `feat/imagem-macos` e `feat/internet` em cinco arquivos.
2. Abrir o programa em dois computadores e fazer o primeiro controle real (N08).
3. Só então ligar as capturas de tela ao programa.

Antes de mexer no código, leia [`CLAUDE.md`](CLAUDE.md): ele lista o que nunca pode mudar por conveniência.

## O que já se sabe e não está escrito em outro lugar

**Tela no macOS**
- No runner, em 1080p60, o codificador comum foi mais rápido que o de baixa latência que usamos: mediana de 12,7
  contra 18,7 ms. Compare os dois em um Mac de verdade antes de fixar a escolha.
- `crates/platform-macos/src/diagnosis.rs` exige Gravação de Tela para compartilhar, mas o seletor do sistema
  funcionou sem ela no macOS 26.7.3.

**Tela no Windows**
- `a_janela_que_some_e_notada` trava em `--release` até o prazo de 90 s. A causa não foi encontrada.
- De 60 defeitos postos de propósito, 37 foram testados e 4 passaram sem ser notados: `textura-presa`,
  `lugar-devolvido-cedo`, `chave-sem-pps` e `sem-paciencia-com-mudo`.
- Um seletor aberto cerca de 1 s depois de outro fechar às vezes volta vazio, e a pessoa precisa pedir de novo.

**Tela no Linux**
- Quando o ramo entrar, `cargo test --workspace` no Linux passará a exigir os pacotes de desenvolvimento do
  GStreamer.
- Comece pondo `kkvm-media-linux` em `[workspace.dependencies]`. Depois escreva `press` e `probe`, e então
  `portal`, `show` e `open`.

**Pela internet**
- O motor vai usar `Wire::offer_online`, `Wire::answer_online`, `Wire::route_kind` e `Wire::troubles`, de
  `crates/net`.
- Um relay que cai pode aparecer como `Down::Stalled`, e não só como `PathLost`. Mostre `troubles()` nos dois.
- Entre dois NAT, a rota direta abre mais devagar que a do relay, por uma causa ainda não confirmada.
- Ao juntar com `feat/adaptacao`, o teto de `limit_images` tem de valer também para o ritmo e a procura por banda.
- As bibliotecas de rede registram endereços por `tracing`. Não instale quem escute esses registros.
