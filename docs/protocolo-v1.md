# Protocolo de entrada, versão 1

Contrato dos pacotes que trafegam depois que as duas pontas já se autenticaram e quem recebe
autorizou. A implementação está em `crates/wire`, os vetores em `fixtures/wire`, e o encaixe entre as
vias em `crates/input-flow`.

## Vias

| Via | Rótulo | Entrega | Conteúdo |
|---|---|---|---|
| 0 | `input.v1` | confiável, em ordem | transições de tecla e botão, rolagem, controle de sessão, geometria |
| 1 | `motion.v1` | sem ordem, sem retransmissão | posição do ponteiro, sempre cumulativa |
| 2 | `health.v1` | sem ordem, sem retransmissão, nos dois sentidos | desafios, ecos e progresso |

Um pacote em uma via que não é a sua encerra a sessão, assim como qualquer canal além destes três.

A entrega da via 0 é feita por nós, sobre um canal sem retransmissão, com oito bytes próprios à frente de
cada pacote. O motivo e os números estão em [`adr/rtc.md`](adr/rtc.md).

## Cabeçalho

Doze bytes, little-endian. Nenhum pacote passa de 256 bytes.

| Bytes | Campo | Regra |
|---|---|---|
| 0 | versão | 1. Outra versão encerra com `Incompatible` |
| 1 | tipo | ver abaixo. De `0x80` em diante, desconhecido é ignorado e contado |
| 2–3 | tamanho do corpo | exato para o tipo. Sobra ou falta é erro |
| 4–7 | geração | a do controle vigente. Outra encerra |
| 8–11 | sequência | contagem própria de cada via |

Números que não correspondem a um valor definido são erro, nunca são ajustados para o mais próximo.

## Âncora

Tecla, botão e rolagem dizem **onde o ponteiro estava** quando aconteceram.

| Forma | Campos |
|---|---|
| `0` relativa | sequência do último movimento já somado (`u32`), total X (`i64`), total Y (`i64`) |
| `1` absoluta | sequência (`u32`), geometria (`u16`), monitor (`u8`), X (`u32`), Y (`u32`) |

Totais relativos contam 1/256 de pixel desde o início da geração. Posições absolutas vão de 0 a
`u32::MAX` sobre o monitor.

## Tipos

