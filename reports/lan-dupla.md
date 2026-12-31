# Linux e macOS na mesma rede local

Em 31 de dezembro de 2026, dois computadores no mesmo Wi-Fi parearam,
trocaram os papéis e encerraram as sessões. Somando os dois sentidos, o aplicativo
entregou as **1.608 transições** de teclado e mouse esperadas na série curta. O destino terminou cada sessão sem teclas ou botões pressionados.
A descoberta identificou o par correto nas **30 tentativas em até 3 s**.

## O que foi exercitado

| Ambiente | Primeira ponta | Segunda ponta | Rede |
|---|---|---|---|
| Wi-Fi físico | CachyOS Linux x86_64 | macOS 27.2 arm64 | Duas interfaces sem fio na mesma rede, com acesso à internet preservado |
| Laboratório | macOS 27.2 arm64 | Ubuntu 26.04 arm64 em contêiner na VM Linux | Ponte virtual local com saída IPv4 e IPv6 da VM bloqueada |

Usamos Rust 1.98.1 e os [testes de rede](../tests/e2e/lan-sim/tests/sessoes/rede.rs).
Em cada ponta, um processo abriu o motor e as telas do aplicativo em memória.
Um agente separado operou a mesa simulada. A bancada usou SSH para abrir
a segunda ponta, comparar os doze grupos do número de segurança e comandar os
agentes de teste. Só o canal da bancada voltou por encaminhamento em loopback.
A busca mDNS, o pareamento por TLS, os convites e o transporte UDP
usaram os soquetes do produto na interface selecionada. Nenhum sinalizador
ou relay participou.

A máquina virtual comprovou o funcionamento com uma ponta sem rota externa.
No Wi-Fi, as duas máquinas permaneceram conectadas à internet. A perda de rede
foi simulada retirando a interface da lista entregue ao motor. As placas
permaneceram ligadas.

## Controle por endereço

Uma rodada em cada sentido por cenário, com pareamento prévio pelo endereço
mostrado na tela. A série foi executada em cada ambiente. Os números da
tabela são por ambiente. A sequência esperada usa as sementes 7, 3, 6, 8 e 9,
na ordem das linhas.

| Fim ou decisão | Linux controla macOS | macOS controla Linux |
|---|---:|---:|
| F8 durante arraste | 202 | 202 |
| F8 com imagem sintética autorizada | 200 | 200 |
| Convite recusado | 0 | 0 |
| Encerramento pelo destino | 200 | 200 |
| Perda da interface com botão pressionado | 202 | 202 |
| **Transições verificadas** | **804** | **804** |

Em cada uma das oito sessões aceitas, a bancada verificou a soltura nos dois agentes.
A bancada comparou a sequência completa no destino e conferiu que F8 ficou
na origem. Nos dois convites recusados, conferiu a recusa nas duas telas.
No Wi-Fi, antes da carga mista do arraste, também verificou o deslocamento
acumulado de 1.000 movimentos por sentido e a ausência desse deslocamento
na origem. A prova inicial na VM ainda não incluía essa última verificação.

## Descoberta mDNS

Depois do pareamento, a bancada alternou a recepção e a busca 15 vezes
em cada direção. Esperou a disponibilidade anterior desaparecer e cronometrou
em uma única máquina, desde a abertura da aba Receber até aparecer
**Pronto para receber** após a identificação da chave do par. Os tempos
incluem o controle da bancada, o desenho da interface e a consulta periódica
da tela. Nenhuma amostra foi excluída.

| Ambiente | Em até 3 s | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| Wi-Fi físico | 30/30 | 140 ms | 1.312 ms | 1.322 ms |
| Ponte com a VM | 30/30 | 1.154 ms | 1.189 ms | 1.190 ms |

O critério de 95% foi atingido nas duas redes. As [séries anteriores](descoberta.md)
medem outro trecho, até a resolução do anúncio em redes Linux isoladas.

## Integridade com troca de papéis no Wi-Fi

Na série B8, os dois computadores alternaram os papéis em 20 sessões, com
nova descoberta e novo aceite a cada convite. Em dez sessões a pessoa que
recebeu autorizou uma imagem sintética, e a saída foi por F8. Nas outras
dez, sem imagem, quem recebeu encerrou pelo botão. Cada direção teve cinco
sessões de cada tipo.

A carga mista usou as sementes `10 × rodada + 3` e `10 × rodada + 8` nas
rodadas de 0 a 9. Cada sessão produziu pelo menos 5.000 transições mais as
solturas de fim da carga. Nas **100.014 transições** comparadas com a sequência
esperada, houve zero perdas, duplicações ou inversões e zero teclas ou
botões presos. A série levou 306 s e não descartou sessões.

