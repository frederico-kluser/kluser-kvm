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
| `09` | Video | 0 | operação `u8`, fluxo `u16`, largura `u16`, altura `u16` |
| `20` | MotionRelative | 1 | última transição enviada `u32`, total X `i64`, total Y `i64` |
| `21` | MotionAbsolute | 1 | última transição enviada `u32`, geometria `u16`, monitor `u8`, X `u32`, Y `u32` |
| `30` | Pulse | 2 | desafio `u64`, eco `u64`, espera do eco em µs `u32`, Sync visto `u32`, transição aplicada `u32`, movimento aplicado `u32` |

Fase: 1 desce, 0 sobe. Rolagem é positiva para cima e para a direita.

Motivos de `Stop`: 1 tecla de saída em quem controla, 2 parada em quem recebe, 3 autorização retirada,
4 prazo, 5 captura perdida, 6 aplicação perdida, 7 fila saturada, 8 violação do protocolo, 9 sessão
gráfica trocada ou bloqueada, 10 incompatível, 11 conflito com uso local, 12 processo auxiliar perdido.

## Como as vias se encaixam

O movimento 51 termina em X=420 e o clique 9 acontece ali. O movimento 52, em X=470, já pertence ao
intervalo depois do clique e diz isso no campo “última transição enviada = 9”.

- Se o 52 chega antes do clique 9, quem recebe o retém.
- Quando o clique chega, a âncora leva o ponteiro a 420, o botão desce ali e só então o 52 é aplicado.
- O 51 atrasado é ignorado, porque a âncora já o incluiu.
- Um movimento retido por mais de 250 ms sem a transição correspondente encerra a sessão.

Como os totais são cumulativos, perder um movimento não perde deslocamento: o próximo já o inclui. O
último é reenviado algumas vezes até ser confirmado pelo pulso.

## Prazos

- Um pulso a cada 100 ms de cada lado, e um `Sync` a cada 100 ms pela via confiável.
- Um pulso só conta se devolver um desafio mais novo que o último devolvido e emitido há menos de
  500 ms. Pulsos repetidos ou atrasados não renovam nada.
- Sem eco, sem confirmação dos nossos `Sync` ou sem os `Sync` do par por 500 ms, o lado encerra.
- Quem recebe tem o mesmo prazo no processo que opera a entrada, então solta tudo mesmo se o resto do
  programa morrer.

## Compatibilidade

Campos não crescem dentro de uma versão. Um recurso novo entra como tipo opcional, a partir de `0x80`,
ou como versão nova, negociada antes de abrir os canais.
