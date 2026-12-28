# Imagem da tela no macOS: evidências

O que o crate `kkvm-media-macos` faz para mostrar a tela e para abrir a que vem de outro computador, com o que
foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Runner `macos-26` do GitHub | macOS 26.7.3 (25G342), Apple M1 virtual, 3 processadores | Testes, ensaios e medidas, em máquina virtual descartável. A tela é virtual. A placa de vídeo é a do computador que a hospeda, dividida com outras máquinas. |
| Mac mini M1, sessão real | macOS 27.2 | Nada. Não medido, máquina ocupada: carga média entre 62 e 184. A captura não foi tentada nele. |

De onde vem cada evidência:

- **teste**: `cargo test -p kkvm-media-macos`. As decisões, com o sistema simulado, no Linux, no Windows e no
  macOS. No macOS, também o codificador e o decodificador de verdade, com imagens sintéticas.
- **captura direta**: testes que capturam a tela sem o seletor. Só existem em `#[cfg(test)]`, e só agem em um
  computador descartável do CI.
- **ensaio**: `examples/imagem`, com `--release`, dentro de um `.app` sem permissão nenhuma e com o seletor do
  sistema. Um programa provisório, já retirado, apertou os botões no lugar da pessoa.
- **medição**: programas avulsos, já retirados, que só observaram como o macOS se comporta.

No CI, os testes e os ensaios estão na execução 52086523956. As medições estão em 52066401815, 52067596379 e
52069832174. O GitHub apaga esses registros depois de alguns meses.

**Nenhuma pessoa escolheu a tela, nenhum monitor físico foi capturado e nenhum tempo daqui vale para um Mac de
verdade.**

## Critérios

### Mostrar

| Critério | Situação | Evidência |
| --- | --- | --- |
| Cancelar no seletor mantém a tela privada | comprovado no runner | ensaio `tela`, uma vez com o botão e outra com Esc: `Cancelled` |
| Desistir com o seletor aberto não captura nada, nem se alguém escolher depois | comprovado no runner | ensaio `desistir`; captura direta, com uma escolha depois do fim |
| Escolher outra fonte, retirar ou apagar o monitor encerra, sem trocar nem voltar sozinho | comprovado com tela virtual | captura direta, com uma segunda escolha; ensaio `tela`, com a tela retirada e com a tela dormindo: `SourceGone` |
| Um monitor que muda de lugar, de resolução, de escala ou de proporção continua, e o lugar novo é dito antes da imagem | comprovado com tela virtual | ensaio `tela`; a ordem, em teste |
| Retina usa os pixels de verdade | comprovado com tela virtual | ensaio `cena`: 800 × 600 pontos em 1600 × 1200 |
| O ponteiro aparece na imagem | comprovado no runner | captura direta |
| O indicador do sistema acende e apaga com a captura | comprovado no runner | ensaio `cena` |
| Abrir e fechar 50 vezes não deixa sobra | comprovado no runner | ensaio `repetir`: threads, arquivos, portas e memória como no começo |
| Recomeçar antes de a captura anterior parar funciona, e o fim dela não atinge a nova | comprovado no runner | ensaio `trocar` |
| Uma rede parada por 2 s não acumula quadros | comprovado no runner | teste, e ensaio `cena` |
| Sem monitor, responde `NoMonitor` sem abrir o seletor | não verificado | Precisa de um Mac sem monitor. |
| Permissão negada responde `Denied` | comprovado só em teste | Com o seletor, o macOS 26 não pede permissão nenhuma. |

### Comprimir e abrir

