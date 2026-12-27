# Como medimos

A bancada está em `crates/lab` e nunca entra no programa instalado.

## Três coisas diferentes

| Ponto | Significa | Não significa |
|---|---|---|
| aceito pela API | o sistema de B recebeu o evento | que um aplicativo o viu |
| entregue ao aplicativo | a janela de ensaio registrou a tecla ou o movimento | que a tela mudou |
| imagem exibida | o quadro com a mudança foi apresentado em A | |

Um relatório diz sempre de qual ponto a qual ponto mediu.

## Relógios

- **Tempo virtual**: simulações usam um relógio que só anda quando manda a simulação. A mesma semente
  reproduz as mesmas perdas, a mesma ordem e os mesmos números em qualquer máquina.
- **Um computador**: um relógio monotônico só.
- **Dois computadores**: medir um só sentido exige comparar os relógios antes e depois do ensaio, com
  dezenas de trocas em cada vez. A incerteza é metade da troca mais rápida mais metade da deriva. Um
  percentil só é aprovado se couber no limite **somado** à incerteza, e só é reprovado se passar do limite
  **descontada** a incerteza. No meio, ou sem calibração, o resultado é inconclusivo.

Metade da ida e volta não é uma medida em um só sentido e nunca é apresentada como se fosse.

## Perfis

| Perfil | Condição | Limite |
|---|---|---|
| B1 | cabo, ida e volta p95 ≤ 2 ms | evento → API p95 ≤ 5 ms, p99 ≤ 10 ms |
| B2 | Wi-Fi | p95 ≤ 12 ms, p99 ≤ 25 ms |
| B3 | mouse a 1000 Hz | captura p99 ≤ 200 µs por evento, sem alocação nossa |
| B4 | saída e falhas | tecla de saída p99 ≤ 50 ms, parada em 500 ms, B limpo em 750 ms |
| B5 | imagem 1080p60 em rede local | captura → exibição p95 ≤ 65 ms, entrada piora no máximo 2 ms |
| B6 | repouso e uso longo | < 1% de um núcleo parado, < 10% a 1000 Hz, memória estável em 2 h |
| B7 | ida e volta de 40 ms | evento → API p95 ≤ 30 ms |
| B8 | 100 mil transições sintéticas | nenhuma perdida, duplicada, invertida ou presa |

## Método

- Perdas de 0, 1 e 3%, variação de atraso de 0, 10 e 30 ms, reordenação, corte em um só sentido e
  saturação.
- Medidas contínuas: 30 s de aquecimento descartados e 5 repetições de 120 s.
- Percentis exatos, sobre todas as amostras.
- O relatório traz configuração, semente, repetições, amostras descartadas, custo do próprio coletor e a
  versão de cada sistema.
- Uma máquina ocupada com outro trabalho não produz medida de latência válida. Nesse caso o relatório
  diz isso.

## O que a bancada não faz

Não intercepta a entrada de outros programas para se instrumentar, não abre captura de tela em ensaio sem
imagem e não grava teclas, posições, imagens ou endereços. O tipo do relatório só tem campos para
configuração, contagens e percentis.
