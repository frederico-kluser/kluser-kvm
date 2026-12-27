# Vetores de layout

Cada arquivo lista teclas que distinguem um formato físico, com o código esperado em cada sistema. Os valores
foram transcritos das fontes primárias, e não da tabela do programa:

- Linux: `drivers/hid/hid-input.c` e `include/uapi/linux/input-event-codes.h`;
- Windows: tabela de scan codes em *Keyboard Input Overview*, da Microsoft;
- macOS: `HIToolbox/Events.h`, do SDK.

Colunas: `uso;linux;windows;macos;rotulo`. Um `~` antes do código significa que o sistema aceita a tecla, mas a
identifica como outra ao capturar. Um `-` significa que o sistema não tem a tecla.