| Critério | Situação | Evidência |
| --- | --- | --- |
| H.264 High até o nível 4.2, com SPS e PPS antes de cada quadro inteiro, sem quadros B | comprovado no runner | teste, em cinco tamanhos, com o codificador de baixa latência e com o comum |
| Quadro inteiro só quando pedido, ou com outro tamanho | comprovado no runner | teste, e ensaio `cena` |
| Cada quadro dá a sua imagem antes de o seguinte entrar | comprovado no runner | teste com os arquivos de `fixtures/video`, quadro a quadro |
| Um quadro perdido ou estragado se recupera com um quadro inteiro | comprovado no runner | teste com um quadro estragado, e ensaio `cena` com um perdido |
| As cores e o tamanho voltam certos | comprovado no runner | a cena de ensaio é lida em cada imagem, com tolerância de 14 em 255 |
| Outra taxa de bits não recomeça o vídeo | comprovado no runner | teste |

## Tempos

No runner, com `--release` e uma imagem diferente a cada quadro. Cada célula tem a mediana e os percentis 95 e
99, em milissegundos.

| Trecho | 1080p a 60 | 720p a 30 |
| --- | --- | --- |
| Comprimir uma imagem em que tudo se move (`medir`) | 22,9 / 59,4 / 89,4 | 7,8 / 15,1 / 28,3 |
| Abrir o quadro dela (`medir`) | 4,2 / 10,9 / 19,3 | 3,5 / 13,1 / 22,9 |
| Da tela ao quadro comprimido (`cena`) | 11,7 / 18,8 / 39,7 | 19,6 / 32,0 / 112,6 |
| Do quadro à imagem aberta (`cena`) | 3,3 / 5,2 / 8,5 | 2,8 / 7,8 / 24,7 |
| Da janela à imagem aberta (`cena`) | 19,7 / 30,2 / 51,3 | 34,3 / 56,6 / 178,9 |

| Gasto | 1080p a 60 | 720p a 30 |
| --- | --- | --- |
| Quadros por segundo, em `medir` e em `cena` | 59,7 e 59,2 | 29,9 e 29,2 |
| Rede, em `medir` e em `cena` | 7,5 e 0,2 Mbit/s | 2,0 e 0,1 Mbit/s |
| Processador em `medir`: programa, serviço que comprime e serviço que abre | 12%, 11% e 0% de um núcleo | 4%, 5% e 0% |
| Processador em `cena`, idem | 19%, 8% e 0% | 13%, 7% e 0% |

- **Nada disto vale para um Mac de verdade.** A placa é a do computador que hospeda o runner, e o tempo varia com
  o que mais ela faz: em cinco execuções, a mediana da compressão em 1080p foi de 17 a 28 ms.
- `medir` não captura. `cena` captura uma janela simples que muda 120 vezes por segundo, e o programa gasta também
  para desenhá-la e conferir cada imagem.
- A 30 por segundo, boa parte do tempo é a imagem mais nova à espera da vez.
- O primeiro quadro demora mais, às vezes 0,5 s, enquanto o sistema abre o codificador.
- Em 1080p a 60, na mesma medição, o codificador comum da placa levou 12,7 / 20,0 / 22,7 ms, e o de software,
  171 / 204 / 214 ms. O de software serve para não ficar sem imagem, mas o atraso se nota.
- Depois de 2 s de rede parada, saíram os dois quadros que já tinham a vez, e o seguinte tinha 47 ms.
- Depois de um quadro perdido, a imagem voltou em 37 ms.
- Uso da placa: não medido. O runner não o informa.

## Cópias

| Caminho | Cópias dos pixels ou do quadro |
| --- | --- |
| Da captura ao codificador | nenhuma: o codificador lê a superfície que a captura entregou |
| Do codificador à conexão | duas, do quadro já comprimido: uns 15 KB a 7 Mbit/s |
| Da conexão ao decodificador | uma, do mesmo quadro |
| Do decodificador à janela | nenhuma: os planos são emprestados enquanto a imagem vive |

O tamanho e a cor da captura já saem do sistema como o codificador os quer (`420v`, BT.709).

## Captura e seletor

