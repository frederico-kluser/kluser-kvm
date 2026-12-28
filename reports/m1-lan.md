# Primeiro controle sem internet

Em 27 de dezembro de 2026, duas mesas X11 virtuais alternaram os papéis em seis ciclos
completos, totalizando **12 sessões aceitas**. A primeira execução levou 12,60 s.
As cinco repetições seguintes levaram de 7,26 a 7,28 s por ciclo. Esses tempos incluem
abrir as janelas, parear os computadores e inverter os papéis.

## O percurso verificado

A bancada usou Ubuntu 26.04 arm64 em uma VM, duas instâncias isoladas do Xvfb e os
dispositivos virtuais de cada servidor. Os dois processos da interface receberam
ações pelos nomes dos botões do produto. O endereço digitado foi o anunciado na tela
da outra ponta. Houve comparação dos 60 dígitos e confirmação nas duas telas.

Cada motor abriu o executável `kluser-kvm-agent` apontado para seu próprio servidor X.
O receptor viu o pedido, permitiu o controle e o controlador ensaiou F8 antes de iniciar.
A conexão usou os soquetes de loopback da VM. Não se usou nenhum serviço da internet.

| Verificação por sessão | Resultado |
|---|---|
| Mover o ponteiro no controlador | a posição esperada foi observada no outro servidor X |
| Digitar uma combinação e clicar com o botão direito | a janela de ensaio recebeu as cinco transições em ordem e o texto esperado |
| Acionar a saída mantendo um modificador pressionado | a janela de destino observou a soltura antes da soltura no controlador |
| Verificar o fim | os dois servidores aceitaram novas reservas de teclado e mouse e ambas as janelas receberam uma nova tecla local |
| Inverter papéis | novo pedido, novo aceite, novo ensaio da saída |

A [janela de ensaio](../apps/lab-window/src/main.rs) recebeu somente entrada sintética.
O [teste](../tests/e2e/lan-sim/tests/sessoes/mesas.rs) dá prazo à janela e encerra os
processos ao sair. A descoberta entre redes virtuais foi medida em [outra execução](descoberta.md).
As [cem sessões em processos separados](lan-sim.md) cobrem também recusas e perda de rede.

## Como repetir

Use uma VM Ubuntu descartável com as dependências de `ci/dependencias-linux.sh`.

```sh
cargo build --locked -p kkvm-agent-app -p kkvm-lab-window
cargo test --locked -p kkvm-lan-sim --test sessoes --no-run
KKVM_VM_DESCARTAVEL=1 timeout 90 cargo test --locked -p kkvm-lan-sim --test sessoes duas_mesas_x11 -- --ignored
```

## O que falta para N08

O teste exerceu os componentes de interface em memória. As janelas de destino,
os adaptadores X11 e os processos de entrada rodaram de verdade no Xvfb.
Ainda falta usar um Mac e um computador Linux físicos, em uma rede isolada da internet,
repetir nos dois sentidos e conferir o teclado, o mouse, o trackpad e o comportamento
durante a retirada de dispositivos. Nenhuma célula física foi aprovada com esta evidência.
