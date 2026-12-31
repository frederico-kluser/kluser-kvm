# Medições do vídeo

Os números têm pontos finais diferentes. O teste em tempo virtual termina na chegada do
quadro completo. Na VM Linux, medimos até a decodificação e, em outra série,
até a leitura da superfície do visor. A
[prova entre duas telas](m2-video-lan.md) precisa medir também a apresentação.

## Transporte em tempo virtual

A mesma simulação de [entrada](benchmark-input.md) executou cinco repetições de 120 s
após 30 s de aquecimento cada. Cabo de 1 Gbit/s por sentido, RTT de 1 ms, sem perda,
sementes 4202 a 4206. A fonte VP8 sintética produz 1080p60 com custo de compressão
fixado em 8 ms. O modelo de transporte é o do aplicativo.

| Intervalo | Amostras | p50 | p95 | p99 | Máximo |
|---|---:|---:|---:|---:|---:|
| Captura até o quadro recebido | 36.000 | 9,21 ms | 9,67 ms | 9,75 ms | 18,26 ms |

O p95 da entrada permaneceu em 0,50 ms com e sem imagem nesse modelo. Fazem parte
da conta as filas e a entrega dos pacotes. Ficam de fora o custo de um codec
nativo, a decodificação e a apresentação.

## Fonte e codecs no Linux

Bancada em uma VM Ubuntu 26.04.1 LTS arm64, cinco CPUs virtuais, GStreamer 1.28.2 e
PipeWire 1.6.2. O barramento, o serviço de mídia e a fonte de vídeo eram privados.
O portal era um dublê. O teclado era simulado. A entrada local de saída e o fim
da sessão foram conferidos depois do tráfego.

### Duas horas de sessão contínua

Em 27 de dezembro de 2026, dois motores usaram a rede interna da VM. A fonte
`videotestsrc` enviou barras de cor SMPTE de 640 × 360 a 30 Hz ao PipeWire.
Cada lado abriu seu processo de vídeo. Um toque por segundo conferiu a ordem
da descida e da soltura no outro lado. No fim, F8 encerrou as duas pontas.

| Medida | Resultado |
|---|---:|
| Duração solicitada | 7.200 s |
| Duração do teste, com preparação e encerramento | 7.202,22 s |
| Quadros que avançaram no visor | 215.952 |
| Verificações de entrada concluídas | 7.200 |
| Intervalos de um segundo sem avanço do vídeo | 0 |
| Entrada até observar a soltura no aplicativo simulado, p50 / p95 / p99 | 2,381 / 3,034 / 5,889 ms |

O ensaio leu o contador do visor uma vez por segundo. A diferença entre o
total e 30 × 7.200 inclui as extremidades da observação. Não se pode atribuir
essa diferença inteira a perdas na rede. Os tempos da entrada incluem a consulta
da bancada. Houve outras compilações durante esta sessão. A série vale para
continuidade e memória e não aprova a latência em máquinas reais.

A cada dez segundos, o ensaio somou o RSS do processo de teste e dos auxiliares
de vídeo no Linux. São 720 leituras, sem descarte, em grupos de dez minutos.
Páginas compartilhadas podem entrar mais de uma vez. O PipeWire, o compositor
e o gerador da fonte ficam fora da soma.

| Intervalo desde o início | Amostras por grupo | RSS p50 por grupo | RSS p95 por grupo |
|---|---:|---:|---:|
| 0 a 20 min, dois grupos | 60 | 185.448 KiB | 185.448 KiB |
| 20 a 30 min, um grupo | 60 | 185.440 KiB | 185.448 KiB |
| 30 a 120 min, nove grupos | 60 | 185.440 KiB | 185.440 KiB |

Não houve crescimento sustentado do RSS. Depois do encerramento não restaram
processos do ensaio, auxiliares, gerador ou serviços de mídia na VM.

### Cena numerada de pouco movimento

Na primeira prova de 120 s, uma cena de 1920 × 1080 a 60 Hz variava somente
o número do quadro. A adaptação baixou a resolução e a frequência. O visor
recebeu 3.601 imagens novas e nenhuma em 1080p. O p95 da origem até a imagem
decodificada foi 33,23 ms, o p99 foi 34,69 ms. O p95 da entrada ficou em
1,43 ms sem imagem e 1,46 ms com imagem, 1.200 toques em cada condição.
A diferença antes de arredondar foi 31,17 µs. Houve 30 s de aquecimento por
condição, 1.511 amostras descartadas e custo do coletor de 27 ns. Essa prova
motivou a cena com movimento contínuo.

### Movimento contínuo até o decodificador

A [fonte](../apps/imagem-linux/tests/portal/perfil.rs) escreve nas células da
cena o instante monotônico em microssegundos e seu complemento antes de enviar
cada imagem ao PipeWire. Faixas com conteúdo novo se deslocam sem cobrir o
centro dessas células. O outro motor confere o número e a integridade dos
pixels depois da decodificação. Os dois processos consultam o mesmo relógio.
A medição inclui a preparação dos pixels e a espera até a leitura.

Foram cinco pares de sessões de 150 s em modo otimizado. Alternamos qual
condição vinha primeiro e descartamos os 30 s iniciais de cada sessão.
Um toque a cada 100 ms deveria produzir uma descida e uma soltura em ordem.
A bancada consultou o destino a cada 1 ms. O coletor custou 26 ns e o
aquecimento descartou 8.421 amostras. Semente 0, rede interna da VM sem
atraso ou perda programados. O hospedeiro executava também uma simulação
de entrada. Os tempos caracterizam esta execução de laboratório.

