# Desempenho da entrada

Os perfis B1, B2 e B7 ficaram dentro dos limites **na rede simulada**. A prova mais
severa, com 3% de perdas e variação de 30 ms, excedeu o limite de Wi-Fi. Nenhuma
linha desta página mede o trajeto de um dispositivo físico até outro computador.

## Transporte e aplicação simulada

Em 27 de dezembro de 2026, usamos uma VM Ubuntu 26.04 arm64, Rust 1.98.1 e o
[ensaio de perfis](../crates/transport/tests/congestionamento/perfis.rs) em modo
otimizado. O relógio avançou em tempo virtual, inclusive nas filas, perdas e
retransmissões. O intervalo começa na criação do movimento ou da transição
e termina quando o receptor simulado informa a aplicação. Um movimento acumulado
pode confirmar várias amostras. O teste não estima o tempo de ida com metade do RTT.

Cada linha agrega cinco repetições de 120 s com as sementes 4202 a 4206. Descartamos
os primeiros 30 s de cada uma. A tabela traz p50, p95 e p99 em milissegundos, sobre
todas as amostras do período útil. A coluna de pulsos dá o p95 da ida e volta.

| Perfil | Pulsos | Movimentos | p50 / p95 / p99 | Transições | p50 / p95 / p99 |
|---|---:|---:|---:|---:|---:|
| B1, cabo | 1,00 | 600.005 | 0,50 / 0,50 / 0,50 | 14.991 | 0,50 / 0,50 / 0,50 |
| B2, Wi-Fi | 21,36 | 600.002 | 5,69 / 10,86 / 14,22 | 14.991 | 7,12 / 11,56 / 12,01 |
| B1 com vídeo sintético | 1,00 | 600.005 | 0,50 / 0,50 / 0,50 | 14.991 | 0,50 / 0,50 / 0,50 |
| B7, RTT de 40 ms | 40,00 | 600.006 | 21,00 / 23,00 / 23,00 | 14.991 | 20,00 / 20,00 / 20,00 |
| Wi-Fi com perda de 3% | 61,17 | 599.973 | 18,37 / 31,16 / 35,69 | 14.988 | 15,91 / 29,51 / 32,73 |

| Perfil | Atraso por sentido | Variação | Perda | Pacotes perdidos¹ | Amostras excluídas² | Coletor |
|---|---:|---:|---:|---:|---:|---:|
| B1 | 0,5 ms | 0 ms | 0% | 0 | 153.759 | 26 ns |
| B2 | 2 ms | 10 ms | 1% | 13.856 | 153.740 | 28 ns |
| B1 com vídeo | 0,5 ms | 0 ms | 0% | 0 | 153.759 | 27 ns |
| B7 | 20 ms | 0 ms | 0% | 0 | 153.650 | 27 ns |
| Perda de 3% | 2 ms | 30 ms | 3% | 14.222 | 153.654 | 26 ns |

¹ Inclui o aquecimento. ² Movimentos e transições do aquecimento. O cabo e B7
têm 1 Gbit/s por sentido. Os dois perfis de Wi-Fi compartilham 100 Mbit/s.

A primeira medição de B2 deu p95 de 16,04 ms para movimento. Antes, três
respostas lentas bastavam para reduzir a frequência de envio mesmo quando a
rota ficava livre repetidamente. A [cadência](../docs/protocolo-v1.md) considera
essa variação. Os [testes](../crates/input-flow/tests/cadencia.rs) exigem que uma
fila persistente continue reduzindo o tráfego. Há também uma
[prova de saturação com vídeo](congestionamento.md).

## Captura e custo do processo

Na prova isolada da função de captura, um contador de alocações por thread
registrou **zero alocações** em 20 mil chamadas de movimento com uma transição
de tecla a cada oito. No macOS arm64, em modo otimizado, o p50 foi 41 ns e
o p99 foi 42 ns. São tempos da função Rust com entrada simulada, sem o
driver, a fila do sistema ou o processo remoto. O ensaio inclui a consulta
ao relógio e serve principalmente para detectar alocações no trecho crítico.

Na VM arm64 do Ubuntu, o teste com os dois motores e os processos simulados
em threads mediu o intervalo entre chamar a mesa virtual e a função retornar.
Foram 600.000 movimentos úteis após excluir 150.000 do aquecimento. O p50 foi
14,50 µs, o p95 foi 23,67 µs e o p99 foi **42,62 µs**, dentro de B3 na simulação.
O máximo chegou a 5,04 ms. O gerador atrasou ao menos 1 ms em 1.182 emissões
úteis. O coletor levou 32 ns por amostra.

