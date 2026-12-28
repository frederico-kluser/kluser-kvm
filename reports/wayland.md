# Entrada no Wayland: evidências

O que o adaptador `kkvm-platform-linux` faz em uma sessão Wayland, com o que foi comprovado e o que
não foi. Ele só usa os portais do desktop: InputCapture para controlar, RemoteDesktop para receber e
GlobalShortcuts para a parada em quem recebe. Nada passa por `uinput`, `evdev`, administrador ou
XWayland.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| KDE Plasma sem tela, no runner `ubuntu-26.04` do GitHub | KWin e xdg-desktop-portal-kde 6.6.7, xdg-desktop-portal 1.21.1, libei 1.5.0 | Compositor e portais de verdade, em máquina virtual, sem placa de vídeo e sem dispositivo físico. |
| GNOME Shell 50.1 sem tela, em VM Ubuntu 26.04 arm64 | Mutter 50.1, xdg-desktop-portal-gnome 50.0, xdg-desktop-portal 1.21.1, libei 1.5.0 | Monitor virtual de 1280 × 720. Os dois pedidos de entrada passam pelo portal do GNOME. A acessibilidade opera os diálogos somente no barramento privado. |
| Portal e compositor simulados, no mesmo runner | Feitos para os testes, com `zbus` e `reis` | Como o adaptador reage a recusas, atrasos e quedas. Não prova nada sobre um compositor de verdade. |

**Todos os testes usaram máquinas virtuais, sem dispositivos físicos.**

No KDE sem tela, o teclado e o mouse “da pessoa” são outra sessão do portal. A permissão de controle
remoto é dada antes, pela tabela que o KDE documenta para máquinas sem ninguém na frente. O pedido de
captura aparece de verdade, e o teste o aceita com Enter. Cada teste sobe o próprio desktop, em
barramento e pastas só dele.

Para repetir em Ubuntu 26.04:

```bash
GITHUB_JOB=testes ci/dependencias-linux.sh
cargo test -p kkvm-platform-linux --test kwin --test wayland
```

## Comprovado no GNOME sem tela

O [teste dos portais](../crates/platform-linux/tests/gnome.rs) observa os pedidos de
InputCapture v1 e RemoteDesktop v2. O diagnóstico reconheceu os dois, sem afirmar que
já houvesse permissão. A bancada cancelou cada solicitação pendente. O backend do
portal recebeu dois fechamentos e o teste não recebeu entrada.

