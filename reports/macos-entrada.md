# Entrada no macOS: evidências

O que o adaptador `kkvm-platform-macos` faz, com o que foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Mac mini M1, sessão real | macOS 27.2 (26B123) | Medições avulsas, uma por comportamento. Os ensaios completos **não** rodaram nele. |
| Runner `macos-26` do GitHub | macOS 26.7.3, SIP desligado | Ensaios completos e medições, em máquina virtual descartável. |

De onde vem cada evidência:

- **teste**: `cargo test -p kkvm-platform-macos`. As decisões, com o sistema simulado, no Linux, no
  Windows e no macOS.
- **ensaio**: `examples/ensaio`, no runner. O sistema de verdade, com teclado e mouse simulados no nível
  físico (`IOHIDPostEvent`), abaixo de qualquer programa, e a janela de `apps/lab-window` ou o TextEdit
  como testemunha.
- **medição**: programa avulso ou código provisório, já retirado, que só observou como o macOS se
  comporta.

No CI, os ensaios estão na execução 52056116358, e as medições em 52050242614, 52054157750 e 52055380378. O
GitHub apaga esses registros depois de alguns meses.

**Nenhum teclado, mouse ou trackpad de verdade participou.** Latência: não medido, máquina ocupada.

## Critérios

### Capturar (N01)

| Critério | Situação | Evidência |
| --- | --- | --- |
| Programa aberto pelo Finder valida a saída, inclusive com Fn | não verificado | Precisa do programa empacotado e de uma pessoa. |
| Editor e janela de ensaio medem zero efeito local | comprovado com entrada simulada | ensaios `captura` e `editor` |
| Atalhos do sistema capturados não agem aqui | comprovado com entrada simulada | ensaio `captura`, com Cmd+Tab e Cmd+Espaço. Medição: sem captura, os mesmos eventos trocam de aplicativo e abrem a busca. |
| Sem permissão, nada abre e nenhum diálogo aparece | comprovado no runner | medição com um processo sem Acessibilidade: `Permission` ao capturar, aplicar e observar |
| Bloqueio, campo de senha, suspensão e tap travado encerram, sem reativar | comprovado no runner; a suspensão só com o aviso simulado | ensaios `senha`, `interrupcao` e `travado`; medição com bloqueio real |
| Permissão retirada em uso encerra | comprovado só em teste | `cover` |
| Deltas continuam além da borda | comprovado com entrada simulada | ensaio `captura`: 60 passos de 97 × 31 pontos em uma tela de 1024 × 768 |
| Cursor, foco e uso normal voltam, sem clique residual | comprovado com entrada simulada | ensaio `captura` |

### Aplicar (N02)

| Critério | Situação | Evidência |
| --- | --- | --- |
| Editor confirma cedilha, til, agudo, atalhos, duplo clique e arraste | comprovado no runner | ensaio `editor`, no TextEdit com layout US |
| Janela confirma teclas, repetição, Caps Lock, posição, cliques, arraste e rolagem | comprovado no runner | ensaio `aplicacao` |
| Atalhos do sistema e teclas de mídia agem em quem recebe | comprovado no runner | medição com o adaptador: Cmd+Tab, Cmd+Espaço, Ctrl+Cima, mudo e volume. Com eventos iguais de um programa avulso, também Cmd+Shift+5 e F11. |
| Várias telas, Retina, coordenadas negativas, mudança de geometria | comprovado com tela virtual | medição, detalhada abaixo |
| Bloquear com tecla pressionada começa a limpeza | comprovado no runner | medição, detalhada abaixo |
| O que é aplicado não volta à captura nem conta como tecla daqui | comprovado com entrada simulada | ensaios `parada` e `aplicacao` |
| Pedido aceito e entrega observada são coisas distintas | sim | os ensaios contam o que a janela ou o editor recebeu, nunca o retorno da chamada |

### Diagnosticar (F06)

| Critério | Situação | Evidência |
| --- | --- | --- |
| Consultar não abre diálogo, e pedir abre | comprovado no runner | medição: nenhuma janela nova depois da consulta, e o aviso do sistema depois do pedido |
| Mudar uma permissão muda a resposta, com instrução local | comprovado com respostas simuladas | testes de `diagnosis` |
| Tela e rede local só são pedidas pela ação correspondente | comprovado com respostas simuladas | testes de `diagnosis` |

## Captura

- Um tap ativo de sessão, em thread própria, recebe teclas, botões, movimento e rolagem. No ensaio da
  saída ele recebe só teclas. Nada usa o nível HID.
