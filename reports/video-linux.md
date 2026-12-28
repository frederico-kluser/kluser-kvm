# Retorno de tela no Linux

Em 27 de dezembro de 2026, em uma VM descartável Ubuntu 26.04 arm64 com GStreamer 1.28.2 e
PipeWire 1.6.2, o executável da imagem abriu uma fonte de barras de cor de 640 × 360 a 30 Hz.
O barramento D-Bus, o PipeWire e o WirePlumber eram privados. O portal era um dublê.
Nenhum monitor, teclado ou mouse da máquina hospedeira foi usado.

- O cancelamento e uma janela devolvida no lugar do monitor terminaram antes de abrir o PipeWire.
  Um nó com o número de série trocado foi rejeitado. A seleção não deixou permissão persistente.
- Para H.264 e VP8 o processo esperou a ordem de iniciar. Chegaram 12 quadros de cada formato,
  começando por um quadro-chave. Sem geometria confirmada pelo compositor, o ponteiro ficou relativo.
- O processo abriu os 12 quadros numerados de cada amostra H.264 do Linux, macOS e Windows em
  `fixtures/video`. Cada quadro apareceu antes do envio do seguinte. As imagens guardadas
  permaneceram legíveis e iguais depois de encerrar o processo.
- O diagnóstico sem sessão gráfica encontrou os codecs. O diagnóstico da instalação também foi
  exercitado com Xvfb e com o auxiliar ausente. A falta do auxiliar preservou o controle sem vídeo.

## Seletor do GNOME

No [GNOME 50.1 virtual](wayland.md#comprovado-no-gnome-sem-tela), o aplicativo usou o
portal ScreenCast v5 e o PipeWire do próprio desktop de ensaio. O teste cancelou o
primeiro pedido, aceitou o segundo e cancelou o terceiro. Os três abriram o seletor,
incluindo o pedido seguinte ao aceite. A contagem na interface do portal registrou
uma única abertura do PipeWire.

O [teste de vídeo](../apps/imagem-linux/tests/gnome.rs) confere que nenhuma imagem
chega antes da ordem do motor. Depois, confere a chave inicial e a entrega de 12
quadros H.264 ao decodificador com o monitor virtual de 1280 × 720. Acesso à tela,
leitura de entrada e permissões do GNOME ficam restritos à sessão virtual.

Na preparação da bancada, às vezes o primeiro quadro não chegava em oito
segundos. Os dois nós estavam suspensos, sem conexão e sem o WirePlumber no
servidor de mídia. O [lançador](../ci/pipewire.sh) passou a aguardar o servidor
antes de iniciar o gerenciador e a confirmar a presença dele antes dos testes.
Em 20 sessões consecutivas o visor decodificou os 240 quadros esperados. O
prazo do aplicativo para o primeiro quadro continuou igual.

## Como repetir

Em uma VM descartável com as dependências do projeto e a conta sem privilégios, execute

```sh
GITHUB_JOB=testes ci/dependencias-linux.sh
cargo test --locked -p kkvm-imagem-linux -p kkvm-media-linux
KKVM_VM_DESCARTAVEL=1 ci/imagem-linux.sh
cargo build --locked -p kkvm-agent-app -p kkvm-desktop -p kkvm-imagem-linux
ci/diagnostico-linux.sh
```

O ensaio não mede latência entre máquinas. A escolha de um monitor físico no GNOME e no KDE,
mudanças reais de escala ou rotação e aceleração por hardware continuam sem comprovação.
