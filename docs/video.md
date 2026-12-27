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

A taxa de bits acompanha o que a rede aguenta, até 12 Mbit/s. Mudar também o tamanho e a cadência ainda não está pronto.

## Ponteiro sobre a imagem

Com a imagem, o ponteiro pode ir direto ao lugar apontado, em vez de andar por deslocamentos. Isso só vale enquanto:

- o sistema de quem recebe diz qual monitor aparece, e ele é um dos que o processo de entrada conhece;
- a imagem chegou há menos de um segundo;
- nenhum dos dois mudou de tamanho ou de lugar desde a última imagem.

Fora disso o ponteiro para: não anda nem clica até a imagem voltar. O teclado continua.

## Quando acaba

| O que aconteceu | Antes do controle | Durante, com o ponteiro solto | Durante, com o ponteiro sobre a imagem |
|---|---|---|---|
| Alguém desligou a imagem | segue sem ela | segue sem ela | o controle termina |
| A captura, o codificador ou o decodificador falhou | segue sem ela | o controle termina | o controle termina |
| Nada chega há mais de um segundo | a janela avisa | a janela avisa | a janela avisa, e o ponteiro para |

Uma falha termina o controle mesmo com o ponteiro solto porque ninguém a pediu, e a pessoa pode estar olhando só para
aquela janela. Quem quiser continua sem imagem, com uma nova sessão.

Ao acabar, a última imagem é apagada em quem assistia, e quadros atrasados são descartados. Uma imagem nova tem outro
número, então nada da anterior aparece nela.

## Evidências

Com captura, codificador e decodificador simulados:

| O que | Ensaio |
|---|---|
| Filas, vez de comprimir, recomeço depois de uma falta e fim que apaga a última imagem | `crates/media/tests` |
| Perda, rede estreita, cinquenta trilhas seguidas e nenhum pacote de vídeo sem imagem | `crates/transport/tests/imagem.rs` |
| Imagem e teclas na mesma conexão, por soquetes reais | `crates/net/tests/loopback.rs` |
| Pedido, escolha, recusa, retirada, falha, ponteiro sobre a imagem e cinquenta vezes sem sobrar nada | `crates/engine/tests/motor/imagem.rs` |
| As telas, do pedido ao fim | `crates/ui/tests` |
| Sessões seguidas com e sem imagem, em processos separados | `reports/lan-sim.md` |

Pendente: captura e codificadores de cada sistema, a janela que mostra a imagem e qualquer medida de tempo.