| Tipo | Nome | Via | Corpo |
|---|---|---|---|
| `01` | Activate | 0 | modo do ponteiro: 0 relativo, 1 absoluto |
| `02` | Activated | 0 | modo aceito |
| `03` | Key | 0 | âncora, página HID `u16`, uso HID `u16`, fase `u8` |
| `04` | Button | 0 | âncora, botão `u8` de 1 a 16, fase `u8` |
| `05` | Scroll | 0 | âncora, dx `i32`, dy `i32`, unidade: 0 = 120 por entalhe, 1 = 1/256 de pixel |
| `06` | Sync | 0 | contador `u32`, crescente |
| `07` | Stop | 0 | motivo `u16` |
| `08` | Geometry | 0 | geometria `u16`, quantidade `u8`, um monitor |
| `09` | Video | 0 | passo `u8` e o que ele leva, descrito em [Imagem da tela](#imagem-da-tela) |
| `20` | MotionRelative | 1 | última transição enviada `u32`, total X `i64`, total Y `i64` |
| `21` | MotionAbsolute | 1 | última transição enviada `u32`, geometria `u16`, monitor `u8`, X `u32`, Y `u32` |
| `30` | Pulse | 2 | desafio `u64`, eco `u64`, espera do eco em µs `u32`, Sync visto `u32`, transição aplicada `u32`, movimento aplicado `u32` |

Fase: 1 desce, 0 sobe. Rolagem é positiva para cima e para a direita.

Motivos de `Stop`: 1 tecla de saída em quem controla, 2 parada em quem recebe, 3 autorização retirada,
4 prazo, 5 captura perdida, 6 aplicação perdida, 7 fila saturada, 8 violação do protocolo, 9 sessão
gráfica trocada ou bloqueada, 10 incompatível, 11 conflito com uso local, 12 processo auxiliar perdido, 13 imagem
da tela perdida.

## Como as vias se encaixam

O movimento 51 termina em X=420 e o clique 9 acontece ali. O movimento 52, em X=470, já pertence ao
intervalo depois do clique e diz isso no campo “última transição enviada = 9”.

- Se o 52 chega antes do clique 9, quem recebe o retém.
- Quando o clique chega, a âncora leva o ponteiro a 420, o botão desce ali e só então o 52 é aplicado.
- O 51 atrasado é ignorado, porque a âncora já o incluiu.
- Um movimento retido por mais de 250 ms sem a transição correspondente encerra a sessão.

Como os totais são cumulativos, perder um movimento não perde deslocamento: o próximo já o inclui. O
último é reenviado algumas vezes até ser confirmado pelo pulso.

Pelo mesmo motivo, quem controla pode mandar menos amostras sem perder nada, e faz isso quando a rede aperta. O
normal é uma por milissegundo, ou uma a cada oitavo da ida e volta se a rota é longa, até 4 ms. Se os pulsos mostram
uma fila que não passa, o intervalo dobra até chegar a 8 ms, e volta aos poucos depois que ela acaba. Mil amostras por
segundo gastam 1,2 Mbit/s, e em uma rede estreita elas tomariam a vez das teclas.

Para distinguir variação de uma fila pequena, o emissor compara o menor e o maior
tempo de três pulsos. Em cinco grupos nos últimos 15 segundos, se houve ao menos
uma resposta até 5 ms acima da rota livre e a diferença entre as respostas passou
de 10 ms em cada grupo, considera que o atraso oscila. Nesse caso, espera uma
ida e volta mínima acima de 16 ms no grupo para frear. Uma fila maior continua
freando na primeira decisão. A regra só afeta a frequência do movimento.

## Imagem da tela

Os quadros não passam por estas vias. Aqui só se combina quando eles existem, com quatro passos:

| Passo | Quem envia | Corpo depois do passo |
|---|---|---|
| `1` Ask | quem controla | decodifica H.264 `u8`, decodifica VP8 `u8` |
| `2` Show | quem recebe | número `u16`, formato `u8` (1 H.264, 2 VP8), depois de `u32`, tem lugar `u8` e, se tiver, X `i32`, Y `i32`, largura `u32` e altura `u32` |
| `3` Ready | quem controla | número `u16` |
| `4` End | os dois | número `u16`, motivo `u8`: 1 desligada, 2 permissão retirada, 3 nenhum formato em comum, 4 falha |

- Cada `Ask` abre uma tentativa, e só há uma de cada vez. O número é a posição do pedido na conexão, a partir de 1, então
  os dois lados o conhecem sem combinar. Um passo ou um quadro de um número encerrado é descartado, mesmo que chegue
  depois.
- A tentativa só começa antes de o controle ser pedido, e quem recebe não o admite com o seletor aberto. Sem isso, quem
  controla poderia clicar no seletor pela pessoa.
- A escolha do que mostrar é da pessoa em quem recebe, no seletor do sistema dela. Se ela o fecha, a resposta é `End` com
  motivo 1, e não há `Show`.
- Quem recebe usa o primeiro formato que sabe codificar entre os do `Ask`. Sem nenhum em comum, responde `End` com motivo
  3, e o controle segue sem imagem.
- Sem a permissão da imagem, ou depois de retirada, a resposta a um `Ask` é `End` com motivo 2.
- Nenhum quadro sai antes de `Ready`, e o primeiro pode ser decodificado sozinho.
- O lugar usa as unidades de `Geometry`. Sem ele, o ponteiro continua relativo, porque não dá para saber onde um clique
  na imagem cairia.
- `Show` repetido com o mesmo número diz que o monitor mudou de lugar ou de tamanho. Os quadros param até a resposta, um
  novo `Ready` para cada `Show`, e recomeçam por um que se decodifica sozinho. Assim nenhuma imagem do lugar novo aparece
  antes de quem controla saber dele.
- “Depois de” é o tempo RTP do último quadro enviado antes daquele `Show`, em 32 bits que dão a volta. Os quadros viajam
  por outro caminho e podem atrasar: um com tempo até este ainda mostra o lugar anterior, e nenhum clique vale sobre ele.

## Prazos

- Um pulso a cada 100 ms de cada lado, e um `Sync` a cada 100 ms pela via confiável.
- Um pulso só conta se devolver um desafio mais novo que o último devolvido e emitido há menos de
  500 ms. Pulsos repetidos ou atrasados não renovam nada.
- Cada lado encerra em até 500 ms sem eco, sem confirmação dos nossos `Sync` ou sem os `Sync` do par.
  Quem controla pede o fim da captura aos 475 ms sem progresso para deixar 25 ms entre
  o vencimento da espera e o retorno do teclado e do mouse. A regra de validade dos pulsos
  é a mesma nas duas pontas.
- Quem recebe tem o mesmo prazo no processo que opera a entrada, então solta tudo mesmo se o resto do
  programa morrer.

## Compatibilidade

Campos não crescem dentro de uma versão. Um recurso novo entra como tipo opcional, a partir de `0x80`,
ou como versão nova, negociada antes de abrir os canais.
