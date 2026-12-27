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
