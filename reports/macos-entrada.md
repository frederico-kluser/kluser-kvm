# Entrada no macOS: evidências

O que o adaptador `kkvm-platform-macos` faz, com o que foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Mac mini M1, sessão real | macOS 27.2 (26B123) | Comportamento. Havia outros trabalhos pesados rodando: tempos não valem como desempenho. |
| Runner `macos-26` do GitHub | macOS 26.7.3, SIP desligado | Comportamento em máquina virtual descartável, com entrada simulada. |

Como ler as evidências:

- **teste**: `cargo test -p kkvm-platform-macos`. As decisões, com o sistema simulado, no Linux, no
  Windows e no macOS.
- **ensaio**: `examples/ensaio` no runner. O sistema de verdade, com teclado e mouse simulados no nível
  físico (`IOHIDPostEvent`), abaixo de qualquer programa, e a janela de `apps/lab-window` como
  testemunha.
- **medição**: código provisório, já retirado, que rodou uma vez para saber como o macOS se comporta.

**Nenhum teclado, mouse ou trackpad de verdade participou.** Latência: não medido, máquina ocupada.

## Critérios

### N01 · Capturar

| Critério | Situação | Evidência |
| --- | --- | --- |
| Programa aberto pelo Finder valida a saída, inclusive com Fn | não verificado | Exige o programa empacotado e uma pessoa. Passo a passo no fim. |
| Editor e janela de ensaio medem zero efeito local | comprovado com entrada simulada | ensaios `captura` e `editor` |
| Atalhos do sistema capturados não acontecem em quem controla | comprovado com entrada simulada | ensaio `captura`: Cmd+Tab e Cmd+Espaço. Sem captura, os mesmos eventos trocam de aplicativo e abrem a busca (medição). |
| Permissão ausente impede abrir, sem diálogo | comprovado no runner | medição: processo sem Acessibilidade recebeu `Permission` nas três partes |
| Permissão retirada em uso, tap inválido, bloqueio, perda de cobertura encerram, sem reativar | comprovado em parte | ensaios `senha`, `interrupcao` e `travado`; bloqueio real da tela (medição); retirada da permissão só em teste |
| Deltas continuam além da borda | comprovado com entrada simulada | ensaio `captura`: 60 passos de 97 × 31 pontos em tela de 1024 × 768 |
| Cursor, foco e uso normal voltam sem clique residual | comprovado com entrada simulada | ensaio `captura` |

### N02 · Aplicar

| Critério | Situação | Evidência |
| --- | --- | --- |
| Editor confirma atalhos, cedilha, acento, duplo clique e arraste | PENDENTE-RUNNER | ensaio `editor`, no TextEdit com layout US |
| Janela de ensaio confirma teclas, repetição, posição, cliques, arraste e rolagem | PENDENTE-RUNNER | ensaio `aplicacao` |
| Mudança de monitor, escala, coordenadas negativas, mudança de geometria | comprovado com tela virtual | medição no runner, detalhada abaixo |
| Bloquear com tecla pressionada: a soltura chega e nada novo é aplicado | comprovado no runner | medição, detalhada abaixo |
| O que é aplicado não volta à captura nem conta como atividade daqui | comprovado com entrada simulada | ensaios `parada` e `aplicacao` |
| Pedido aceito e entrega observada são coisas distintas | sim | todo ensaio conta o que a janela ou o editor recebeu, nunca o retorno da chamada |

### F06 · Diagnosticar

| Critério | Situação | Evidência |
| --- | --- | --- |
| Consultar não abre diálogo; pedir abre | comprovado no runner | medição: nenhuma janela nova na consulta, e o aviso do sistema depois do pedido |
| Mudar uma permissão muda a resposta, com instrução local | comprovado com respostas simuladas | testes de `diagnosis` |
| Descoberta e tela não são pedidas à toa | comprovado com respostas simuladas | testes de `diagnosis` |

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
3. Faça o ensaio da tecla de saída. Anote se as teclas chegam.
4. Remova o programa da lista e adicione com "Ignorar Proteções do Sistema". Repita o ensaio.
   Esperado: `Unverified` com o aviso, e agora todas as teclas chegando.
5. Remova a permissão ao terminar.
