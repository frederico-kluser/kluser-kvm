# Imagem da tela

Quem controla pode ver a tela de quem recebe. É opcional, começa desligada e vale só naquela sessão. Os passos que
os dois computadores trocam para combiná-la estão em [protocolo-v1.md](protocolo-v1.md#imagem-da-tela).

## Quem decide

1. Quem controla marca “Pedir também a imagem da tela”.
2. Quem recebe vê o pedido com a imagem desmarcada, e pode permitir só o teclado e o mouse.
3. Se a permitir, o sistema de quem recebe abre o seletor dele, e a pessoa escolhe o monitor. O programa não escolhe por
   ela, não abre captura sem o seletor e não troca de monitor sozinho.
4. O controle só começa depois da escolha. Com o seletor aberto, quem controla poderia responder por ela.
5. Qualquer um dos dois desliga a imagem quando quiser. Se quem recebe a desliga, ela não volta naquela sessão.

Não há áudio, câmera, microfone nem gravação em lugar nenhum.

## Sem imagem, sem custo

Enquanto ninguém mostra a tela, não existe captura, codificador, decodificador, trilha na conexão nem pacote de vídeo. A
descrição da conexão nunca fala da imagem, e o acordo assinado só diz se ela foi permitida. A trilha nasce nas duas
pontas depois da escolha do monitor e some quando a imagem acaba. Nada é renegociado, então desligar a imagem não mexe no
teclado e no mouse.

## Caminho de um quadro

Cada etapa guarda pouco, e uma etapa lenta segura as anteriores em vez de acumular atraso:

| Etapa | Guarda, no máximo | Se a seguinte demora |
|---|---|---|
| Captura | a imagem mais nova | a antiga é trocada pela nova, ainda sem comprimir |
| Codificador | dois quadros, contando o que está sendo comprimido | nada mais é comprimido |
| Conexão de saída | os pacotes de um quadro | só pede outro quando o último pacote sai |
| Conexão de entrada | oito quadros completos à espera de um que falta | segue sem ele e pede um quadro que se decodifique sozinho |
| Decodificador | três quadros | descarta tudo e pede um quadro que se decodifique sozinho |
| Janela | uma imagem | a antiga é trocada |

Uma tela parada é repetida quatro vezes por segundo. Assim dá para distinguir uma tela parada de uma conexão parada, e a
imagem que saiu com pressa vai ficando nítida.

Quantas cópias a captura e a decodificação fazem depende do sistema, e está no relatório de cada um.

## Formatos

H.264 High até o nível 4.2, ou seja, até 1920 × 1080 a 60 quadros por segundo. Telas maiores são reduzidas para caber
nessa área, com a mesma proporção. Quem comprime e abre é o sistema operacional, então o programa não leva codificador
próprio. VP8 fica de reserva. Quem recebe usa o primeiro formato que conhece entre os que quem controla sabe abrir. Sem
nenhum em comum, o controle segue sem imagem.

## Quando a rede ou o computador não acompanham

A taxa diminui primeiro. Se o aperto continua, a imagem perde cadência e depois tamanho.
A intenção é preservar a leitura e deixar a entrada passar. Os tamanhos abaixo são limites de área.
A imagem mantém a proporção e a orientação do monitor escolhido.

| Ordem | Limite de área | Quadros por segundo | Teto de vídeo |
|---|---:|---:|---:|
| 1 | 1920 × 1080 | 60 | 12 Mbit/s |
| 2 | 1920 × 1080 | 30 | 6 Mbit/s |
| 3 | 1600 × 900 | 30 | 3,5 Mbit/s |
| 4 | 1280 × 720 | 30 | 2 Mbit/s |

Em uma queda brusca de banda no Linux, o codificador pode receber por alguns
instantes apenas 250 kbit/s para uma imagem ainda em 900p. Para manter as mudanças
legíveis, o adaptador reduz a cadência dentro do limite da tabela. Em 900p com
essa taxa ele envia até quatro quadros por segundo. Enquanto espera, guarda só a
imagem mais recente. Um pedido de quadro-chave pode interromper a espera e o fim
da autorização sempre impede o envio. O ajuste mantém a taxa em bits pedida pela
rede. A [prova com a cena numerada](../reports/video-linux.md#queda-de-banda)
exercita o codificador x264.

A captura informa a idade de cada quadro. Se a imagem sai tarde demais mesmo no último degrau, a
janela avisa que está parada. Teclado e movimento relativo continuam. Cliques sobre uma imagem
desatualizada ficam bloqueados. O motor testa a recuperação um degrau por vez e espera mais depois
de uma tentativa que falhou. Se a estimativa oscila em torno do mínimo para a subida, o motor
continua medindo, com a reserva da entrada incluída na conta. As retomadas só valem dentro
do compartilhamento que continua autorizado.

A pilha mede perda e atraso e pede menos dados em caso de congestionamento. Em uma rede local
rápida, alguns milissegundos de fila já podem dobrar a espera pelo teclado. O vídeo cede mais
cedo nesse caso. Se a fila cresce depressa ou descarta muitos pacotes, o vídeo para até ela
esvaziar. Um quadro-chave recomeça a sequência.
O teto do relay também limita o reinício da estimativa e a procura por mais banda.
Veja a [decisão técnica](adr/rtc.md#prioridade-da-entrada) e os [resultados](../reports/congestionamento.md).

## Na janela de quem controla

A imagem aparece inteira e sem deformar, com faixas neutras quando a janela tem outra forma. Os planos de luz e cor vão do
decodificador para a placa de vídeo, que converte as cores e ajusta o tamanho. Quase do tamanho original, a imagem fica
nele, para o texto não borrar.

O nome do outro computador, a tecla de saída e o botão de encerrar ficam em cima da imagem, e nunca somem. A tecla não
passa pela janela: quem a trata é o processo de entrada, mesmo se a janela travar enquanto desenha.

“Começar a controlar” primeiro aumenta a janela, a menos que a pessoa não queira, e só depois prende o teclado e o mouse.
No fim ela volta ao tamanho que tinha.

## Ponteiro sobre a imagem

Com a imagem, o ponteiro pode ir direto ao lugar apontado, em vez de andar por deslocamentos. O mouse de quem controla
continua preso: cada movimento anda dentro da imagem, na velocidade que teria nesta tela, e por isso não existe clique
fora dela. O único ponteiro à vista é o do outro computador, que já vem na imagem. Isso só vale enquanto:

- o sistema de quem recebe diz qual monitor aparece, e ele é um dos que o processo de entrada conhece;
- a imagem chegou há menos de um segundo;
- nenhum dos dois mudou de tamanho ou de lugar desde a última imagem.

Fora disso o ponteiro para: não anda nem clica até a imagem voltar, e a janela diz por quê. O teclado continua. Mudar o
tamanho da janela, ou levá-la para um monitor com outra escala, não tira o ponteiro do lugar.

## Quando acaba

| O que aconteceu | Antes do controle | Durante, com o ponteiro solto | Durante, com o ponteiro sobre a imagem |
|---|---|---|---|
| Alguém desligou a imagem | segue sem ela | segue sem ela | o controle termina |
| A captura, o codificador ou o decodificador falhou | segue sem ela | o controle termina | o controle termina |
| Nada chega há mais de um segundo | a janela avisa | a janela avisa | a janela avisa, e o ponteiro para |

Uma falha termina o controle mesmo com o ponteiro solto porque ninguém a pediu, e a pessoa pode estar olhando só para
aquela janela. Quem quiser continua sem imagem, com uma nova sessão: a janela oferece “Controlar sem a imagem”, e o outro
computador precisa permitir de novo.

Ao acabar, a última imagem é apagada em quem assistia, e quadros atrasados são descartados. Uma imagem nova tem outro
número, então nada da anterior aparece nela.

## Evidências

Com captura, codificador e decodificador simulados:

| O que | Ensaio |
|---|---|
| Filas, vez de comprimir, recomeço depois de uma falta e fim que apaga a última imagem | `crates/media/tests` |
| Perda, rede estreita, cinquenta trilhas seguidas e nenhum pacote de vídeo sem imagem | `crates/transport/tests/imagem.rs` |
| Perdas de 1% e 3%, fila curta, tela parada e banda compartilhada | [Ensaio de congestionamento](../reports/congestionamento.md) |
| Imagem e teclas na mesma conexão, por soquetes reais | `crates/net/tests/loopback.rs` |
| Pedido, escolha, recusa, retirada, falha, ponteiro sobre a imagem e cinquenta vezes sem sobrar nada | `crates/engine/tests/motor/imagem.rs` |
| As telas, do pedido ao fim | `crates/ui/tests` |
| Cor e posição da imagem, desenhada em vários tamanhos e lida de volta, e nada dela depois do fim | `crates/ui/src/viewer.rs` |
| Nove pontos em cada monitor, um deitado e um em pé com origem negativa, em 100, 125, 150 e 200%: no máximo um pixel de erro | `tests/coordinates` |
| Sessões seguidas com e sem imagem, em processos separados | `reports/lan-sim.md` |

O desenho foi conferido no CI: por software no Linux e no Windows, e na placa de uma máquina virtual no macOS.

Consulte [o estado por sistema](estado.md). A apresentação em monitor físico e a latência entre duas máquinas continuam pendentes.