| Repetição | Repouso | Movimento a 1.000 Hz |
|---|---:|---:|
| 1 | 2,858% | 42,914% |
| 2 | 2,857% | 42,693% |
| 3 | 2,850% | 43,344% |
| 4 | 2,895% | 45,649% |
| 5 | 2,604% | 38,568% |
| **CPU sobre o tempo total útil** | **2,813%** | **42,633%** |

A porcentagem corresponde a um núcleo. O processo de teste reúne as duas pontas,
o gerador de eventos, os sinais de vida das interfaces e as threads que copiam
dados entre canais para simular a morte de um agente. Esses valores ultrapassam
os limites de B6. Dividir a soma por dois não identifica o custo de cada computador.

## CPU por computador simulado

Uma [segunda bancada](../tests/e2e/lan-sim/tests/sessoes/custo.rs) mede quatro
processos separados na mesma máquina. Cada lado tem um painel com o motor e um
agente de entrada. O painel simulado processa a interface a cada 100 ms. A
controla, B recebe. A sessão usa a rede de loopback e não transmite vídeo.

Foram cinco sessões em modo otimizado. Para cada condição e sessão, a bancada
descartou 30 s e mediu 120 s. São 600 s úteis em repouso e 600 mil movimentos a
1.000 Hz por série. O teste conferiu o deslocamento total e a saída com F8 nos
dois lados. A porcentagem de um núcleo é a soma dos tempos de CPU de cada
processo divididos pelos respectivos tempos observados. A última coluna
desconta apenas a thread que gera a entrada sintética no agente.

| Ambiente e lado | Repouso | Painel ativo | Agente ativo | Soma em movimento | Sem gerador |
|---|---:|---:|---:|---:|---:|
| Ubuntu x64, A, antes | 0,788% | 6,952% | 4,619% | 11,571% | 10,321% |
| Ubuntu x64, B, antes | 0,790% | 6,206% | 2,152% | 8,357% | 8,357% |
| Ubuntu x64, A, depois | 0,725% | 2,684% | 3,041% | 5,726% | 4,876% |
| Ubuntu x64, B, depois | 0,727% | 2,850% | 1,235% | 4,085% | 4,085% |
| Ubuntu x64, mesma VM, A, antes | 0,679% | 3,224% | 2,996% | 6,220% | 5,394% |
| Ubuntu x64, mesma VM, B, antes | 0,679% | 2,732% | 1,192% | 3,924% | 3,924% |
| Ubuntu x64, mesma VM, A, depois | 0,526% | 2,614% | 3,092% | 5,706% | 4,817% |
| Ubuntu x64, mesma VM, B, depois | 0,526% | 2,769% | 1,204% | 3,973% | 3,973% |
| macOS arm64, A, antes | 0,650% | 5,086% | 2,284% | 7,370% | 6,523% |
| macOS arm64, B, antes | 0,664% | 4,043% | 0,999% | 5,041% | 5,041% |
| macOS arm64, A, depois | 0,874% | 7,281% | 3,483% | 10,764% | 9,470% |
| macOS arm64, B, depois | 0,895% | 6,321% | 1,542% | 7,863% | 7,863% |
| macOS arm64, execução separada, A, antes | 1,279% | 11,625% | 5,157% | 16,782% | 14,852% |
| macOS arm64, execução separada, B, antes | 1,323% | 9,813% | 2,165% | 11,978% | 11,978% |
| macOS arm64, execução separada, A, depois | 1,122% | 10,844% | 4,999% | 15,843% | 13,995% |
| macOS arm64, execução separada, B, depois | 1,152% | 9,289% | 2,115% | 11,404% | 11,403% |
| Windows Server 2025 x64, A, envio até 1.000 Hz | 0,833% | 6,976% | 5,878% | 12,854% | 10,578% |
| Windows Server 2025 x64, B, envio até 1.000 Hz | 0,836% | 7,351% | 2,620% | 9,971% | 9,971% |
| Windows x64, mesmo runner, A, antes | 0,729% | 3,568% | 3,805% | 7,372% | 6,133% |
| Windows x64, mesmo runner, B, antes | 0,656% | 4,378% | 1,747% | 6,125% | 6,125% |
| Windows x64, mesmo runner, A, depois | 0,568% | 3,117% | 3,471% | 6,588% | 5,508% |
| Windows x64, mesmo runner, B, depois | 0,581% | 4,279% | 1,589% | 5,867% | 5,867% |

No [primeiro ensaio no Ubuntu 26.04](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52186759596/job/161376820211),
A ficou acima da meta mesmo descontando o gerador. Houve 20 emissões atrasadas
pelo menos 1 ms nesse runner. Na
[segunda execução do Ubuntu](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52195272732/job/161404174199),
houve sete atrasos. Os dois lados ficaram abaixo de 1% em repouso e de 10% em
movimento, mesmo com o custo do gerador. Cada execução usou um runner distinto.

