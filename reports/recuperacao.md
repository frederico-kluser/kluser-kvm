# Recuperação após uma falha

Em 27 de dezembro de 2026, 400 sessões consecutivas terminaram com a tecla aplicada por B
solta exatamente uma vez. Depois de cada falha, os dois computadores voltaram a aceitar
entrada local. Nenhum reiniciou o controle sozinho.

## Do instante da falha à soltura no aplicativo simulado de B

| Falha ou comando | Sessões | p50 | p95 | p99 | Acima de 750 ms |
|---|---:|---:|---:|---:|---:|
| Corte do tráfego no relay UDP | 100 | 490,036 ms | 494,770 ms | 497,880 ms | 0 |
| Janela de A deixa de dar sinais de vida | 100 | 585,714 ms | 612,961 ms | 626,507 ms | 0 |
| Processo de B bloqueado ao mover o ponteiro | 100 | 641,312 ms | 660,105 ms | 664,013 ms | 0 |
| Tecla de saída em A | 100 | 2,126 ms | 3,786 ms | 4,376 ms | 0 |

O ensaio de processo travado expôs um problema no prazo. Em cinco rodadas preliminares
a limpeza excedeu 750 ms nas cinco. Esperar 250 ms depois de detectar 500 ms de silêncio
consumia todo o tempo de recuperação. O vigia agora espera mais 100 ms e chama o encerramento
forçado. O auxiliar que assume recebe a lista do que o anterior deixou pressionado.

## O que foi medido

- Ubuntu 26.04 arm64 em VM descartável, cinco CPUs virtuais. Compilação de teste, um cenário
  de cada vez, um relógio monotônico. O teste usou duas instâncias do motor, rede de loopback
  e, no corte de tráfego, sinalizador e TURN de laboratório. A interrupção acontece depois
  de o aplicativo de B confirmar a descida da tecla.
- Os dispositivos são simulados. Os auxiliares usam o código do agente em threads com pipes.
  Ao acionar o encerramento forçado, a bancada invalida os dispositivos do auxiliar e fecha
  seu canal. O teste exige a limpeza mesmo sem evento de encerramento desse auxiliar.
- O coletor consulta a cada 2 ms. Os percentis abrangem todas as 100 observações de cada
  cenário, sem arredondar antes de ordenar e sem descontar a consulta. Não há semente
  aleatória de carga. Uma compilação foi iniciada na VM durante a parte final.
- A medida termina ao observar a soltura remota. Ela não mede a decisão local de F8,
  o instante exato da interrupção da admissão em A ou a latência de dispositivos físicos.
  O perfil B4 completo de [medição](../docs/medicao.md) continua pendente.

## Devolução da captura em A

A [segunda versão do ensaio](../crates/engine/tests/motor/recuperacao.rs)
registra também dois instantes em A. O primeiro é o retorno da chamada que
entregou a descida de F8 ao capturador simulado. Logo depois, um movimento
tem de ir para A ainda com F8 pressionada. O segundo é a primeira chamada
a `Capture::release` no dispositivo de A. Ela devolve o ponteiro e o foco.
O processo ainda pode consumir as solturas de teclas que estavam pressionadas
durante o controle. A medição de B continua terminando na consulta que vê a
tecla solta.

Na [série anterior ao ajuste](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52214721949/job/161466537969),
o runner Ubuntu 26.04 x64 executou cem sessões por causa de parada. Nas cem
paradas da interface, o tempo de devolução em A excedeu 500 ms. O p50 foi
592,474 ms, o p95 foi 592,855 ms e o p99 foi 593,269 ms. O mesmo ensaio teve
zero limpezas tardias em B. Medir só a soltura no destino ocultava o problema.

O [vigia](../crates/agent/src/vitals.rs) observava o último incremento
do contador depois que ele passava pelo motor. Só então contava mais
500 ms. O motor lê o contador da interface a cada 100 ms. O vigia lê os
três contadores a cada 25 ms. Agora ele reserva um ciclo de leitura para
notar a última mudança e outro para perceber o vencimento. A interface
também tem a reserva dos 100 ms do motor. Por isso o limite interno a
partir da observação é de 350 ms para a interface e de 450 ms para o
laço de rede e a thread principal do agente. Cada contador precisa avançar.
A validade dos pulsos e confirmações trocados com o par permanece em
[500 ms](../docs/protocolo-v1.md). Uma suspensão de todo o sistema pode
impedir até o vigia de executar. Os resultados do laboratório não dão
uma garantia de tempo real.

## Da espera pelo par à devolução da captura

Na primeira repetição com a reserva do vigia, as 400 sessões do
[Ubuntu 26.04 x64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52218165472/job/161477571068)
cumpriram os limites. O p99 de devolução após travar a interface caiu para
445,879 ms. No [Windows Server 2025 x64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52218165472/job/161477570908)
a soltura em B também ficou dentro de 750 ms nas 400 sessões. Em A, porém,
18 das cem interrupções de rede e 18 dos cem travamentos do processo
passaram de 500 ms. O p99 chegou a 503,278 ms e 504,214 ms, respectivamente.

No [primeiro ensaio no macOS 26](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52218165472/job/161489787232),
a devolução em A passou de 500 ms em 47 travamentos da interface, 28 do
processo e 21 cortes de rede, de cem sessões por caso. A limpeza de B
passou de 750 ms em 51 dos cem travamentos do processo. Durante a sessão,
a bancada do macOS passou a pedir ao sistema a mesma precisão de tempo
usada pelo adaptador nativo com a captura ativa.

Nos casos de corte da rede e travamento de B, o agente de A esperava uma
prova do par. A espera podia usar todos os 500 ms e ainda faltava voltar a
executar para liberar os dispositivos. Com a captura ativa o
[controlador](../crates/agent/src/control.rs) pede para acordar com 25 ms de
antecedência e encerra se a prova continuar ausente. O
[teste em tempo virtual](../crates/agent/src/ensaio.rs) deixa o agente
indicar o próximo instante em que precisa executar. Assim a própria
bancada não o acorda a cada milissegundo para mascarar uma espera longa.
O critério de validade de cada pulso continua o mesmo.

## Reprodução

```sh
cargo test --locked -p kkvm-engine --test motor recuperacao:: -- --ignored --nocapture --test-threads=1
```

O padrão é 100 rodadas por cenário. Para uma verificação curta, use `KKVM_AMOSTRAS=3`.