## Repetição no Wi-Fi

Depois de atualizar as dependências de D-Bus no Linux, as 1.608 transições
da série curta passaram novamente. Após alinhar a prioridade da thread
do agente simulado no macOS à do agente instalado, repetimos as três
provas. A série curta passou nos dois sentidos. As 30 descobertas ficaram
dentro de três segundos, com p50 de 139 ms, p95 de 1.229 ms e p99 de
1.333 ms. As outras 20 sessões levaram 312 s e entregaram as mesmas
100.014 transições em ordem, sem perdas, duplicações ou itens presos.
As tabelas e a série de 306 s acima são da primeira compilação.

## Acesso por código e computador salvo

No mesmo Wi-Fi, o teste `rede::codigo_local` leu o código na janela simulada do
macOS e o digitou na do Linux. As duas pontas compararam os 12 grupos e aceitaram o
pareamento. O destino marcou **Sempre permitir a visualização** e salvou a escolha.

Conferimos três visualizações da fonte sintética, primeiro por código, depois
por **Ver tela** e novamente pelo código. As duas seguintes abriram sem nova
confirmação. As três terminaram sem transmitir entrada. Ao revogar no macOS, o
convite seguinte voltou a depender da decisão local e a recusa chegou ao Linux.

A primeira tentativa de reabrir pela porta aleatória da bancada mostrou que o
atalho podia ficar desatualizado ao encerrar a sessão. O motor passou a reutilizar
a porta escolhida sempre que ela está livre. Uma troca de endereço ou uma porta
ocupada pode mudar o código. Nesse caso, digite o novo código para atualizar o
endereço do par já conhecido.

Em outra série, `rede::acesso_direto` abriu a imagem sintética duas vezes.
Entre as sessões, o teste esperou 125 segundos. A segunda visualização abriu
sem renovar a permissão. Depois da revogação, o destino pôde recusar o pedido.

## Movimento do ponteiro no Mac

Em um ensaio curto, a origem Linux gerou um único movimento sintético. O
destino executou o agente instalado no Mac, iniciado pela bancada via SSH.
As duas janelas do aplicativo rodaram em memória. O código exibido no destino
coincidiu com o da instalação. A bancada comparou os 12 grupos do pareamento,
recusou a imagem e autorizou o controle apenas nessa sessão.

Com a [janela de ensaio](../apps/lab-window) em foco, a posição do ponteiro
mudou 48 pontos na horizontal e zero na vertical. A janela recebeu um evento de
ponteiro. F8 simulado na origem encerrou o controle. Não houve cliques, digitação
remota nem captura de tela. O canal do produto transportou o movimento pelo Wi-Fi.

A janela aberta pelo Finder preservou o pareamento por código ao reabrir.
A confirmação de entrada pela janela falhou. O macOS informou que a assinatura
ad hoc da compilação instalada diferia da que tinha recebido a autorização de
Acessibilidade. O ensaio do agente na sessão SSH não valida essa permissão da
janela nem a autorização do monitor físico.

Depois da atualização, o Finder aguardou a decisão do sistema sobre o acesso
ao volume externo que continha os dados. Não alteramos essa permissão. Na
sessão de laboratório, a nova janela exibiu os estados do teclado e do mouse
como permitidos e o da gravação de tela como pendente. O botão **Atualizar**
solicitou uma nova consulta. A primeira abertura normal pelo Finder e a
visualização persistente do monitor físico continuam pendentes.

## Limites

A imagem veio da [fonte sintética](../crates/workbench/src/studio.rs).
O teste verificou o aceite separado, a escolha da fonte e a chegada da
imagem durante o controle. A única aplicação real de entrada foi o movimento
do ponteiro descrito acima. Não houve captura de tela, leitura de periféricos
físicos na origem nem apresentação do vídeo em monitor. Havia outros trabalhos nas máquinas.
As medições de descoberta não medem a latência de entrada ou de vídeo.
A [matriz LAN](lan-matrix.csv) separa esses resultados dos percursos com
periféricos físicos e do teste de 1080p60.

O [roteiro](../docs/operacao.md#duas-máquinas-na-mesma-rede-com-entrada-sintética)
permite repetir as provas. O [próximo ensaio acompanhado](../DEPENDENCIA-TECNICA.md#controle-no-mesmo-wi-fi)
requer janelas de laboratório e equipamentos dedicados.