- O seletor é o do sistema, só com monitores e sem trocar a escolha no meio. Uma segunda escolha encerra.
- **O macOS não deixa um programa fechar o seletor.** Ao desistir com ele aberto, ninguém mais ouve a
  resposta, e nada é capturado. Mas ele continua na tela até a pessoa cancelar ou escolher, e a interface
  deveria dizer isso. A API não tem como fechá-lo. Foi tentado, sem efeito: desativar o seletor, retirar quem o
  ouve, limitar a zero as capturas, não permitir nenhum tipo de conteúdo, pedir de novo, ativar ou esconder o
  programa, pôr uma janela nossa na frente e até terminar o programa.
- Encerrar para a captura e espera por ela, também na thread da interface. No ensaio levou de 7 a 41 ms,
  e em 50 vezes seguidas a mediana foi 9 ms e o máximo, 62 ms. Se o sistema não responde, ela desiste em até 2 s.
- Enquanto a tela é mostrada, ela não apaga por falta de uso, porque isso encerraria a captura. O pedido
  aparece em `pmset -g assertions` como “Mostrando a tela a outro computador” e some no fim.
- O lugar do monitor vem em cada imagem, e só vale se algum monitor aceso ocupa exatamente esse lugar. Durante
  uma mudança ele passa por “não se sabe”, por alguns milissegundos.
- Com a sessão bloqueada a captura continua, e mostra a tela de bloqueio.

## Compressão e abertura

- O codificador é o de baixa latência (`com.apple.videotoolbox.videoencoder.h264.rtvc`), sempre da placa. Se o
  computador não o tem, vale o comum. No runner, os dois existem e os dois passam no mesmo teste.
- O SPS do primeiro diz `max_num_reorder_frames = 0`, a faixa de 16 a 235 e BT.709. O do comum não diz quantos
  quadros podem ser reordenados, embora não reordene nenhum. Um decodificador que segura quadros por isso
  atrasaria a imagem.
- Níveis: 4.2 em 1080p a 60, 3.1 em 720p a 30 e em 360p a 60.
- Para caber na taxa, o codificador às vezes pula um quadro. A vez dele volta, com o pedido de quadro inteiro se
  houver.
- Um quadro que falta não faz o decodificador falhar: ele disfarça. Quem nota a falta é a conexão.
- `fixtures/video/macos.h264` saiu do codificador de baixa latência da placa do runner, com 12 quadros de
  640 × 360 e quadros inteiros só no 1 e no 7. Para refazê-lo:
  `KKVM_AMOSTRA=<arquivo> cargo test -p kkvm-media-macos -- --ignored gravar_amostra`.

## Decisões

- O seletor existe a partir do macOS 14. Antes disso o computador só assiste. Um programa com este crate não abre
  em versões anteriores à 13.1.
- A captura pede imagens com dois terços do intervalo entre quadros. Com o intervalo inteiro, o sistema pula a
  imagem que chega um pouco antes da hora.
- Depois de uma mudança, uma imagem do tamanho antigo é descartada: a proporção dela pode estar errada.
- Um codificador que falha a menos de 1 s de aberto encerra. Mais tarde, outro é aberto.
- Sem imagem nenhuma 5 s depois da escolha, a captura falhou.
- A pessoa que para a captura pelo sistema a cancelou: `Cancelled`.

## Como o macOS se comporta

Fatos medidos no 26.7.3 que explicam o código:

- O seletor funciona, e a captura também, em um programa sem permissão de Gravação de Tela.
- Quem desenha o seletor é o Centro de Controle. Ele sobrevive ao programa que o pediu, e a escolha vai para o
  próximo pedido, se houver um.
- Com `maximumStreamCount` em 1, o seletor não abre enquanto a captura anterior não para.
- Com a tela parada, o sistema avisa que nada mudou, sem mandar imagem.
- Cada imagem diz o lugar do monitor. O filtro da escolha também tem um retângulo, mas não nas coordenadas da
  mesa.