- A tecla de saída tem dois caminhos: o tap e um atalho global. O segundo vale quando um campo de senha
  esconde o teclado do tap (ensaio `senha`), inclusive com Caps Lock ligado (medição).
- Um vigia em outra thread confere sessão, permissão, entrada segura e o próprio tap a cada 100 ms. Com a
  thread do tap presa por 4 s, o teclado voltou em cerca de meio segundo (ensaio `travado`). O macOS
  sozinho só desliga um tap preso perto de 1 s (medição no 27.2).
- Perdeu, acabou: o motivo é avisado uma vez e nada volta sozinho.
- O cursor fica parado durante o controle e continua do mesmo lugar ao sair, sem salto. Um programa que lê
  deslocamentos em vez da posição, como um jogo, ainda vê no primeiro movimento a soma do que o mouse andou.
- A trava de Caps Lock trocada durante o controle volta ao que era (ensaio `captura`, com a trava trocada
  pelo IOKit).
- `F8` e reproduzir/pausar são teclas diferentes. Sem Fn, um teclado Apple manda a segunda, e a saída
  não acontece: a interface precisa dizer para usar Fn ou escolher outra tecla.

## Aplicação

- Os eventos entram na sessão, não no nível físico. Assim `held_locally` responde só pelo teclado daqui
  (ensaios `aplicacao` e `parada`).
- As marcas de cada tecla vêm de uma tabela, conferida com o sistema em um teste. As do evento
  recém-criado traziam o Fn da tecla anterior, e a letra seguinte a uma seta virava atalho do sistema. O
  ensaio `editor` mostrou o defeito, e agora o cobre.
- Caps Lock é uma trava, trocada pelo IOKit. A letra seguinte já sai certa, dois toques rápidos se desfazem
  (ensaio `aplicacao`) e a troca não parece uma tecla daqui (ensaio `parada`). Em quem recebe, a trava fica
  como o último toque a deixou, como se ele fosse no teclado de lá.
- Telas, medidas com uma segunda tela virtual de 800 × 600 pontos em Retina, na posição -800, -100:
  - as duas aparecem, com escala 1 e 2;
  - o ponteiro atravessa a divisa, para na borda externa e chega ao centro de cada uma pela posição
    absoluta;
  - no controle, com o cursor em cada uma, ele fica parado e volta ao mesmo lugar;
  - retirada a segunda com o ponteiro nela, ele segue na principal, e pedir a que saiu devolve
    `Unmapped`.
- Troca de resolução com o ponteiro no canto: o movimento seguinte já respeita o canto novo.
- Bloqueio, medido com Ctrl+Cmd+Q aplicado pelo próprio adaptador e mantido: a captura terminou com
  `SessionChanged`, a observação avisou uma vez, as teclas mantidas foram soltas com a tela bloqueada, e
  a pressão seguinte foi recusada com `Lost`. Apagar a tela tem o mesmo efeito.
- Layout: no Mac mini, a consulta às tabelas do sistema confirmou `fixtures/layouts/abnt2.csv` para o
  layout ABNT2. Digitar em ABNT2 em um editor não foi verificado.

## Observação em quem recebe

- Um tap ativo só de teclas consome a tecla de parada e deixa passar o resto (ensaio `parada`).
- Com um campo de senha em foco, a observação e a aplicação continuam, mas a tecla de parada não chega. É
  a limitação `SecureInput`: nesse momento só o botão da janela encerra.
- Teclas simuladas por outros programas, como um remapeador, contam como teclas daqui. Só o que nós
  aplicamos leva a nossa marca.

## Se o processo morrer

Comprovado com `SIGKILL` no runner (ensaios `morte` e `presa`). As teclas presas também foram medidas no 27.2.

- teclado, mouse e cursor voltam sozinhos;
- o primeiro movimento leva o cursor aonde o mouse teria chegado durante o controle;
- **teclas aplicadas continuam pressionadas** para os aplicativos. Outro processo as solta com
  `Injector::key(tecla, Phase::Up, false)`, mesmo sem tê-las pressionado;
- em quem controla, a trava de Caps Lock fica como estiver.

## Decisões

- O cursor é segurado engolindo o movimento e devolvido com dois movimentos nossos. A chamada do sistema
  feita para isso não funciona em um processo sem primeiro plano.
- Se só o atalho global viu a tecla de saída, ela vale, e a captura termina: com `Busy` se há um campo de
  senha em foco, com `Partial` se não há. No ensaio, isso não comprova a tecla.