| Intervalo | Amostras | p50 | p95 | p99 | Máximo |
|---|---:|---:|---:|---:|---:|
| Toque até a soltura, sem imagem | 6.000 | 1,41 ms | 2,94 ms | 4,78 ms | 37,81 ms |
| Toque até a soltura, com imagem | 6.000 | 1,40 ms | 2,40 ms | 3,24 ms | 23,67 ms |
| Fonte até a imagem decodificada | 20.703 | 45,31 ms | 59,52 ms | 62,78 ms | 148,78 ms |

A diferença do p95 da entrada foi de −540,67 µs. Ela ficou dentro da margem de
2 ms e não permite concluir que o vídeo acelerou a entrada. Os totais de
quadros novos nos cinco períodos úteis foram 3.598, 3.598, 3.993, 3.599 e
5.915. Houve 20.549 quadros em 1920 × 1080 e 154 em resolução reduzida.
A consulta não perdeu atualizações do visor nem leu números repetidos entre
as atualizações. Quadros descartados antes de chegar ao visor ficam fora
dessa contagem.

A fonte ofereceu 60 Hz. A bancada recebeu 34,5 quadros novos por segundo na
média dos 600 s úteis. Só em alguns intervalos chegaram 600 quadros em 10 s.
**A sessão não sustentou 1080p60.** O p95 abaixo de 65 ms até a decodificação
também não comprova o objetivo de apresentação de B5.

Em uma VM descartável com as [dependências de compilação](../docs/build.md),
use o mesmo perfil para repetir a série.

```sh
KKVM_VM_DESCARTAVEL=1 KKVM_PERFIL_VIDEO=completo ci/imagem-linux.sh
```

### Verificação do desenho

Na série com movimento, uma queda brusca na estimativa de banda revelou um
problema de compressão. A leitura de um quadro em 900p encontrou uma marca
alterada após a redução para 250 kbit/s. O ajuste de cadência e o controle de
taxa do x264 passaram pela [regressão de 36.000 quadros](video-linux.md#queda-de-banda).
O leitor continuou conferindo as mesmas cores e números.

Em duas execuções de diagnóstico de 40 s cada na VM arm64, instrumentamos a
espera pela conclusão do desenho em uma cópia de ensaio do renderizador.
O driver de software do Mesa usou duas threads. Em ambas, o visor recebeu
1080p e a entrada foi simulada. Para comparar o custo de desenhar a janela,
usamos as últimas 100 leituras de cada execução. O p95 da espera pelo desenho
foi de 71,56 ms na primeira e 41,22 ms na segunda. O p95 da etapa posterior,
a transferência dos pixels para a memória, foi de 3,69 e 3,24 ms.

Na segunda execução o [shader do visor](../crates/ui/src/viewer.wgsl) usou uma
amostra no centro de cada pixel quando o desenho não reduziu a imagem. O
filtro de redução continuou ativo nos tamanhos menores. O NV12 já tem as duas
componentes de cor no mesmo plano. O I420 continua usando os três planos.
Os [testes do visor](../crates/ui/src/viewer.rs) verificaram a cena nas
64 combinações de tamanho, formato, espaço de cor, faixa de valores e
superfície. A prova de nitidez conferiu os 64.000 pixels de uma imagem em
tamanho original. As duas séries curtas servem para diagnóstico.

### Da fonte ao visor do aplicativo

Na segunda série, cada um dos dez períodos abriu também
[o painel do aplicativo](../crates/workbench/src/surface.rs) em uma área de
1960 × 1280 pixels, sem janela do sistema. O painel recebeu a tela atualizada
pelo motor. A [sonda](../apps/imagem-linux/tests/portal/superficie.rs) desenhou
a interface a cada 200 ms e leu os pixels da superfície do wgpu de volta
à memória. O driver Vulkan de software do Mesa usou duas threads.
O teste conferiu a ausência do visor sem autorização, a ordem das marcas de
tempo, o complemento de cada número e o avanço dos quadros. Nenhuma leitura
do painel foi gravada em disco.

O instante final é o fim da cópia de volta. Isso inclui renderizar a janela
e transferir os pixels, mesmo quando o usuário de um monitor físico não precisaria
dessa cópia. A sonda faz até cinco leituras por segundo. Ela não mede o ritmo
de atualização de um monitor. A cadência de quadros recebidos vem da consulta
separada à imagem decodificada no motor. A comparação de entrada mantém o
painel ativo nas duas condições. A medida de desenho e leitura começa ao
atualizar o painel e termina depois de conferir os pixels. Esse custo já
está incluído na medida que começa na fonte.

```sh
KKVM_VM_DESCARTAVEL=1 KKVM_PERFIL_VIDEO=completo KKVM_SUPERFICIE=1 \
  LP_NUM_THREADS=2 VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json \
  ci/imagem-linux.sh
```

Ajuste o caminho do driver se a instalação do Mesa for diferente. A opção
`KKVM_PERFIL_VIDEO=curto` verifica o funcionamento da bancada em duas
repetições curtas. Use `completo` para as medições de cinco repetições.