A seguir, a bancada aceitou dois novos pedidos nos seletores do próprio GNOME. Uma
sessão de RemoteDesktop fez o papel do teclado e do mouse da VM. A janela de
`apps/lab-window` recebeu o foco. O movimento pela altura central da tela até a
borda direita ativou a captura. Um movimento apenas horizontal desde o canto não
a ativou na preparação do ensaio. A tecla B chegou ao capturador e ficou fora da
janela. F8 encerrou a captura. A tecla A chegou à janela local e foi solta no
descarte do injetor. A mesma sessão de laboratório verificou o
[seletor de imagem](video-linux.md#seletor-do-gnome). Foram 20 sessões completas
em 20 tentativas, cada uma em um compositor recém-iniciado.

Para repetir, use uma conta comum em uma VM Ubuntu 26.04 descartável, com o serviço
de sistema do D-Bus e o logind em funcionamento. A instalação abaixo acrescenta os
componentes do GNOME à preparação da compilação no Linux.

```sh
GITHUB_JOB=testes ci/dependencias-linux.sh
sudo apt-get install --no-install-recommends gnome-shell xdg-desktop-portal-gnome \
  gnome-settings-daemon gsettings-desktop-schemas at-spi2-core python3-pyatspi \
  dbus-x11 libgl1-mesa-dri libegl1 fonts-dejavu-core
KKVM_VM_DESCARTAVEL=1 ci/gnome.sh
```

O [lançador](../ci/gnome.sh) cria um diretório de usuário temporário, outro barramento,
um compositor sem X11 e um serviço de mídia privado. A [automação dos seletores](../ci/gnome.py)
usa os nomes em inglês do GNOME 50. Os testes ficam fora da execução comum do Cargo.
O ensaio não verifica o atalho global de uma instalação aberta pelo menu nem um teclado USB.

## Comprovado no KDE Plasma sem tela

Os testes estão em `crates/platform-linux/tests/kwin.rs`.

| Afirmação | Teste |
| --- | --- |
| Os portais de verdade são reconhecidos sem perguntar nada, e o XWayland de verdade não passa por X11 | `portais_de_verdade_sao_reconhecidos` |
| Controlando, teclas, movimento, rolagem e botões saem na numeração comum e não chegam ao aplicativo daqui. A tecla de saída devolve tudo, e cruzar a borda de novo não recomeça nada | `a_captura_retem_tudo_e_a_saida_devolve` |
| Com dois monitores, só a borda de fora inicia o controle | `a_borda_entre_monitores_nao_captura` |
| Meta+Shift+Esc, o atalho do próprio KDE, encerra o controle, e o adaptador fica sabendo | `o_atalho_do_sistema_encerra` |
| Recebendo, chegam ao aplicativo: posição absoluta e relativa com fração, botões, arraste, rolagem, tecla morta (´ + a = á), maiúscula e repetição | `entrada_aplicada_chega_ao_aplicativo` |
| Dois processos de verdade, cada um em um Plasma, do começo pela borda até a saída, que solta em B a tecla mantida | `um_computador_controla_o_outro` |
| A tecla de saída devolve o teclado dentro do limite | `a_saida_e_rapida` |
| O portal não está no caminho da saída: com o barramento parado, o teclado volta do mesmo jeito | `a_saida_nao_depende_do_barramento` |
| A morte abrupta de quem controla devolve o teclado, e a de quem recebe solta a tecla aplicada | `morte_de_quem_controla_devolve_o_uso_local`, `morte_de_quem_recebe_solta_as_teclas` |
| A queda do compositor encerra os dois lados com aviso | `queda_do_compositor_encerra_os_dois_lados` |

## Comprovado só no simulador

Os testes estão em `crates/platform-linux/tests/wayland.rs`.

| Afirmação | Teste |
| --- | --- |
| Consultar só lê propriedades: nenhuma sessão é criada | `consultar_nao_abre_sessao_nem_pergunta` |
| Controlando, o processo só carrega as bibliotecas de qualquer programa em Rust, como a `libc` | `nenhuma_biblioteca_do_sistema_e_carregada` |
| Um portal que não responde atrasa o diagnóstico em 10 s, uma vez só | `portal_mudo_so_e_esperado_uma_vez` |
| Sem portal que sirva, a função fica indisponível com explicação, e nada cai para o X11 | `sem_portal_que_sirva_a_funcao_nao_existe_e_isso_e_explicado`, `sem_barramento_nada_cai_para_o_x11` |
| Em um GNOME anterior ao 49, ou que não diz a versão, controlar é recusado com o motivo. Receber continua permitido | `gnome_que_nao_devolve_sozinho_so_recebe` |
| `Engaged` só depois do aviso do portal e do começo do teclado e do ponteiro no fluxo, todos da mesma ativação | `so_comeca_quando_portal_e_fluxo_falam_da_mesma_ativacao`, `ativacao_pela_metade_nao_vale` |
| A tecla de saída já vale antes de a captura ficar ativa, e vence uma ativação que chega junto | `tecla_de_saida_vale_antes_de_a_captura_ficar_ativa`, `saida_vence_uma_ativacao_que_chega_junto` |
| `Deactivated`, `Disabled`, troca de monitores, sessão fechada, portal ou fluxo perdidos e dispositivo pausado ou removido encerram, sem retomar | `qualquer_fim_devolve_o_uso_local_e_nada_retoma`, `fim_enquanto_armada_tambem_e_avisado` |
| Recusa, concessão de um dispositivo só e barreira recusada não armam nada | `concessao_incompleta_nao_arma`, `recepcao_exige_teclado_e_ponteiro` |
| A barreira fica só na borda de fora, em cada monitor que chega até ela | `barreira_fica_so_na_borda_de_fora` |
| Mexer no mouse enquanto o outro computador responde não encerra | `entrada_durante_a_espera_nao_encerra` |
| Desistir fecha o diálogo do sistema. Desistir com as barreiras já ligadas também as desfaz pelo fluxo | `desistir_durante_o_dialogo_fecha_o_dialogo`, `desistir_no_meio_da_armacao_tambem_se_despede` |
| Bloqueio, troca de usuário e suspensão encerram captura, aplicação e observação | `bloqueio_troca_e_suspensao_encerram_tudo`, `com_a_sessao_ja_bloqueada_nada_comeca` |
| Nenhuma tela é pedida, e posição absoluta só é aceita dentro de uma região | `aplica_teclado_e_mouse_sem_pedir_tela`, `posicao_absoluta_so_dentro_de_uma_regiao`, `sem_posicao_absoluta_o_movimento_e_so_relativo` |
| Dispositivo que o compositor troca é esperado por 250 ms. Se levava uma tecla nossa, tudo termina | `dispositivo_que_volta_continua`, `dispositivo_que_leva_uma_tecla_encerra`, `dispositivo_que_some_de_vez_recusa_e_encerra` |
| Nenhum evento sai depois do fim, e uma soltura pedida ali devolve erro | `fim_do_outro_lado_interrompe_a_aplicacao`, `descartar_solta_tudo_e_se_despede` |
| O atalho global encerra em quem recebe, seja qual for a tecla de saída escolhida ali. Perdê-lo também encerra. Com ou sem ele, a parada garantida é o botão, e isso é dito | `atalho_global_para_o_controle`, `perder_o_atalho_encerra_o_controle`, `quem_recebe_para_pelo_atalho_global`, `sem_atalho_nao_ha_parada_fisica`, `sem_atalho_a_parada_e_pelo_botao` |

## Medidas

De uma execução no mesmo runner, sem otimização. Uma máquina virtual compartilhada não vale como
desempenho; os números servem para comparar com os limites. Com até cem amostras, o p99 é o próprio
máximo.

| De → até | Amostras | p50 | p99 | Máximo | Limite |
| --- | --- | --- | --- | --- | --- |
| KDE: tecla de saída → devolução pedida | 20 | 403 µs | 758 µs | 758 µs | |
| KDE: tecla de saída → tecla seguinte recebida pelo aplicativo daqui | 20 | 758 µs | 1,23 ms | 1,23 ms | 50 ms |
| KDE: morte de quem controla → tecla seguinte recebida pelo aplicativo daqui | 5 | 1,48 ms | 1,49 ms | 1,49 ms | |
| KDE: morte de quem recebe → soltura vista pelo aplicativo | 5 | 947 µs | 1,04 ms | 1,04 ms | |
| KDE sem captura, para comparar: tecla → aplicativo daqui | 100 | 176 µs | 1,19 ms | 1,19 ms | |
| Simulador: tecla de saída → pedido de devolução recebido pelo portal | 200 | 338 µs | 414 µs | 421 µs | 50 ms |
| Simulador: morte do processo → portal e compositor percebem | 4 | 464 µs | 526 µs | 526 µs | |

As medidas começam na entrada sintética, sem teclado USB, e as do KDE incluem o tempo da janela de
ensaio. Em nove execuções, o p99 da saída no KDE ficou entre 1,0 e 2,0 ms.

As do KDE rodam sem outros desktops ao lado. Em uma versão anterior, que ainda devolvia a entrada pelo
portal, três desktops desenhando ao mesmo tempo na mesma máquina deram valores isolados de 51 a 111 ms.
Com a versão atual, essa disputa não foi medida.

## Morte do processo

O sistema fecha os soquetes, e isso basta. No KDE, o portal percebe pelo barramento que o programa
sumiu e fecha a sessão dele. O compositor então devolve a entrada e solta o que foi aplicado. Diferente
do X11, nada fica para outro processo soltar.

## O que é preciso saber

- **O começo é pela borda.** O programa não pode tomar a entrada: a pessoa leva o ponteiro até a borda
  direita da área de trabalho. O diagnóstico informa `CrossEdge`.
- **A permissão é pedida toda vez**, quando o uso começa. Não há o que pedir antes nem concessão
  guardada, então `Unverified` é a resposta normal de um desktop que funciona.
- **A tecla de saída não é ensaiada pelo sistema**, porque a captura só existe depois da borda. Quem
  ensaia é a janela do programa.
- **Os atalhos do compositor vencem.** O diagnóstico informa `SystemShortcuts`.
- **O aviso do fim sai quando a devolução é pedida.** O compositor a cumpre logo depois, em cerca de
  1 ms no KDE testado, e o que for digitado nesse intervalo se perde.
- **Entre reter a entrada e o outro computador responder, a pessoa não vê nada acontecer.** A tecla de
  saída já vale nesse intervalo.
- **Uma tecla que já estava pressionada ao cruzar a borda não é percebida.** O diagnóstico informa
  `LocalStateUnknown`.
- **Em quem recebe, a parada garantida é o botão da janela.** O diagnóstico informa sempre
  `StopByButton`. O Wayland não deixa observar o teclado, e o que existe é um atalho global, que ajuda
  sem prometer. Pelas fontes do KWin 6.6.7 e do Mutter 50.1, os dois juntam todos os teclados em um só
  estado, com duas consequências:
  - Enquanto quem controla segura um modificador, o atalho não dispara: F8 daqui vira Shift+F8.
  - Se a tecla de saída de quem controla não é F8, um F8 dele chega aqui, dispara o atalho e encerra.
- **O atalho global só existe para um programa instalado**, com arquivo `.desktop` e aberto pelo menu. O
  KDE sem tela confirmou a recusa para um processo solto. A tecla sugerida é F8, e a pessoa pode
  trocá-la no pedido: o programa fica sabendo que o atalho disparou, não por qual tecla.
- **O KDE só oferece captura e controle remoto quando `XDG_CURRENT_DESKTOP` é `KDE`.**
- **O KDE não percebe quando o fluxo apenas fecha.** Pelas fontes, o compositor guarda uma cópia da
  ponta que entrega ao programa. O adaptador se despede pelo próprio fluxo, e é isso que devolve a
  entrada sem passar pelo portal.
- **Pelas fontes, o pedido `Disable` do portal do KDE liga a barreira em vez de desligá-la.** Por isso
  o adaptador não depende dele: despede-se primeiro, e fecha a sessão logo em seguida.
- **Com `REIS_DEBUG` no ambiente, a biblioteca do fluxo escreveria cada tecla na saída de erro.** O
  adaptador se recusa a funcionar assim, e quem abre o processo deve retirar a variável.
- **O caminho antigo, com um pedido por evento, não existe aqui.** GNOME e KDE entregam o fluxo desde
  as mesmas versões em que oferecem a captura.

## Lido nas fontes, sem execução

- Os portais de controlar e de receber existem desde o GNOME 45 e o KDE Plasma 6.1. O atalho global
  existe desde o GNOME 48 e, no KDE, desde antes do Plasma 6.1.
- No GNOME, sem compartilhar a tela, não há posição absoluta. O diagnóstico informaria `RelativeOnly`.
- Do GNOME 45 ao 48, a despedida pelo fluxo não devolve a entrada; o pedido ao portal e o fim da
  sessão, sim. Se o portal travasse, a tecla de saída não devolveria o teclado e o mouse. Desde o GNOME
  49, a despedida também devolve. Por isso o adaptador só controla a partir dele, e a versão vem de
  `ShellVersion`, em `org.gnome.Shell`.
- A versão 2 da captura, que chega com o KDE Plasma 6.7 e o GNOME 51. O simulador a exercita.
- Outros desktops, nas versões de desenvolvimento de dezembro de 2026: o Hyprland publica a captura e o
  atalho global, sem controle remoto. O COSMIC publica o controle remoto com o fluxo, sem captura. O
  portal dos compositores wlroots, como o Sway, publica um controle remoto só com ponteiro, que aqui
  conta como indisponível.

## Não verificado

- GNOME em hardware, outras versões do compositor e o atalho global da instalação pelo menu.
- Teclado, mouse e touchpad físicos, e telas com escala fracionada.
- O atalho global em um desktop de verdade.
- Bloqueio de tela, troca de usuário e suspensão com o logind de verdade.
- Troca de monitores durante o controle em um desktop de verdade.
- Uso longo e consumo de processador.

Para verificar em um KDE Plasma ou GNOME de verdade, com o programa instalado, aberto pelo menu, e uma
pessoa por perto:

1. Abra o diagnóstico. Controlar e receber devem aparecer como “o sistema não confirma”, com o portal
   e a versão dele. Em um GNOME anterior ao 49, controlar aparece como indisponível, com o motivo.
2. Controle outro computador: aceite o pedido e leve o ponteiro até a borda direita. No GNOME, ligue
   antes a chave que aparece no pedido. Digite, role com o mouse e com o touchpad e aperte a tecla de
   saída. O teclado e o ponteiro precisam voltar na hora.
3. Leve o ponteiro à borda direita outra vez. Nada pode recomeçar.
4. Recuse o pedido, e depois cancele pelo programa com o pedido na tela. Nos dois casos nada fica
   armado, e a janela do sistema some.
5. Durante o controle, ligue ou desligue um monitor, bloqueie a tela e suspenda a máquina. Tudo encerra
   e nada volta sozinho.
6. Encerre o processo da entrada pelo monitor do sistema, controlando e depois recebendo. O teclado
   precisa continuar normal, sem tecla presa.
7. Receba de outro computador, aceite o atalho da parada e aperte-o no teclado daqui. Repita recusando o
   atalho, e com Shift mantido no outro computador. Nos três casos a janela diz que a parada é pelo
   botão, e o botão encerra.
8. No GNOME, confira também se o ponteiro se move só de forma relativa e se as teclas aplicadas repetem.
