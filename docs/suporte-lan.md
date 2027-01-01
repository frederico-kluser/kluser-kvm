# Controle na rede local

Abra o Kluser KVM nos dois computadores, na mesma rede e em sessões gráficas
desbloqueadas. O modo local funciona sem internet, conta, sinalizador ou relay.
Se aparecer **Rede usada pelos dois computadores**, escolha a interface ligada à
rede comum. Confira as [permissões](permissoes.md) em **Mais opções → Ajustes**.
No Mac, os pedidos aparecem na primeira abertura. O Início mostra a situação
da tela e da entrada separadamente. Use **Atualizar** para conferir de novo.

O tema acompanha o sistema. Para desativar as animações de abertura, dos botões
e das abas, marque **Mais opções → Ajustes → Aparência → Reduzir movimento**.
A escolha continua valendo depois de fechar e reabrir o aplicativo.

## Primeira conexão

1. No computador que vai mostrar a tela, procure **Seu código**. No outro, digite
   os números em **Código do outro computador** e clique em **Conectar**. Também é
   possível usar **Copiar** e colar o código inteiro.
2. Compare os doze grupos do número de segurança nas duas telas, em ordem. Se todos
   coincidirem, clique em **É igual** nos dois computadores. Se algum divergir, clique
   em **É diferente**. Um apelido conhecido não comprova a identidade do par.