- Tecla de saída de mídia ou modificadora só tem o caminho do tap. O sistema não a aceita como atalho
  global.
- Em quem recebe, um campo de senha em foco não encerra, porque digitar senhas faz parte do uso. Qualquer
  outra perda da observação encerra.
- O que é aplicado entra na sessão, e não no nível físico, para `held_locally` responder só pelo teclado
  daqui.
- Um entalhe de roda vale três linhas.
- As teclas dos teclados ISO europeus seguem o código do macOS, sem troca. Entre dois Macs, e em ABNT2 e
  US, fica certo.
- A partir do macOS 27.3 o diagnóstico responde `Unverified`, nunca `Granted`.

## Como o macOS se comporta

Fatos medidos que explicam o código:

| Fato | Onde |
| --- | --- |
| Um evento aplicado na sessão muda a tabela de teclas da sessão, e não a física. No nível HID muda as duas. | 27.2 e 26.7.3 |
| Um evento criado já vem com as flags que a última tecla deixou na sessão. | 27.2, com Caps Lock, e 26.7.3, com Fn |
| `CGAssociateMouseAndMouseCursorPosition(false)` não tem efeito em um processo sem primeiro plano. Não é usado. | 27.2 |
| Com o movimento engolido, o cursor para, mas a posição interna do mouse anda. Ao soltar, dois movimentos nossos a corrigem. | 27.2 e 26.7.3 |
| Um atalho global sem modificadores não dispara com Shift ou Command mantidos. Por isso são 16 registros. | 27.2 |
| Aplicar Caps Lock como tecla não muda a trava. O IOKit muda. | 27.2 e 26.7.3 |
| Trocar a trava pelo IOKit gera um aviso sem a nossa marca, com o código 255, que não é tecla nenhuma. | 27.2 e 26.7.3 |
| A leitura da trava às vezes leva até 3 ms para acompanhar a troca. | 26.7.3 |
| Uma tecla aplicada e mantida não repete sozinha: quem recebe repete. | 27.2 |
| A repetição que ainda espera na fila é descartada quando a tecla sobe. | 26.7.3 |
| Duas rolagens que chegam juntas viram um evento só, com a soma. | 26.7.3 |
| A sessão aparece como bloqueada enquanto a tela está apagada, mesmo que ela volte sem senha. | 26.7.3 |
| Um teclado HID virtual é recusado sem uma autorização especial da Apple. | 27.2 |

## Permissão nova do macOS 27.3: NÃO VERIFICADO

Nenhum dos dois ambientes tem essa permissão. **Nada desta seção foi visto funcionando no macOS
27.3 ou superior.** A versão real mais nova testada foi a 27.2.

O que a Apple documenta:

