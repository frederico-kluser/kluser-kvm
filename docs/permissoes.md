# Permissões e consentimento

Abra **Ajustes** e use **Conferir de novo**. A consulta indica quais funções estão
disponíveis nesta sessão gráfica. `kluser-kvm diagnostico` faz a mesma consulta básica
com uma identidade temporária. Não inicia pareamento, anúncio nem captura.
Confira o texto antes de compartilhá-lo.

| Ação | Quem decide | Quando |
|---|---|---|
| Procurar na rede local | quem procura | ao clicar na busca ou informar um endereço |
| Aparecer na rede | quem recebe | por até 120 s a cada abertura da visibilidade |
| Parear | as duas pessoas | depois de comparar todos os grupos do número nas duas telas |
| Controlar | quem recebe autoriza e quem controla ensaia a saída | em cada sessão |
| Mostrar a tela | quem recebe marca a opção e escolhe um monitor | a cada compartilhamento |
| Entrar no servidor | cada pessoa, com o endereço HTTPS e o código se solicitado | separadamente da visibilidade |

## macOS

A entrada usa as permissões do processo que opera o teclado e o mouse. Se o
diagnóstico pedir, consulte **Ajustes do Sistema → Privacidade e Segurança**.
Confira qual programa está pedindo acesso. Nas versões anteriores a 27.3, confira
**Acessibilidade** ou **Controle do Dispositivo e Acesso a Dados**, conforme a versão.
Se a rede local for bloqueada, confira também **Rede Local**.

A partir do **macOS 27.3**, a Apple descreve uma autorização que pode ser limitada a
apps específicos em **Ignorar a Proteção do Sistema e dos Apps**. A opção ampla permite
controlar o Mac e acessar dados de outros apps. Avalie o alcance antes de conceder
qualquer acesso. O aplicativo não precisa de Acesso Total ao Disco.
Veja as [opções explicadas pela Apple](https://support.apple.com/pt-br/149699) e o
[aviso para desenvolvedores](https://developer.apple.com/news/?id=oqng0zjk).

Em 27.3 e posteriores, uma resposta positiva de Acessibilidade deixa a entrada com
estado **não verificado**. Confira os apps permitidos, ensaie a saída e interrompa a
tentativa se alguma tecla faltar. O comportamento dessas opções foi simulado em testes
de diagnóstico. Ainda falta comprovação em um Mac com essa versão.

Para a imagem, o aplicativo usa o seletor do sistema a partir do macOS 14. Escolha um
monitor. Cancelar não libera nenhum. O programa não pede uma autorização geral de gravação
durante o diagnóstico. O [ensaio em runner](../reports/video-mac.md) cobre um ambiente
virtual e não confirma todas as combinações de hardware e permissões.

## Windows

Use a sessão interativa desbloqueada, com uma conta comum. A função
[SendInput](https://learn.microsoft.com/pt-br/windows/win32/api/winuser/nf-winuser-sendinput)
respeita os níveis de integridade do Windows. Um aplicativo elevado pode deixar de
receber os eventos. Feche a sessão de controle antes de lidar localmente com ele ou
com uma solicitação de administrador. O programa não pede elevação para controlar.

Para compartilhar, use o [seletor de captura do Windows](https://learn.microsoft.com/pt-br/windows/apps/develop/media-authoring-processing/screen-capture).
Uma seleção cancelada ou indisponível deixa o vídeo fechado. O teste de
[entrada no runner](../reports/windows-entrada.md) usou Windows Server 2025.
Ainda falta validação no Windows 11 com periféricos físicos.

## Linux

- **Wayland** usa os portais do desktop. Para controlar, é necessário
  [InputCapture](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.InputCapture.html).
  Para receber, é necessário
  [RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html)
  com teclado e ponteiro. Observe o atalho de parada que o compositor oferecer.
  Mantenha o botão **Encerrar** acessível. Alguns atalhos pertencem ao compositor.
  Não há troca automática para XWayland.
- **X11** exige um servidor X nativo. Para receber entrada ele precisa de XTEST.
  Se outro aplicativo já reservou a tecla de saída ou prendeu o ponteiro, libere o
  conflito antes de ensaiar. A presença de uma sessão X11, sozinha, não autoriza a captura.
- **Vídeo nos dois ambientes** usa o portal
  [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html),
  PipeWire e GStreamer. Instale o portal apropriado ao desktop. Se a lista de telas estiver
  vazia, confira os serviços da sessão de usuário. Não é preciso executar o KVM como root,
  mudar permissões de dispositivos ou conceder acesso ao grupo de entrada.

Veja as evidências de [Wayland](../reports/wayland.md), [X11](../reports/x11.md) e
[vídeo](../reports/video-linux.md). A combinação com GNOME e um monitor físico segue pendente.

## Retirar o acesso

Encerre o controle com a tecla ensaiada ou com **Encerrar**. Pare a visibilidade
e saia do servidor. Para impedir futuros convites desse par, use a opção de esquecer
o computador nos ajustes e, se aplicável, revogue o par no sinalizador.
Revise as permissões persistentes nos ajustes de privacidade do sistema. Voltar a
concedê-las não inicia uma nova sessão.