Na [comparação no mesmo runner Ubuntu](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52198921856/job/161415941990)
o custo total de A em movimento caiu 0,514 ponto percentual e o de B
subiu 0,049. Em repouso, o custo de cada lado caiu 0,153 ponto. O gerador
atrasou pelo menos 1 ms em nove movimentos antes da mudança e em dez depois.
As duas versões cumpriram os limites de CPU nesse ambiente. A diferença
entre as duas primeiras execuções em VMs distintas é maior que a observada
sob as mesmas condições, por isso não atribuímos toda ela ao código.

No macOS foram 2.791 emissões atrasadas na
primeira série e 1.028 na segunda. A máquina executava outras cargas de
laboratório, inclusive uma VM. A segunda série teve custo maior em ambos os
processos e também no gerador. O valor bruto de A ficou acima de 10% e o
valor corrigido ficou abaixo. As duas séries locais servem como referência
de desenvolvimento. Para comparar as versões, é preciso isolar a carga.
Nenhuma das séries inclui o driver de um dispositivo físico.

Em 28 de dezembro, repetimos a comparação local em macOS arm64 com a
mesma bancada simulada. A máquina continuou em uso e uma transferência de
disco coincidiu com o fim da segunda execução. A série da versão anterior
levou 1.523,73 s e a nova levou 1.523,92 s. O gerador atrasou pelo menos
1 ms em 1.812 e 2.409 emissões, respectivamente. Os dois lados excederam os
dois limites em ambas as execuções. A mudança na carga impede atribuir a
diferença ao código.

No [runner Windows Server 2025](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52198921856/job/161415942240)
a primeira série terminou em 1.532,63 s. Com a solicitação de relógio de
1 ms, 487 movimentos começaram pelo menos 1 ms após o instante programado.
A atingiu a meta em repouso e ultrapassou os 10% em movimento mesmo sem o
gerador. B ficou perto desse limite. Essa primeira versão do Windows lia os
eventos do agente em uma thread própria.

Na [comparação no mesmo runner Windows Server 2025](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52205901181/job/161438228589),
a versão com a thread própria levou 1.532,30 s e a nova levou 1.532,43 s.
Contamos respectivamente 193 e 183 emissões com atraso de pelo menos 1 ms.
As duas versões ficaram abaixo de 10% de um núcleo em movimento e de 1%
em repouso nos dois lados. A variação entre runners foi maior que a diferença
entre as versões. Para avaliar a mudança, compare as linhas do mesmo runner.

O [motor](../crates/engine/src/process.rs) passou a esperar pelos eventos do
agente junto com os soquetes. Isso remove uma troca de thread e uma fila no
caminho de cada evento. No Unix, o pipe é anônimo. No Windows, o processo
pai abre as duas pontas de um pipe de instância única, com nome aleatório,
sem clientes remotos e sem reabertura. Só a ponta de escrita é passada ao
agente. Os limites da captura e da transmissão continuam iguais.

## Saída e integridade

- **B4**. A [recuperação](recuperacao.md) inclui cem interrupções de cada
  tipo, inclusive cem saídas com uma tecla ainda aplicada. O p99 da saída
  até a soltura no destino simulado foi 4,376 ms. Os ensaios de dispositivo
  e de admissão local têm pontos de medição próprios.
- **B8**. A [série de cem sessões](lan-sim.md) comparou 108.094 transições
  com a sequência esperada, incluindo arraste, perda de rede e troca de papéis.
  A [série em dois computadores no Wi-Fi](lan-dupla.md#integridade-com-troca-de-papéis-no-wi-fi)
  comparou mais 100.014 transições com entrada sintética. Nenhuma das séries
  teve perda, repetição, inversão ou tecla presa.

## Como repetir

Execute a carga de CPU sozinha em uma VM Linux descartável. Os perfis de rede
usam o relógio virtual. Estes comandos não capturam os dispositivos da máquina.

```sh
cargo test --locked --release -p kkvm-transport --test congestionamento perfis_de_entrada_e_video -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p kkvm-guard --test saida retorno_de_captura_nao_aloca -- --nocapture
cargo test --locked --release -p kkvm-engine --test motor cpu_e_captura_a_mil_hz -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p kkvm-lan-sim --test sessoes custo_por_computador_a_mil_hz -- --ignored --nocapture --test-threads=1
```

Para aprovar Q01 faltam os pares físicos e a calibração entre relógios do
[método de medição](../docs/medicao.md). Uma VM ocupada ou uma rota virtual
não resolve essa etapa.
