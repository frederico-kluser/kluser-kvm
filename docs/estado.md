# Estado e evidências

Esta página separa o que foi comprovado do que ainda não foi. “Comprovado” exige um teste que falharia
se a afirmação fosse falsa, com o sistema em que rodou.

| Parte | Situação | Evidência |
|---|---|---|
| Protocolo binário | comprovado em simulação | `crates/wire/tests` |
| Máquina de estados da sessão | comprovado em simulação | `crates/session/tests` |
| Cliques e arrastes com perda e reordenação | comprovado em simulação | `crates/input-flow/tests` |
| Mapa de teclas contra as fontes dos sistemas | comprovado | `crates/input-map/tests` |
| Tecla de saída e supervisão | comprovado em simulação | `crates/guard/tests` |
| Soltura garantida e falha unilateral | comprovado em simulação | `crates/receiver/tests` |
| Processo que opera a entrada, com os dois lados, rede ruim, painel travado e processo morto | comprovado em simulação | `crates/agent/src/ensaio.rs`, `crates/agent/tests/processo.rs` |
| Captura e aplicação no macOS, com teclado e mouse simulados no nível físico | comprovado em um runner com macOS 26.7.3 | `reports/macos-entrada.md` |
| Teclado, mouse e trackpad de verdade no macOS, e a permissão nova do 27.3 | pendente | |
| Adaptadores de Windows, Wayland e X11 | pendente | |
| Identidade, pareamento e negociação assinada | comprovado em simulação | `crates/{identity,pairing,signaling-protocol}/tests`, `fixtures/signaling` |
| Cofre de senhas de cada sistema | pendente | ensaio em `crates/identity/examples/cofre.rs` |
| Transporte com perda, corte e canal extra | comprovado em simulação | `crates/transport/tests` |
| Transporte por soquetes reais | comprovado em um só computador | `crates/net/tests/loopback.rs` |
| Descoberta e negociação direta, sem internet | comprovado em um só computador | `crates/{discovery,lan-signaling}/tests` |
| Motor do aplicativo, do pareamento ao fim da sessão, com rede real e teclado e mouse simulados | comprovado em um só computador | `crates/engine/tests` |
| Descoberta e modo somente LAN entre computadores | pendente | |
| Telas, do pareamento à troca de papéis, operadas pelos nomes dos botões | comprovado em um só computador, com teclado e mouse simulados | `crates/ui/tests` |
| Cem sessões seguidas alternando os papéis, com mais de cem mil descidas e subidas conferidas | comprovado em um só computador, com teclado e mouse simulados | `reports/lan-sim.md` |
| Janela em cada sistema | pendente | |
| Sinalizador, com login e credenciais do relay | comprovado em um só computador | `apps/signal/tests` |
| Cliente do modo online, contra o sinalizador e uma réplica do portão de entrada | comprovado em um só computador | `crates/online/tests` |
| Modo online no aplicativo, com servidor e relay de verdade | pendente | |
| Retorno de tela | pendente | |
| Instaladores | pendente | |
