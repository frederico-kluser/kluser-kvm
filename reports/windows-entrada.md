# Entrada no Windows: evidências

O que o adaptador `kkvm-platform-windows` faz, com o que foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Runner `windows-2025` do GitHub | Windows Server 2025, compilação 26100, x64, com área de trabalho e um monitor de 1024x768 a 100% | Comportamento, em máquina virtual descartável. Os tempos dão só a ordem de grandeza: código sem otimização, em máquina compartilhada. |
| Runners de Linux e macOS do GitHub | os do CI | Só a parte pura: contas, tradução de teclas e contabilidade. |

**Toda a entrada foi simulada com `SendInput`. Nada desta página foi visto em um Windows 11, nem com
teclado e mouse de verdade.** O Windows Server 2025 tem o mesmo número de compilação do Windows 11
24H2, mas é outro produto. O que falta está em [Falta comprovar](#falta-comprovar), com o passo a passo.

Os ensaios fazem parte do `cargo test` normal. Como tomam o teclado e o mouse, só rodam nas máquinas
descartáveis do GitHub. Em qualquer outra, avisam que foram pulados.

**Resultado: 74 ensaios passam.** Outros 3 não rodam sozinhos: dois precisam de uma pessoa, e um é o papel do
segundo processo.

- **Repetição.** Para achar ensaio que dependa de sorte, todos os que usam teclado e mouse foram repetidos 23
  vezes: com os 4 processadores livres, com todos ocupados e com o dobro de threads ocupadas. Nenhum falhou
  (execução 52059613210).
- **Limites retirados.** Para saber se os ensaios pegam defeitos, cerca de 40 limites do adaptador foram
  retirados de propósito, em quatro execuções (52055078298, 52056050894, 52056657089 e 52056998394). Todos os
  ensaios esperados falharam. Três só na segunda tentativa: dois eram fracos e foram refeitos, e em um o
  limite retirado não era o que ele protege.

“Medido uma vez” marca o que veio de um reconhecimento no mesmo runner, antes do código. Esses programas
não ficaram no repositório (execuções 52037179334, 52038004820, 52038842487 e 52039734230). O GitHub apaga os
registros depois de alguns meses.

## O que foi comprovado

Captura:

| O que acontece | Ensaio |
| --- | --- |
| Teclas, cinco botões, movimento e rolagem chegam ao destino em ordem, e nada chega aos aplicativos | `tudo_e_visto_em_ordem_e_nada_chega_aos_aplicativos` |
| Funciona com outro programa em foco, porque quem captura não tem janela | `matar_o_processo_devolve_teclado_e_mouse` |
| O que o destino deixa passar chega inteiro aos aplicativos | `o_que_o_destino_deixa_passar_chega_inteiro` |
| Depois da tecla de saída, a tecla seguinte já é do aplicativo, e o que estava mantido não fica preso | `tecla_de_saida_devolve_o_uso_local_no_mesmo_evento` |
| A tecla de saída funciona mesmo com o gancho removido, também com Shift, Ctrl ou Alt | `tecla_de_saida_funciona_sem_o_gancho` |
| Tecla de saída sem um segundo caminho é recusada antes de começar | `tecla_de_saida_sem_segundo_caminho_e_recusada` |
| O ensaio da tecla só vale se o gancho a viu, e não prende o mouse | `ensaio_so_vale_pelo_gancho_e_nao_prende_o_mouse` |
| Devolver o uso local vale na hora, diga o destino o que disser | `devolver_vence_o_destino_e_a_tecla_de_saida_volta_a_ser_comum` |
| Tecla ou botão que já estava pressionado ao começar sobe para os aplicativos | `o_que_ja_estava_pressionado_sobe_aqui` |
| Cada movimento vira um aviso só, com o tamanho que teria aqui, a 125 e a 1000 Hz | `movimento_tem_uma_fonte_so_e_o_tamanho_do_local` |
| O movimento continua além da borda da tela, e vale também para quem informa posição | `deslocamento_passa_da_borda`, `dispositivo_absoluto_vira_deslocamento_entre_pontos` |
| Nenhuma memória é alocada por evento | os dois ensaios de ordem e de movimento, com um alocador que conta |
| AltGr e Shift com o bloco numérico não deixam modificador preso | `altgr_trafega_sozinho_e_nao_deixa_ctrl_preso`, `shift_com_o_bloco_numerico_nao_prende_o_shift` |
| O que o próprio programa aplica não conta como da pessoa, nem prova a tecla de saída | `entrada_do_proprio_programa_nao_e_da_pessoa` |
| Toque e caneta na tela, reconhecidos pela marca do Windows, continuam sendo uso local | `toque_e_caneta_na_tela_sao_uso_local` (com a marca simulada) |
| Destino lento, thread presa, gancho removido em silêncio e troca de área de trabalho encerram, sem retomar | `destino_lento_…`, `thread_presa_…`, `gancho_removido_…`, `outra_area_de_trabalho_encerra` |
| Bloqueio, troca de usuário e suspensão encerram | `bloqueio_troca_de_usuario_e_suspensao_encerram` (com os avisos mandados pelo ensaio) |
| Janela de administrador, na frente ou sob o ponteiro, encerra | `janela_com_mais_privilegio_encerra_a_captura` |
| Uma captura que demora demais para começar desiste e não deixa gancho para trás | `comeco_atrasado_desiste_sem_deixar_nada` |
| Win, Alt+Tab, Ctrl+Esc e Win+D não trocam a janela daqui | `atalhos_do_sistema_nao_agem_aqui` |

Aplicação:

| O que acontece | Ensaio |
| --- | --- |
| As 142 teclas do mapa que o Windows tem chegam como elas mesmas | `cada_tecla_do_mapa_chega_como_ela_mesma` |
| A janela de ensaio recebe letras, repetição, os dois Enter, Shift direito, Num Lock, Pause, cinco botões, arraste e roda fina | `janela_de_ensaio_recebe_teclado_mouse_e_roda` |
| Pause sobe com o código com que desceu, mesmo se o Ctrl subir antes | `pause_sobe_com_o_codigo_da_descida_mesmo_sem_o_ctrl` |
| Em ABNT2, as teclas produzem `ç/.ãá?Ç/?`, inclusive com AltGr | `abnt2_produz_os_caracteres_do_teclado` |
| Posição e deslocamento caem no pixel exato, mesmo com a aceleração do ponteiro ligada | `posicao_cai_no_pixel_certo`, `deslocamento_e_exato_em_qualquer_configuracao` |
| A conta da posição vale para outros tamanhos, com origem negativa e nos cantos | `todo_pixel_e_alcancado_inclusive_os_cantos` (só a conta) |
| Aceite parcial ou nenhum, simulado, vira erro | `aceite_parcial_ou_nenhum_nao_vira_sucesso` |
| Janela de administrador nunca vira falso sucesso, nem se chegar ou sair no meio de uma soltura | `janela_com_mais_privilegio_nao_vira_falso_sucesso` |
| No silêncio e na recusa, solta só o que aplicou | `quem_recebe_solta_so_o_que_pressionou`, `recusa_no_meio_limpa_so_o_que_foi_aplicado` |

Observação, diagnóstico e processo:

| O que acontece | Ensaio |
| --- | --- |
| O que os programas aplicam não conta como teclado físico | `so_o_dedo_conta_e_uma_vez_por_transicao` (o “dedo” é uma marca de ensaio) |
| Nem o bloco numérico aplicado com Shift, que o Windows entrega em parte sem a marca de sintético | `bloco_numerico_aplicado_com_shift_nao_parece_um_dedo` |
| Uma tecla consumida por quem recebe não chega aos aplicativos pela metade | `tecla_consumida_nao_chega_ao_aplicativo` |
| Sem o gancho, ou em outra área de trabalho, quem recebe é avisado e encerra | `sem_o_gancho_a_sessao_termina`, `outra_area_de_trabalho_encerra_quem_recebe` |
| Consultar o diagnóstico não aplica nada nem troca de janela | `diagnostico_nao_tem_efeito_colateral` |
| Em um processo sem área de trabalho, como um serviço, nada começa | `processo_sem_area_de_trabalho_nao_comeca_nada` |
| Morto o processo, teclado e mouse voltam na tecla seguinte | `matar_o_processo_devolve_teclado_e_mouse` |
| O que ele tinha aplicado **continua pressionado** até outro processo soltar | `o_que_o_processo_morto_segurava_outro_precisa_soltar` |

## Tempos

Medidos nas 23 rodadas acima, com código sem otimização. Cada faixa vai da melhor à pior rodada. Não dizem
quanto um computador de verdade leva, e a rede não entra em nenhum deles.

| O que foi medido | Mediana | p99 | Máximo |
| --- | --- | --- | --- |
| Movimento a 1000 Hz, do envio até o destino da captura | 18–25 µs | 43–84 µs | 86–2307 µs |
| O mesmo, do envio até `SendInput` voltar | 73–129 µs | 149–323 µs | 277–8507 µs |
| Movimento a 125 Hz, do envio até o destino da captura | 23–43 µs | 50–86 µs | 62–192 µs |
| Aplicar uma tecla, com um gancho ativo | 28–47 µs | 44–254 µs | 111–707 µs |
| Mover o ponteiro, com a aceleração de fábrica | 137–162 µs | 196–474 µs | 271–2538 µs |
| Da tecla de saída até a tecla seguinte chegar a um aplicativo | 1,3–1,8 ms | 1,8–2,0 ms | 1,8–2,3 ms |

| O que acontece | Percebido em |
| --- | --- |
| Gancho de teclado removido em silêncio, com o mouse em uso | 75–134 ms |
| Gancho de mouse removido em silêncio, com o mouse em uso | 5–15 ms |
| Troca de área de trabalho | 8–45 ms |
| Thread dos ganchos presa por 700 ms | 261–402 ms depois da tecla |

Morto o processo, a primeira tecla chegou a um aplicativo em 1,1 a 1,7 ms. O movimento capturado diferiu em no
máximo 2 pixels do que o ponteiro andaria aqui, por arredondamento.

## O movimento sai do gancho, e não do Raw Input

A Microsoft [recomenda](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc) o Raw
Input no lugar dos ganchos na maioria dos casos. Para o movimento ele não serve aqui. Medido uma vez, com
outro programa em foco e 1000 movimentos aplicados:

| Ritmo | Chamadas do gancho | Avisos do Raw Input |
| --- | --- | --- |
| 125 por segundo | 1000 | 1000 |
| 1000 por segundo | 1000 | 126 |
| sem pausa | 1000 | 12 |

A soma dos avisos é exata, mas eles chegam juntos, no máximo cerca de 125 por segundo. É de propósito: em
2023 a Microsoft [passou a juntar](https://blogs.windows.com/windowsdeveloper/2023/05/26/delivering-delightful-performance-for-more-than-one-billion-users-worldwide/)
os avisos de quem lê o mouse sem estar em foco. Um mouse de 1000 Hz perderia o ritmo no outro computador.

O gancho informa para onde o ponteiro iria. Com o movimento consumido o ponteiro fica parado, e a
diferença é o deslocamento. Duas propriedades foram medidas, e a
[documentação](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-msllhookstruct) não
as promete:

- a borda não limita: com o ponteiro em (0, 0), mover (-50, -30) informou (-73, -43);
- a velocidade e a aceleração que a pessoa escolheu já estão incluídas: 10, 50 e 200 unidades viraram 11,
  113 e 516 pixels, e com a aceleração desligada saíram exatas.

O Raw Input fica ligado só como testemunha. Ele acusa um gancho que deixou de ser chamado e diz se o
dispositivo informa posição em vez de deslocamento. Nunca move nada, então não há movimento dobrado.

## Quando o gancho atrasa

O Windows esperou cerca de 300 ms por resposta e entregou o evento aos aplicativos. Depois de uns 5 s
com a thread presa, passou a pular o gancho, e voltou a chamá-lo quando ela respondeu (medido uma vez).
A documentação diz que ele é removido em silêncio. O adaptador trata os dois casos do mesmo jeito:

- um evento que passou de 200 ms, somando a fila e a resposta, encerra a captura com `Lost`;
- a cada 250 ms, se houve atividade que um gancho não viu, ele recebe um evento inofensivo. Se não o vir,
  a captura encerra;
- sem atividade não há conferência, porque ela adiaria o bloqueio automático de tela;
- nada é reinstalado sozinho.

Se os aplicativos viram a tecla descer por causa da demora, eles também a veem subir.

## Janelas de administrador

O programa nunca pede para rodar como administrador, e o Windows protege as janelas de quem roda assim.
Medido com um processo comum diante de uma delas:

| Onde ela está | O que a captura vê | O que a aplicação consegue |
| --- | --- | --- |
| Em primeiro plano | nada: nem ganchos, nem Raw Input, nem a tecla reservada | nada, embora `SendInput` diga que aceitou |
| Só sob o ponteiro | movimento e roda, mas não os cliques | movimento e roda; o clique é descartado, embora o botão apareça como pressionado |

Nos dois casos a captura encerra com `Partial`, já na primeira tecla ou no primeiro movimento, e a aplicação
devolve `Rejected`. Só escapa um clique que venha antes de tudo: ele age aqui e, como traz a janela para a
frente, também encerra. Quem recebe encerra quando uma dessas janelas vem para a frente, porque deixa de ver
o teclado físico.

Quem responde se a janela tem mais privilégio é o próprio Windows. Ele recusa mensagens para ela com o erro 5
([documentação](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postmessagew)), e o
adaptador envia uma com nome só dele, à qual ninguém reage. Consultar o outro processo seria mais frágil: um
programa comum pode não ter acesso a ele.

## O que quem usa este crate precisa saber

1. **O processo não pode ter interface.** Se ele registrar o teclado no Raw Input, como fazem as bibliotecas
   de janelas, e tiver uma janela em foco, o Windows deixa de chamar o gancho de teclado dele (medido uma vez).
2. **Morto o processo, alguém precisa soltar as teclas.** Outro processo consegue. Com uma janela de
   administrador na frente, a soltura devolve `Rejected` e precisa ser **repetida** até dar certo.
3. Depois da morte, `held_locally` responde `None`: não há como saber se é a pessoa que segura a tecla.
4. Com uma janela de administrador na frente, nem a captura nem a aplicação começam (`Partial`).
5. Abrir o Gerenciador de Tarefas em quem recebe pode encerrar a sessão, pelo mesmo motivo.
6. Depois de `Lost`, chame `stop()` antes de um novo `start()`. Uma segunda captura no processo, ou uma
   thread ainda presa, devolve `Busy`.
7. `release()` é imediato. `stop()` espera até 2 s pela soltura do que está pressionado, e mais 2 s se a
   thread estiver presa.
8. Tecla de saída: prefira as de função. Modificadores e o bloco numérico devolvem `Unsupported`. F12, que o
   Windows reserva, e teclas já registradas por outro programa devolvem `Busy`.
9. **Mouse consumido ainda aparece para programas que leem Raw Input**, como jogos abertos neste computador.
   O teclado consumido, não. Nenhuma `Limitation` diz isso hoje.
10. Com a configuração de fábrica do Windows, que acelera o ponteiro, o movimento é aplicado como posição.
    Jogos que leem deslocamento podem estranhar. Não foi testado com nenhum.
11. Se outro remapeador for aberto depois, ele vê as teclas antes e pode escondê-las. Se engolir a
    conferência, a captura encerra.
12. Uma tecla deixada pressionada por outro programa impede `is_neutral` até alguém soltá-la.
13. Mais de 273 entalhes de roda em um só evento são cortados: não cabem na mensagem do Windows.
14. Toque e caneta na tela de quem controla são deixados passar, como uso local. Não foi visto em uma tela
    de verdade.
15. Um pânico dentro de um gancho aborta o processo, e os ganchos vão junto.
16. O Windows permite diminuir o tempo que ele espera pelos ganchos. Abaixo de 200 ms, um evento poderia
    escapar antes de o adaptador perceber.

## Outras decisões

- **Repetição** fica com quem recebe, na cadência que a pessoa escolheu no Windows.
- **Movimento aplicado** só é relativo quando a configuração do ponteiro é 1:1. Senão, é uma posição
  calculada. A configuração de ninguém é alterada.
- **Posições vão por `SendInput`, e não por `SetCursorPos`.** Logo depois de um movimento, `SetCursorPos` só
  valeu mais tarde em 86 de 16.000 vezes, com até 63 ms de atraso. A posição absoluta de `SendInput` valeu na
  hora em 8.000 de 8.000 (medido uma vez).
- **Um gancho só em quem recebe**, dividido entre a aplicação e a observação local.
- **Versões anteriores ao Windows 11** (compilação 22000) respondem `Unavailable(SystemVersion)`. Isso não
  foi testado em uma delas.
- **Descoberta** responde `Unverified`: o adaptador não consulta a rede nem o firewall, e só o uso confirma.
- **Compartilhar tela** só consulta se `Windows.Graphics.Capture` existe.
- **O contrato em `crates/platform` não mudou.**

## O que vem do Windows

- Hoje não há permissão a pedir para ganchos nem para `SendInput`. O
  [modelo de consentimento](https://blogs.windows.com/windowsexperience/2026/02/09/strengthening-windows-trust-and-security-through-user-transparency-and-consent/)
  anunciado em fevereiro de 2026 cita arquivos, câmera, microfone e “outros”. Teclado não aparece.
- O mesmo anúncio diz que o Windows caminha para rodar, por padrão, só programas assinados, com exceções que a
  pessoa pode abrir. **O processo de entrada e os instaladores precisam de assinatura.**
- Com a proteção de administrador, ligada nas
  [configurações de segurança recomendadas](https://support.microsoft.com/en-us/servicing/os/windows-11/2026/10/kb5127648-windows-11-24h2-25h2-26h2-security-update),
  programas elevados rodam em outra conta. O adaptador não foi testado com ela.

## Falta comprovar

Precisa de um Windows 11 e de alguém diante dele. Ctrl+Alt+Del não passa pelos ganchos: é a saída de
emergência. Feche o que for importante e abra um terminal comum, sem ser de administrador:

```powershell
$env:KKVM_ENSAIO_REAL = 1
```

**Sem tocar no computador**, com a entrada simulada:

1. **A suíte inteira**, por um minuto: `cargo test -p kkvm-platform-windows`. Esperado: tudo passa. Os ensaios
   que trocam o layout do teclado ou a área de trabalho continuam pulados.
2. **Diferença de privilégio**, em um terminal de administrador, repetindo a variável acima:
   `cargo test -p kkvm-platform-windows privilegio`. Esperado: passa. Repita com a proteção de administrador
   ligada.
3. **Dois monitores** com escalas diferentes, um deles à esquerda do principal:
   `cargo test -p kkvm-platform-windows posicao_cai`. Esperado: passa. O arraste de um monitor para o outro
   ainda precisa do programa inteiro.
4. **Ponteiro 1:1.** Nas configurações do mouse, desligue “Aprimorar precisão do ponteiro” e deixe a
   velocidade no meio. Rode `cargo test -p kkvm-platform-windows deslocamento_e_exato -- --nocapture`.
   Esperado: `configuração do ponteiro 1:1: true`, e passa. Desfaça depois.

**Com as mãos no teclado e no mouse.** O comando abaixo pede F8, controla por 20 s e mostra só contagens e
tempos; F8 encerra antes. Depois ele observa o teclado por 10 s.

```powershell
cargo test -p kkvm-platform-windows fisico -- --ignored --nocapture --test-threads=1
```

Os dois ensaios desse comando já passaram no runner com entrada simulada, para conferir o próprio roteiro.

5. **Uso comum.** Digite, clique, role e mova durante os 20 s; termine com F8. Esperado: nada age no
   computador, `ponteiro parado: true`, saída por `ExitKey`, e tudo volta ao normal.
6. **Observação.** Digite durante os 10 s. Esperado: o mesmo número de descidas e subidas, maior que zero.
   Isso prova que o teclado físico não chega marcado como sintético.
7. **Mouse de 1000 Hz ou mais.** Só mova durante os 20 s. Esperado: mediana entre movimentos perto de 1 ms.
8. **Atalhos** durante os 20 s. Anote o que age aqui: Win+L, Win+G, Win+Alt+R, Ctrl+Shift+Esc, volume,
   brilho, teclas Fn e cinco toques em Shift. O que já se sabe:
   - Win+L simulado não bloqueou a tela nem sem captura, então nada foi provado. Há
     [relatos](https://learn.microsoft.com/en-us/answers/questions/1286619/blocking-windows-hotkeys-in-an-application)
     de que ganchos não o impedem;
   - segundo a [Microsoft](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/disabling-shortcut-keys-in-games),
     ganchos não impedem Win+G nem Win+Alt+R, que grava a tela. Os toques em Shift se desligam nas
     preferências da pessoa, o que o adaptador não faz.
9. **Ctrl+Alt+Del, bloqueio e troca de usuário** durante os 20 s. Esperado: `Lost(SessionChanged)`, nada
   retoma ao voltar e nenhuma tecla fica presa.
10. **Pedido de administrador.** Pouco antes, em outro terminal:
    `Start-Sleep 25; Start-Process cmd -Verb RunAs`. Esperado: o mesmo do 9. Se o Windows só piscar o pedido
    na barra de tarefas, nada muda e o caso continua em aberto.
11. **Janela de administrador sob o ponteiro.** Deixe uma aberta e leve o ponteiro até ela antes de começar.
    Esperado: `Lost(Partial)`.
12. **Suspensão** durante os 20 s, pelo botão de energia ou pela tampa. Acorde a máquina em menos de um
    minuto, porque o ensaio tem prazo. Esperado: o mesmo do 9.
13. **Toque ou caneta** na tela durante os 20 s. Esperado: age aqui.

Também não foram testados: Windows em ARM, sessão por Área de Trabalho Remota, jogos e outros remapeadores
abertos ao mesmo tempo.

## Sugestões

**CI.** O clippy do CI roda só no Linux e não vê o código de Windows: lá havia dois erros que ninguém
apontava. Um passo a mais no job `testes`, depois de “Testar”, resolve:

```yaml
      - name: Lint do código de Windows
        if: runner.os == 'Windows'
        run: cargo clippy -p kkvm-platform-windows --all-targets --locked -- -D warnings
```

**Contrato.** Uma `Limitation` para o item 9: programas que leem Raw Input ainda veem o mouse consumido.