- O 27.3 separou o ajuste "Controle do Dispositivo e Acesso a Dados" em dois: "Ignorar a Proteção do
  Sistema e dos Apps" (*System & App Protection Override*) e "Acessibilidade". Permissões dadas antes
  continuam valendo ([anúncio](https://developer.apple.com/news/?id=oqng0zjk),
  [notas da versão](https://developer.apple.com/documentation/macos-release-notes/macos-27_3-release-notes)).
- Dentro do primeiro, a pessoa limita o acesso com "Escolher Apps" ou libera tudo com "Ignorar
  Proteções do Sistema" (*Bypass System Protections*). A Apple cita entre os efeitos do acesso total
  capturar cada pressionamento de tecla ([suporte](https://support.apple.com/pt-br/149699)).

O que só tem relato de desenvolvedores, sem confirmação da Apple:

- Com "Escolher Apps", `AXIsProcessTrusted` responderia que sim e o tap seria criado, mas não
  receberia nenhum evento ([fórum](https://developer.apple.com/forums/thread/863041)).
- O SDK 27.3 teria uma opção nova em `AXIsProcessTrustedWithOptions` para distinguir os dois casos
  ([fórum](https://developer.apple.com/forums/thread/860768)). Não achamos a página dela na referência
  da Apple, e o SDK usado aqui é o 27.0. **O adaptador não usa essa opção.**

O que o adaptador faz:

- No 27.3 ou superior, quando o sistema diz que há Acessibilidade, o diagnóstico de controlar e de
  receber responde `Unverified`, nunca `Granted`, e mostra onde conferir a permissão.
- O aviso foi comprovado só com respostas simuladas, nos três sistemas:
  `cargo test -p kkvm-platform-macos --lib diagnosis`.
- Abaixo do 27.3 nada muda. No Mac mini com 27.2, `cargo run -p kkvm-platform-macos --example
  diagnostico` respondeu `Granted` para controlar e receber, sem aviso.

Como verificar, em um Mac com 27.3 ou superior em que o programa nunca teve permissão:

1. Rode `cargo run -p kkvm-platform-macos --example diagnostico`. Esperado: `NotRequested`.
2. Em Ajustes do Sistema > Privacidade e Segurança > Ignorar a Proteção do Sistema e dos Apps,
   adicione o programa com "Escolher Apps". Rode de novo. Esperado: `Unverified` com o aviso.
3. Rode `cargo run -p kkvm-platform-macos --example ensaio -- pessoa` e aperte F8. Anote se a tecla chega.
   Se não chegar, o ensaio termina dizendo isso.
4. Remova o programa da lista e adicione com "Ignorar Proteções do Sistema". Repita os passos 1 e 3.
   Esperado: `Unverified` com o aviso, e agora todas as teclas chegando.
5. Remova a permissão ao terminar.

## Não verificado, e como verificar

O primeiro item só precisa de um Mac livre. Os outros precisam de uma pessoa diante dele. Antes, dê
Acessibilidade ao Terminal em Ajustes do Sistema > Privacidade e Segurança, e rode
`cargo build -p kkvm-lab-window`. Todo ensaio termina sozinho em 25 s.

1. **Ensaios completos no macOS 27.** Rode os comandos da última seção em um Mac com 27.2 ou superior, sem
   ninguém usando. Esperado: `ok` em cada um.
2. **Teclado e mouse de verdade, e Fn.** Rode
   `cargo run -p kkvm-platform-macos --example ensaio -- pessoa` e siga o que ele pede: F8, usar tudo por
   alguns segundos, F8. Esperado: contagens acima de zero, “a janela viu 0 eventos”, saída `ExitKey` e o
   cursor no mesmo lugar. Em teclado Apple, repita com a opção “Usar as teclas F1, F2 etc. como teclas de
   função padrão” ligada e desligada. Desligada, F8 sozinha não pode encerrar, e Fn+F8 tem de encerrar.
3. **Caps Lock de verdade.** No passo 2 do ensaio `pessoa`, aperte Caps Lock uma vez e saia. Esperado: a
   luz volta a como estava antes.
4. **Permissão retirada em uso.** No passo 2 do ensaio `pessoa`, de outro computador por SSH, rode
   `tccutil reset Accessibility com.apple.Terminal`. Esperado: saída `Lost` e teclado de volta em menos de
   meio segundo. Se algo travar, o ensaio termina no prazo. Depois ligue a permissão de novo.
5. **Suspensão e troca de usuário de verdade.** No passo 2 do ensaio `pessoa`, por SSH, rode
   `pmset sleepnow` e acorde o Mac. Esperado: saída `Lost`, e nada volta a capturar. Repita trocando de
   usuário.
6. **Programa aberto pelo Finder.** Quando houver instalador, comprove a tecla de saída com o programa
   instalado e aberto pelo Finder, com e sem Fn. Recebendo o controle, desligue o programa em Acessibilidade
   com uma tecla mantida no outro computador. Esperado: o controle acaba e a tecla não fica presa.
7. **Telas físicas.** Com duas telas, uma delas Retina e à esquerda, receba o controle de outro
   computador. Atravesse a divisa, arraste uma janela de uma para a outra e desligue o cabo com o ponteiro
   na segunda. Esperado: o mesmo da tela virtual.
8. **Roda e trackpad.** Controle outro computador e role um entalhe. Esperado: um entalhe lá. Gestos de
   trackpad ficam fora da captura, e a inércia pode terminar aqui.
9. **Teclado ISO com layout europeu.** As teclas à esquerda do 1 e à esquerda do Z podem chegar trocadas
   ao outro sistema: o macOS inverte os dois códigos em teclados ISO. Digite as duas e compare. ABNT2 e US
   não têm o problema.
10. **Latência.** Meça com o Mac sem outros trabalhos.

## Repetir os ensaios

```bash
cargo build -p kkvm-lab-window
cargo run -p kkvm-platform-macos --example ensaio -- todos
cargo run -p kkvm-platform-macos --example ensaio -- editor
```

Eles mexem no teclado, no mouse e no cursor por alguns segundos e recusam rodar se houve uso há menos de um
minuto. Para rodar `editor` logo depois de `todos`, use `KKVM_ENSAIO_SEGUIDO=1`. Ele abre uma cópia do
TextEdit, usa a área de transferência e supõe o layout US.
