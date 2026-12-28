# Retorno da tela na rede local

**V06 continua em aberto para dois computadores físicos.** O laboratório verificou
a captura, a compressão, a entrega, a decodificação, o desenho e o controle.
No Linux, uma cena sintética percorreu esse caminho todo em uma VM. A leitura da
superfície do visor termina antes da apresentação no monitor.

## Percursos verificados

| Percurso | Evidência | Limite do ensaio |
|---|---|---|
| Escolher ou cancelar, iniciar e encerrar a fonte no Windows | [Captura e seletor](video-win.md) | Windows Server com tela virtual e processamento em software |
| Abrir uma fonte no macOS e entregar os quadros | [Vídeo do macOS](video-mac.md) | Runner virtual, sem comprovação de qualidade em uma máquina de uso diário |
| Validar a escolha, abrir o PipeWire e obter H.264 ou VP8 | [Vídeo do Linux](video-linux.md) | Portal de ensaio, PipeWire e codecs reais |
| Levar uma cena numerada de um motor a outro e receber entrada em paralelo | [Medições de vídeo](benchmark-video.md) | Loopback em uma VM, até a imagem decodificada e, em série separada, até a leitura do visor |
| Mostrar a imagem na janela e posicionar o ponteiro | [Visor](../crates/ui/src/viewer.rs) e [coordenadas](../tests/coordinates) | Superfície de teste e imagens sintéticas |
| Retirar o monitor, mudar a geometria, pedir nova chave e perder o decodificador | [Sessão com imagem](../crates/engine/tests/motor/imagem.rs) | Adaptadores de teste |
| Reagir à saturação e recuperar a imagem | [Congestionamento](congestionamento.md) | Rede e relógio virtuais |

O teste de compatibilidade lê no decodificador de cada sistema as amostras numeradas
dos outros dois. Ele verifica a ordem e a integridade das cenas. Uma gravação curta
não cobre a negociação e a apresentação ao vivo entre duas máquinas.

## Como medir em uma bancada física autorizada

1. Use dois computadores dedicados, sem saída para a internet, e a janela de ensaio.
   Registre sistema, taxa do monitor, escala, codec, aceleração e resolução realmente entregue.
2. Pareie pelas duas telas. Peça a imagem, autorize a fonte de ensaio e confirme a tecla
   de saída local. Não use uma janela com dados pessoais.
3. Calibre os relógios antes e depois de cada repetição segundo o
   [método de medição](../docs/medicao.md). Associe a origem do quadro à apresentação
   efetiva no destino. Registre a incerteza, os descartes e o custo do coletor.
4. Meça com e sem vídeo, descarte os 30 s iniciais e repita cinco vezes por 120 s.
   Para B5, exija 1080p60, p95 de até 65 ms com a incerteza e acréscimo de no
   máximo 2 ms na entrada. Separe as fases em que a adaptação reduziu a imagem.
5. Interrompa a imagem e a sessão. Confira a soltura do que estava pressionado,
   a devolução do controle local e a necessidade de novo aceite. Inverta os papéis.
6. Guarde só configuração, contagens e percentis. Atualize a
   [matriz local](lan-matrix.csv) com o relatório da direção realmente medida.