- Com quatro superfícies, segurar três ainda funciona. Com três, a captura para.
- Uma tela que dorme ou some encerra a captura com o erro -3815. Ela não volta ao acordar.
- Parar uma captura que ainda está começando é recusado com o erro -3808.
- O codificador de baixa latência não responde se é da placa. Proibir a placa faz a abertura dele falhar.
- Um quadro de lixo devolve o erro -12909, e os seguintes também, até um quadro inteiro.

## Não verificado, e como verificar

Tudo aqui precisa de uma pessoa diante de um Mac com macOS 14 ou superior. Cada ensaio abre o seletor do sistema,
espera a escolha de um monitor e termina com `CERTO` ou com o motivo. Se o macOS pedir a permissão de Gravação de
Tela para o Terminal, recuse e anote: com o seletor ela não deveria ser necessária.

1. **Tempos.** Sem outros trabalhos no Mac (confira com `uptime`), rode
   `cargo test --release -p kkvm-media-macos -- --ignored --nocapture medir`. Esperado: “placa” nos dois casos, 60
   e 30 quadros por segundo. Depois rode
   `cargo run --release -p kkvm-media-macos --example imagem -- cena 60`, com o ponteiro parado na barra de menus.
   Esperado: `CERTO`, e o ponto roxo da barra de menus apagado no fim.
2. **Placa.** Em um Mac de verdade, o passo anterior mostra também o uso da placa por todos os programas. O motor
   de vídeo não entra nessa conta. Para ele, compare a energia com e sem o ensaio:
   `sudo powermetrics --samplers cpu_power,gpu_power -i 1000 -n 20`.
3. **Monitores físicos.** Com uma tela Retina e um monitor externo, rode
   `cargo run --release -p kkvm-media-macos --example imagem -- tela 120` e escolha o externo. Mude a resolução
   dele, gire-o, mude-o de lado em Ajustes do Sistema > Telas e desligue o cabo. Esperado: “lugar conhecido: true”
   depois de cada mudança e, no fim, `encerrado, SourceGone`.
4. **Parar pelo sistema.** Rode `tela 60` e pare o compartilhamento pelo item da barra de menus do macOS. Esperado:
   `encerrado, Cancelled`. Se vier `Failed`, o código do erro é outro, e `capture::reason` precisa dele.
5. **Desistir com o seletor aberto.** Rode `desistir` e siga o que ele pede. Esperado: `CERTO`, sem o ponto roxo.
6. **Tampa, bloqueio e suspensão.** Rode `tela 120` e, em cada vez, feche a tampa, bloqueie com Ctrl+Cmd+Q e
   suspenda. Esperado: fechar e suspender encerram, e bloquear mostra a tela de bloqueio.
7. **Sem monitor.** Em um Mac mini sem monitor, acessado por outro computador, rode `tela 5`. Esperado:
   `encerrado, NoMonitor`, sem seletor. Alguns Macs fingem ter um monitor: nesse caso o seletor abre.
8. **Uso longo.** Com um vídeo tocando na tela, rode `tela 7200`. Esperado: no fim, até uns 30 MB de memória a
   mais que no começo. É o que o próprio ensaio guarda das medidas.
9. **Outras versões e processadores.** Repita os passos 1, 3 e 4 no macOS 14, 15 e 27, e em um Mac com processador
   Intel. Nele o codificador de baixa latência pode não existir, e o nome mostrado será outro.
10. **Entre dois computadores.** O atraso da captura à janela do outro só pode ser medido com os dois ligados.

## Repetir os ensaios

```bash
cargo test -p kkvm-media-macos
cargo test --release -p kkvm-media-macos -- --ignored --nocapture medir
cargo run --release -p kkvm-media-macos --example imagem -- cena 20
cargo run --release -p kkvm-media-macos --example imagem -- repetir 10
```

O primeiro não olha a tela, a não ser em um computador descartável do CI. Os dois últimos só a olham depois da
escolha no seletor. Nenhum guarda imagens.