3. Depois do pareamento, o programa pede apenas a imagem. Quem recebe o pedido pode
   clicar em **Recusar** ou em **Permitir uma vez** e selecionar um monitor no
   sistema. Para autorizar o mesmo monitor nas próximas vezes, siga a opção do Mac
   [abaixo](#acesso-direto-na-rede-local).
4. A imagem abre ampliada. O teclado e o mouse continuam locais. Clique em **Encerrar**
   para sair. A outra pessoa também pode interromper a sessão.

**Seu código** indica o endereço local e a porta pela qual o programa recebe pedidos.
Ele tem 9 ou 15 dígitos, com um dígito de conferência. Ele pode mudar se o endereço
ou a porta mudarem. Compartilhe-o só com quem precisa dele. O código serve para
localizar o computador. O pareamento e as autorizações decidem quem pode entrar.

Ao abrir a janela, o programa recebe pedidos de pareamento e convites diretamente,
sem anunciar o nome por multicast. A escuta por código fica disponível sem prazo,
inclusive depois de parear. Qualquer computador na rede pode tentar pedir pareamento.
Recuse pedidos inesperados. Fechar o programa interrompe a escuta.

## Acesso direto na rede local

### Configure uma vez no Mac

Durante o pedido de imagem, confira o computador que está pedindo acesso. Para confiar
nele, marque **Sempre permitir a visualização** e clique em **Permitir e salvar**.
Se o macOS pedir [permissão de gravação da tela](permissoes.md#macos), siga as
instruções do sistema. Confirme que o par aparece em **Computadores salvos** com
permissão para ver a tela.

Essa escolha permite que qualquer pessoa com acesso à instalação autorizada veja
o monitor principal do Mac sem nova confirmação, inclusive as notificações que
aparecerem nele. Vale para a chave daquele par, apenas na rede local e nesse sentido,
até você revogar. Ela não concede acesso ao teclado e ao mouse. Se o par já tinha
permissão para controlar, essa permissão é mantida.

### Nas próximas vezes

Deixe o aplicativo aberto no Mac e o aviso da sessão à vista. No outro computador,
clique em **Computadores salvos → Ver tela**. Se o endereço mudou, digite o novo
código do Mac e clique em **Conectar**. Um par já reconhecido pela chave pode
pedir a imagem sem repetir a comparação. Para inverter os papéis, use o código
exibido no outro computador.

Depois de **Encerrar** ou de uma queda da conexão, o aplicativo volta a aguardar
pedidos quando a rede estiver disponível. A imagem e o controle exigem novo convite.

### Pausar ou retirar o acesso no Mac

- **Pausar**, junto a **Seu código**, suspende a recepção e os acessos diretos,
  inclusive ao reabrir o programa. **Ativar código** volta a receber pedidos e
  reativa as permissões salvas que você manteve. Revogue as que não quiser restaurar
  antes de reativar o código.
- Para voltar a aprovar os pedidos de um par, encerre a sessão e use
  **Revogar acesso direto** ao lado do nome em **Computadores salvos** ou em
  **Mais opções → Ajustes → Computadores pareados**. Revogue também antes de configurar
  outro monitor.
- Para remover também o pareamento, em **Ajustes** escolha **Esquecer** e confirme
  **Esquecer este computador**. O programa ainda pode receber novos pedidos de pareamento.

O programa guarda a interface de rede. A mesma placa pode se conectar a várias redes Wi-Fi.
Antes de trocar para uma rede que você não conhece, use **Pausar**. Mudar a interface
escolhida em **Ajustes** desativa o acesso direto.

## Para usar teclado e mouse

1. Encerre a visualização e clique em **Controlar** ao lado do computador salvo.
   Isso inicia outro convite. Para pedir controle sem imagem, use
   **Mais opções → Controlar**, deixe **Pedir também a imagem da tela** desmarcado e clique em
   **Controlar** ou **Tentar** junto ao par. Só faça isso se puder ver a tela de destino.
2. Sem permissão de controle salva, quem recebe confere o pedido, marca
   **Teclado e mouse** e clica em **Permitir** ou escolhe **Recusar**. A imagem é opcional.
3. No computador que controla, clique em **Testar a tecla**, aperte e solte F8 ou a
   tecla configurada e clique em **Começar a controlar**. Use a tecla ensaiada para
   devolver o teclado e o mouse ao computador local. **Encerrar** também termina a sessão.

Para autorizar o controle de um par de confiança sem nova confirmação, no computador
que recebe abra **Mais opções → Ajustes → Computadores pareados**. Confira o
identificador junto ao apelido e escolha **Configurar acesso direto**. No Mac, marque
**Incluir a imagem do monitor principal** se também quiser a imagem. Clique em
**Autorizar acesso direto** e confira as permissões indicadas. Se já houver autorização
só de imagem, revogue-a antes de configurar o controle.

## Outras formas de localizar o computador

- **Por endereço.** Em **Mais opções → Receber**, leia o endereço exibido. No outro
  computador, em **Mais opções → Controlar**, digite o endereço completo, incluindo a
  porta se aparecer, e clique em **Procurar endereço**. Selecione **Parear** se preciso
  e compare todos os grupos nas duas telas.
- **Por descoberta.** Em **Mais opções → Receber**, clique em **Anunciar na rede por 2 minutos**.
  No outro computador, em **Mais opções → Controlar**, clique em **Procurar na rede**.
  Ao fim do prazo, a escuta por código volta sem anunciar o apelido.
  Se o código já estava pausado, use **Ficar visível por 2 minutos** e, para um novo
  par, marque antes **Aceitar um computador novo** se aparecer. Nesse caso, a recepção
  termina ao fim do prazo.

**Parar** em **Receber** desliga a recepção e o uso das autorizações salvas. Se usar
esse botão, volte ao **Início** e clique em **Ativar código** para receber pedidos.
Para reativar o acesso direto, em **Receber** marque **Ficar disponível para pares
enquanto o aplicativo estiver aberto**.

## Quando algo falha

| Sintoma | O que conferir |
|---|---|
| Não aparece **Seu código** | Use **Ativar código** se a recepção estiver pausada. O código exige IPv4 privado ou de enlace local. Confira a interface ou use o endereço em **Mais opções**. |
| **Conectar** fica indisponível | Use **Mais opções → Ajustes → Copiar diagnóstico** e leia a linha **Imagem da tela**. Procure “mostra a daqui, sim” no Mac e “abre a de outro, sim” no computador que assiste. |
| O pedido não chega | Confira o código atual, a interface nas duas pontas, o isolamento de clientes no Wi-Fi e as [regras do firewall](firewall.md#rede-local). |
| O par sumiu depois de atualizar | A versão que usa a pasta de dados dispensa o KWallet. Se usava o cofre antigo, refaça o pareamento na primeira conexão. Verifique também se abriu a mesma pasta de dados. |
| A autorização de imagem falhou | Confira a permissão de gravação da tela e o monitor principal. Se o sistema pedir, reabra o programa e faça outro pedido. O programa não escolhe um monitor diferente sozinho. |
| O Mac voltou a pedir confirmação | Confira se o acesso está pausado e qual permissão o par tem. Ver a tela e controlar exigem autorizações distintas. Um novo pareamento remove as autorizações anteriores. |
| Houve erro ao salvar a revogação | O bloqueio já vale nesta execução. Pause a recepção, corrija a gravação e confirme a remoção antes de voltar a receber convites. Consulte [Retirar o acesso](permissoes.md#retirar-o-acesso). |
| A tecla de saída não é reconhecida | Teste Fn junto com F8 ou configure outra tecla. Repita o ensaio antes de controlar. |
| Os caracteres diferem | O leiaute do computador que recebe converte a posição da tecla em caractere. Veja [teclas e leiautes](teclas.md). |
| O vídeo está atrasado ou parado | Pare de clicar sobre a imagem. Aguarde uma imagem atual ou encerre a sessão. |
| A sessão terminou | Confira se o aviso de quem recebe está visível, as telas desbloqueadas e a rede disponível. Envie um novo convite. |

## Evidência disponível

A [prova no Wi-Fi entre Linux e macOS](../reports/lan-dupla.md) verificou os dois
sentidos por endereço, a descoberta, o encerramento e a imagem sintética.
É possível [repeti-la sem tocar nos dispositivos](operacao.md#duas-máquinas-na-mesma-rede-com-entrada-sintética).
Falta o uso acompanhado com periféricos físicos e sem acesso à internet.

Os [testes com duas mesas virtuais](../reports/m1-lan.md) exercitam o pareamento, o
controle e a saída nos dois sentidos. A [matriz](../reports/lan-matrix.csv) distingue
essas execuções das combinações que ainda precisam de periféricos físicos.
