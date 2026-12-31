# Dependências para validar e distribuir o Kluser KVM

A prioridade do [roadmap](ROADMAP.md) é controlar um computador pelo outro
no mesmo Wi-Fi. A [prova com eventos sintéticos](reports/lan-dupla.md)
confirmou a comunicação nos dois sentidos. Um movimento chegou à janela real
no Mac com o agente iniciado por SSH. A captura do teclado e a apresentação
em monitor real exigem os ensaios abaixo.

## Controle no mesmo Wi-Fi

- [ ] **Permissões do aplicativo no Mac.** Teste duas compilações sucessivas
  com a mesma identidade de assinatura. Confira os pedidos na primeira abertura
  pelo Finder, os estados ao voltar dos Ajustes e após reabrir o aplicativo,
  a atualização sem perda das permissões e a revogação. A assinatura ad hoc
  da versão de teste mudou e a autorização antiga deixou de corresponder à janela.
- [ ] **N08 · macOS e Linux nos dois sentidos.** Reserve duas máquinas com
  as telas à vista em uma rede de ensaio sem acesso à internet. Use sessões
  curtas com a [janela de ensaio](apps/lab-window) em foco. Siga o
  [guia local](docs/suporte-lan.md) sem imagem. Compare o número, aceite o
  convite e teste a saída antes de ativar. Confira digitação, movimento e
  arraste. Saia com uma tecla ainda pressionada. Confirme que o destino
  soltou apenas o que o agente pressionou e que ambas as máquinas voltaram
  ao uso local. Inverta os papéis com um novo convite e repita.
- [ ] **N01 a N07 e N09 · dispositivos e falhas.** Repita a prova com teclado,
  mouse e trackpad nos [ambientes da matriz](docs/compatibilidade.md).
  Confira as [permissões](docs/permissoes.md), inclusive no macOS 27.3 e
  no GNOME. Exercite retirada do teclado, troca de monitor e escala, bloqueio,
  suspensão e corte do tráfego de ensaio. Confira a saída e a soltura mesmo
  sem mensagem final. Interrompa o ensaio se a entrada ficar presa ou o
  controle voltar sozinho.

## Vídeo e desempenho

- [ ] **Monitor principal no macOS.** Em bancada autorizada, abra a janela de
  ensaio no monitor, confirme a primeira visualização por código e salve a
  permissão. Reabra os aplicativos e use **Ver tela**. Confira a indicação local
  de compartilhamento, a interrupção ao trocar o monitor principal, a revogação
  e a nova recusa sem entrada real. Repita no Windows a validação de
  persistência da instalação com a proteção de dados da conta.
- [ ] **V06 e Q04 · dois monitores físicos.** Repita a sessão local com
  [imagem](docs/video.md). Teste a recusa e, em novo pedido, escolha o monitor
  de ensaio. Confira ponteiro, escala, perda da fonte e fim do compartilhamento
  sem retorno espontâneo. Meça até a apresentação no outro monitor e compare a
  entrada com e sem imagem. A [VM](reports/benchmark-video.md) não sustentou
  1080p60. Para B5, mantenha essa resolução e cadência com p95 de até 65 ms
  da captura à exibição e piora de até 2 ms na entrada.
- [ ] **Q01 · perfis B1 a B8.** Use máquinas desocupadas e siga o
  [método de medição](docs/medicao.md), com calibração antes e depois.
  No Wi-Fi, confira o tempo do evento até a API do destino (B2, p95 ≤ 12 ms
  e p99 ≤ 25 ms). Meça separadamente a [CPU em cada ponta](reports/benchmark-input.md)
  (B6, menos de 1% de um núcleo em repouso e menos de 10% a 1.000 Hz) e
  a estabilidade da memória por duas horas. Registre o resultado de cada
  perfil. Se a incerteza atravessar o limite, a medição é inconclusiva.

## Internet e distribuição

A demonstração pelo Wi-Fi local pode ser feita antes destas etapas.

- [ ] **W06 · implantação autorizada.** Com o responsável pela infraestrutura,
  ensaie a reversão e siga o [roteiro de uma única rota](ops/deploy-signal.md).
  Confira a proteção da borda, o inventário dos demais serviços e a restauração
  do estado anterior ao retirar a rota.
- [ ] **W07 · duas operadoras e relay contratado.** Confira os
  [limites de uso](docs/custos.md). Teste o [modo online](docs/suporte-online.md)
  nas duas direções, com e sem imagem, por conexão direta e só por relay.
  Verifique a rota efetiva, a revogação e a parada em até 45 s sem renovação.
  Uma rota diferente da esperada deixa a combinação sem aprovação.
- [ ] **R02 e R03 · candidata e publicação.** Identifique a revisão e confira
  os [pacotes](docs/instalar.md) MSI, PKG e DEB. Verifique as assinaturas de
  distribuição aplicáveis e a notarização no macOS. Teste instalação, atualização,
  diagnóstico e remoção. Repita a [demonstração](docs/operacao.md) com pessoas
  nas duas pontas. Reveja a [decisão de entrega](reports/decisao-final.md)
  com os resultados. A publicação depende da aprovação da versão.

## Como registrar cada resultado

Registre o ambiente, o trecho medido, as contagens e os percentis em
`reports/`, seguindo o [guia de dados](docs/dados-permitidos.md). Atualize
o [estado](docs/estado.md). Para cada combinação física exercitada, aponte
para o mesmo relatório na [matriz de origem](docs/matriz.csv) e na de
[LAN](reports/lan-matrix.csv) ou [WAN](reports/wan-matrix.csv). Gere a matriz
final com `python3 -B ci/evidencias.py --gerar` e revise as mudanças.
