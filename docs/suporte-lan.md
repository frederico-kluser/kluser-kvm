# Controle na rede local

Os computadores precisam estar na mesma rede e conseguir falar entre si. Cada pessoa
vê a própria janela e pode interromper a sessão. O modo local funciona sem sinalizador,
conta online ou credenciais TURN.

## Primeira conexão

1. Nos dois computadores, abra **Ajustes**, confira as [permissões](permissoes.md) e
   escolha a rede comum. Identifique os computadores pelos apelidos. Para o primeiro
   controle, deixe as duas telas à vista e comece sem imagem.
2. No computador que vai receber, abra **Receber**, selecione **Aceitar um computador novo**
   se essa opção aparecer e clique em **Ficar visível por 2 minutos**.
3. Em **Controlar**, escolha **Procurar na rede**. Se o computador não aparecer, use o
   endereço completo exibido em **Receber**, incluindo a porta, e clique em **Procurar endereço**.
4. Escolha **Parear** e compare os doze grupos do número nas duas telas, em ordem.
   Clique em **É igual** nos dois lados apenas se todos coincidirem. Se houver uma diferença,
   recuse. Um apelido conhecido não prova a identidade do outro computador.
5. Com a recepção aberta, escolha o par em **Controlar**. A outra pessoa confere o pedido e
   escolhe **Permitir** ou **Recusar**. A opção de imagem requer um pedido e um aceite
   separados, além da escolha do monitor de quem recebe.
6. Clique em **Testar a tecla**, aperte e solte F8 ou a tecla configurada. Só depois da
   confirmação clique em **Começar a controlar**. Confira que o computador de destino
   está em foco na janela onde pretende trabalhar.
7. Para encerrar, use a tecla ensaiada em quem controla ou **Encerrar**. Confira que os
   dois voltaram a responder localmente. Para inverter os papéis, comece outro convite
   a partir de **Receber**. Não há retorno automático ao controle.

## Quando algo falha

| Sintoma | O que conferir |
|---|---|
| O outro computador não aparece | Confirme o intervalo de visibilidade, a rede selecionada nas duas pontas e o isolamento de clientes no ponto de acesso. Experimente o endereço exibido. |
| A busca encontra, mas o convite não chega | Abra a recepção e confira as [regras do firewall](firewall.md#rede-local). A porta de negociação pode mudar. Mantenha a regra restrita à rede local. |
| A tecla de saída não é reconhecida | Teste Fn junto com F8 ou escolha outra tecla disponível. Encerre o aplicativo que reservou o atalho e repita o ensaio. |
| Os caracteres diferem | O leiaute do computador que recebe converte a posição da tecla em caractere. Veja [teclas e leiautes](teclas.md). |
| O par desapareceu ao reabrir | Confira se o cofre estava disponível nas duas pontas. Uma identidade temporária vale só até o programa fechar. Compare o número novamente ao parear. |
| O vídeo está atrasado ou parado | Pare de clicar sobre a imagem. Aguarde uma imagem atual ou encerre o compartilhamento. Controle sem vídeo exige ver a tela de destino diretamente. |
| Uma tela foi bloqueada ou a rede caiu | Retome o uso local, confira as permissões e abra uma nova sessão. |

## Evidência disponível

A [prova no Wi-Fi entre Linux e macOS](../reports/lan-dupla.md) verificou os dois
sentidos por endereço, a descoberta, o encerramento e a imagem sintética.
É possível [repeti-la sem tocar nos dispositivos](operacao.md#duas-máquinas-na-mesma-rede-com-entrada-sintética).
Falta o uso acompanhado com periféricos físicos e sem acesso à internet.

Os [testes com duas mesas virtuais](../reports/m1-lan.md) exercitam o pareamento, o
controle e a saída nos dois sentidos. A [matriz](../reports/lan-matrix.csv) distingue
essas execuções das combinações que ainda precisam de periféricos físicos.
