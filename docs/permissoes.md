# Permissões e consentimento

Abra **Mais opções → Ajustes** e use **Conferir de novo**. A consulta indica quais funções estão
disponíveis nesta sessão gráfica. `kluser-kvm diagnostico` faz a mesma consulta básica
com uma identidade temporária. Não inicia pareamento, anúncio nem captura.
Confira o texto antes de compartilhá-lo.

| Ação | Quem decide | Quando |
|---|---|---|
| Receber pedidos por código | quem abre a janela | enquanto o aplicativo estiver aberto na rede local, salvo se a pessoa pausar |
| Pedir só a imagem | quem quer assistir | ao usar **Conectar** ou **Ver tela** |
| Procurar na rede local | quem procura | ao clicar na busca ou informar um endereço |
| Anunciar o nome na rede | quem recebe | ao escolher a visibilidade em **Mais opções → Receber** |
| Parear | as duas pessoas | depois de comparar todos os grupos do número nas duas telas |
| Controlar | quem recebe autoriza | a cada convite ou uma vez para um par com acesso direto local |
| Ativar o teclado e o mouse | quem controla testa a tecla de saída e inicia o controle | em cada sessão, inclusive com acesso direto |
| Mostrar a tela | quem recebe escolhe o monitor | a cada compartilhamento ou, no Mac, ao incluir o monitor principal no acesso direto do par |
| Entrar no servidor | cada pessoa, com o endereço HTTPS e o código se solicitado | separadamente da visibilidade |

O código local permite enviar um pedido sem anunciar o nome na rede. Para entrar
sem nova confirmação, o par precisa de [acesso direto na rede local](suporte-lan.md#acesso-direto-na-rede-local)
para aquela ação. Uma autorização só de imagem mantém o teclado e o mouse locais.
O sistema operacional ainda pode exigir permissões.

## macOS

Se os dados da instalação ficam em um disco externo, o macOS pode pedir
acesso ao volume antes de abrir a janela. Esse pedido permite ler as preferências
e os computadores salvos. É separado das permissões de tela e de entrada.

Na primeira abertura da janela, o Kluser KVM pede ao sistema as permissões
que faltam para usar o teclado e o mouse e para gravar a tela. A solicitação
não inicia uma captura nem dá acesso a outro computador. O macOS decide quais
diálogos exibir. O aplicativo não repete o pedido inicial nas próximas aberturas.

Confira **Gravação de tela** e **Teclado e mouse** no Início. O aplicativo
atualiza os dois estados ao voltar dos Ajustes do Sistema. Para consultar
manualmente, use **Atualizar**. Em **Mais opções → Ajustes**, o estado do
seletor de monitor indica se você pode escolher uma tela a cada sessão.
A gravação para acesso direto tem autorização própria.

Se o sistema solicitar, feche e reabra o aplicativo. Se o acesso continuar negado
após uma atualização de teste, confira a cópia instalada. A [assinatura ad hoc](instalar.md#macos-em-apple-silicon)
pode mudar a cada compilação, e o macOS pode manter na lista uma versão anterior.
Nesse caso, remova a entrada antiga e autorize a cópia atual nas categorias necessárias.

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

Para a imagem, a partir do macOS 14, há duas opções.

- **Aprovar a cada sessão.** No pedido de visualização, clique em **Permitir uma vez**
  e escolha um monitor no seletor do sistema. Cancelar não libera nenhum.
- **Salvar a autorização do monitor principal.** No pedido por código, marque
  **Sempre permitir a visualização** e clique em **Permitir e salvar**. O Kluser KVM
  pode pedir permissão de gravação da tela no macOS. Essa permissão
  do sistema permite capturar a tela. O programa limita o compartilhamento ao monitor
  principal identificado quando você autorizou o par e não grava a imagem em disco.
  Se o sistema pedir, reabra o programa, tente novamente e confira a autorização salva.
  Se preferir aprovar só a sessão atual, faça outro pedido e use **Permitir uma vez**.

O diagnóstico não pede permissão de gravação. O [ensaio em runner](../reports/video-mac.md)
cobre um ambiente virtual. A autorização persistente de um monitor físico ainda precisa
de validação em um Mac.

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

Use **Encerrar** para sair da sessão. Durante o controle, a tecla ensaiada também
encerra. No início, clique em **Pausar** para interromper a recepção mesmo ao reabrir
o programa. **Ativar código** restaura os acessos que estavam ativos ao pausar.
Para retirar a autorização salva de um par, abra **Computadores salvos** e use
**Revogar acesso direto**. O par continua cadastrado e volta a exigir aprovação.
Para removê-lo, em **Mais opções → Ajustes → Computadores pareados**, clique
em **Esquecer** e confirme.
Se aparecer um erro ao salvar a revogação, o bloqueio pode se perder ao reabrir o programa.
Mantenha a recepção desativada, corrija a falha de gravação e remova o pareamento se necessário.

Se também usa a internet, saia do servidor e revogue o par no sinalizador.
Revise as permissões persistentes nos ajustes de privacidade do sistema. Voltar a
concedê-las não inicia uma nova sessão.
