# Imagem da tela

Você pode assistir à tela de outro computador sem assumir o controle do teclado
e do mouse. O compartilhamento termina com a sessão. Um novo convite precisa pedir
a imagem outra vez. Veja como os computadores combinam o envio no
[protocolo](protocolo-v1.md#imagem-da-tela).

## Quem decide

Na rede local, há dois tipos de convite.

- **Somente imagem.** Na primeira vez, informe o código do outro computador e clique
  em **Conectar**. Depois, use **Computadores salvos → Ver tela**. Quem recebe o pedido
  pode **Recusar** ou clicar em **Permitir uma vez** e escolher um monitor no seletor do
  sistema. Durante toda a visualização, o teclado e o mouse continuam locais.
- **Controle com imagem.** Em **Computadores salvos**, use **Controlar**. Quem recebe
  pode **Recusar** ou marcar **Teclado e mouse**. Para mostrar a tela também, marque
  **Imagem da tela**, clique em **Permitir** e escolha o monitor no seletor do sistema.
  O controle fica indisponível durante a escolha. Para pedir só o controle, deixe
  **Pedir também a imagem da tela** desmarcado em **Mais opções → Controlar**.

No Mac, é possível [salvar o acesso direto](suporte-lan.md#acesso-direto-na-rede-local)
de um par local. No pedido de imagem, marque **Sempre permitir a visualização** e clique
em **Permitir e salvar**. Assim, o par pode voltar a ver o monitor principal sem nova
confirmação nem seletor. Essa escolha não concede controle. O Mac verifica a permissão
do sistema e a identidade do monitor. Se ele mudou, deixou de ser o principal ou não
pode ser identificado, o programa não mostra outra tela.

Ambos podem encerrar a sessão. Quem compartilha pode usar **Parar de mostrar a tela**.
Não há áudio, câmera, microfone nem gravação.

## Sem imagem, sem custo

Enquanto ninguém mostra a tela, não existe captura, codificador, decodificador, trilha na conexão nem pacote de vídeo. A
descrição da conexão nunca fala da imagem, e o acordo assinado só diz se ela foi permitida. A trilha nasce nas duas
pontas depois da escolha do monitor e some quando a imagem acaba. Veja
[quando o fim do vídeo encerra o controle](#quando-acaba).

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

**Ver tela** amplia a imagem assim que ela chega. A barra mostra **Somente imagem**.
Para controlar, clique em **Encerrar** e envie outro convite com **Controlar**.
Em uma sessão que já inclua controle, é possível ampliar a prévia com **Ampliar imagem**
e voltar aos passos de ativação com **Preparar controle**. Teste a tecla de saída antes
de clicar em **Começar a controlar**.

A imagem aparece inteira e sem deformar, com faixas neutras quando a janela tem outra forma. Os planos de luz e cor vão do
decodificador para a placa de vídeo, que converte as cores e ajusta o tamanho. Quase do tamanho original, a imagem fica
nele, para o texto não borrar.

O nome do outro computador e o botão de encerrar ficam em cima da imagem. Durante o controle,
a barra mostra também a tecla de saída. O processo de entrada trata essa tecla mesmo se a
janela travar enquanto desenha.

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

Em **Somente imagem**, a sessão termina se o compartilhamento for encerrado ou falhar.
Nas sessões que incluem teclado e mouse, o efeito depende da etapa e do modo de controle.

| O que aconteceu | Antes do controle | Durante, com o ponteiro solto | Durante, com o ponteiro sobre a imagem |
|---|---|---|---|
| Alguém desligou a imagem | segue sem ela | segue sem ela | o controle termina |
| A captura, o codificador ou o decodificador falhou | segue sem ela | o controle termina | o controle termina |
| Nada chega há mais de um segundo | a janela avisa | a janela avisa | a janela avisa, e o ponteiro para |

Uma falha termina o controle mesmo com o ponteiro solto porque ninguém a pediu, e a pessoa pode estar olhando só para
aquela janela. Na rede local, **Controlar sem a imagem** envia um novo convite. Quem recebe
precisa permitir de novo, salvo se o par tiver acesso direto ativo. Antes de iniciar o controle
sem vídeo, confira se você consegue ver a tela de destino diretamente.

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
