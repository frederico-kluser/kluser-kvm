# Compatibilidade da compilação de teste

**Ainda não há um par homologado em hardware.** Para escolher duas máquinas para
um ensaio, confira o ambiente gráfico de cada uma e o papel que ela exercerá.
Controlar exige capturar a entrada e reconhecer a tecla de saída. Receber exige
aplicar a entrada e soltá-la ao encerrar. A imagem tem permissões próprias.

## Sistemas

| Ambiente | Entrada exercitada | Retorno de tela exercitado | Falta verificar |
|---|---|---|---|
| macOS em Apple Silicon | [Dispositivos simulados](../reports/macos-entrada.md) no macOS 26 | [ScreenCaptureKit e VideoToolbox](../reports/video-mac.md) no runner | Dispositivos físicos, permissão do macOS 27.3 e seleção em monitor real |
| Windows x64 | [Captura e aplicação](../reports/windows-entrada.md) no Windows Server 2025 | [Seletor, processo de captura e H.264](../reports/video-win.md) em tela virtual | Windows 11, GPU, HDR, energia, dois monitores e edições N |
| Ubuntu 26.04, Wayland e KDE Plasma | [KWin, portais e duas sessões virtuais](../reports/wayland.md) | [ScreenCast simulado e PipeWire](../reports/video-linux.md) | Seletor em monitor físico, escala e troca de dispositivos |
| Ubuntu 26.04, Wayland e GNOME | [GNOME 50.1 virtual, ativação da captura e devolução da entrada](../reports/wayland.md#comprovado-no-gnome-sem-tela) | [Seletor do GNOME e monitor virtual](../reports/video-linux.md#seletor-do-gnome) | Controle e retorno de tela em uma sessão física do GNOME |
| Ubuntu 26.04, X11 | [Servidor X virtual](../reports/x11.md) e [controle nos dois sentidos](../reports/m1-lan.md) | Mesmo caminho por ScreenCast e PipeWire | Servidor e dispositivos físicos, desconexão de teclado e mudança de monitor |

A tabela descreve onde cada função foi exercitada. Versões diferentes, outra
arquitetura e o mesmo sistema com outra combinação de permissões podem produzir
resultados diferentes. Veja a [instalação](instalar.md), o
[diagnóstico de permissões](permissoes.md) e os [leiautes de teclado](teclas.md).

## Antes do convite

- No Wayland, confira InputCapture em quem controla e RemoteDesktop em quem recebe.
  Sem o portal correspondente, essa função fica indisponível. Uma janela XWayland
  não dá acesso à sessão. Em X11 nativo, confirme a extensão XTEST para receber.
- Confira o ensaio de saída em cada novo controle. Atalhos reservados ao sistema
  podem impedir a escolha de uma tecla. Troque a tecla e repita o ensaio.
- Para ver a tela, as duas instalações precisam concordar sobre o formato.
  O teste de [amostras H.264 entre sistemas](../reports/m2-video-lan.md) cobre o
  decodificador. Para validar um par ao vivo, ainda é preciso escolher o monitor,
  confirmar a geometria, medir a apresentação e verificar o fim da sessão.
- O controle sem imagem serve quando a pessoa consegue ver o destino diretamente.
  Sobre uma imagem parada, interrompa os cliques. Se a posição de um monitor for
  incerta, confira a indicação de movimento relativo. Veja as
  [condições de interrupção do vídeo](video.md).
- Comece na [rede local](suporte-lan.md). O [modo online](suporte-online.md) requer
  pareamento anterior, autorização do par e sinalizador. A opção de usar só relay
  exige um relay disponível. As [rotas testadas em laboratório](../reports/wan-sim.md)
  não certificam uma rede externa.

## Como ler a matriz

A [matriz final](../reports/matriz-final.csv) contém **150 combinações**.
São cinco origens e cinco destinos, nas rotas local, direta pela internet e por
relay, com e sem imagem. A origem controla. Trocar os papéis muda a linha.
As provas de [Linux e macOS no Wi-Fi](../reports/lan-dupla.md) usam agentes
de entrada e imagem sintéticos e têm um grupo próprio no resumo do CI.
Elas não exercitam os adaptadores de uma sessão gráfica específica.
Por exemplo, `mac-x11-lan-ent` significa macOS controlando X11 na rede local
sem imagem. As execuções virtuais aparecem separadamente nos relatórios de
[LAN](../reports/lan-matrix.csv) e [WAN](../reports/wan-matrix.csv). Entre os
cenários virtuais, `video-q04` passou na duração de duas horas em 360p30.
`video-b5` não manteve 1080p60. Esse resultado descreve o limite visto na VM
e deixa em aberto o ensaio com dois computadores físicos.

Para registrar um ensaio físico, use o [método de medição](medicao.md) e guarde
as contagens e os percentis em um relatório. Atualize o estado e a referência na
[matriz de origem](matriz.csv) e no relatório de rede correspondente. Para as
linhas de duas operadoras, informe em `obtido` a rota observada, `internet direta`
ou `internet por relay`. Se a sessão não abrir, registre o resultado. Uma rota
diferente da esperada não aprova a combinação.

Na raiz do repositório, execute `python3 -B ci/evidencias.py --gerar` e revise o diff.
O verificador exige a mesma referência nas duas fontes e preserva a distinção
entre um resultado pendente, inconclusivo, aprovado ou reprovado.
