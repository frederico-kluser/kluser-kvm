# Dados permitidos

O que o programa pode guardar, mostrar e enviar. O que não está aqui é proibido.

## Guardado no disco

| Dado | Onde | Até quando |
|---|---|---|
| Semente da identidade e chave pública da instalação | `instalacao/identidade.key` na pasta de dados do usuário | a pessoa remover os dados da instalação |
| Pedido inicial de permissões no Mac | arquivo vazio `instalacao/permissoes-macos`, sem as respostas do sistema | a pessoa remover os dados da instalação |
| Preferência **Reduzir movimento** | arquivo vazio `instalacao/reduzir-movimento` na pasta privada do usuário | a pessoa desmarcar a opção nos ajustes |
| Chave pública, apelido, último endereço e data de cada par | arquivo do usuário, permissão 0600 no Unix | a pessoa esquecer o par |
| Autorização de acesso direto por par e, se incluída a imagem no Mac, identificador (UUID) do monitor principal | mesmo arquivo dos pares | a pessoa revogar, esquecer ou parear de novo |
| Tecla de saída, interface de rede, apelido, modo de recepção, pausa do código e ativação das permissões dos pares | arquivo de preferências do usuário | a pessoa alterar ou apagar |

A janela guarda uma identidade por pasta de dados, sem consultar o KWallet ou o cofre
do sistema. No Linux e no macOS, o arquivo da chave é privado do usuário (0600) e
a pasta da instalação tem permissão 0700. No Windows, a DPAPI protege a chave no
escopo da conta. Nunca envie o arquivo da chave. Proteja as cópias de segurança da
pasta com o mesmo cuidado. Perder a chave impede abrir a lista de pares antiga.

Ao atualizar da versão com cofre, os arquivos anteriores ficam intactos. A nova
instalação tem outra identidade e exige parear os computadores novamente.

O identificador do monitor fica só no computador que o compartilha. Ele não é enviado ao par
nem incluído nos registros. Teclas, posição do ponteiro, imagens, descrições de conexão,
credenciais de relay e números de segurança existem só em memória e só enquanto servem.

## Código da rede local

**Seu código** representa o endereço IPv4 e a porta local, com um dígito de
conferência. O aplicativo calcula o código quando mostra a janela. **Copiar** envia
os dígitos à área de transferência, onde o sistema pode manter um histórico.
Quem recebe o código pode descobrir o endereço e pedir pareamento. O código não
autoriza uma sessão.

A janela recebe esses pedidos sem anunciar o apelido por multicast. Durante o
pareamento, os computadores trocam as chaves públicas, os apelidos e dados para
contato direto. Ao escolher a descoberta por nome, o apelido fica visível na rede.

## Registros

Os registros operacionais só admitem **contagens e percentis**. Entre os exemplos estão
quantidades de quadros, perdas e transições, e percentis de duração por etapa. O aplicativo
não instala um coletor de rastreamento das bibliotecas de rede.

Nunca entram nos registros teclas, códigos, textos, coordenadas, imagens, endereços, chaves,
resumos de chaves, apelidos, descrições de conexão ou caminhos de arquivos.

O aviso de encerramento pertence à tela da sessão. O comando `diagnostico` mostra a versão,
o sistema, a arquitetura, as quantidades de interfaces por tipo, as capacidades e as permissões.
Essa saída local só existe a pedido. Quem pede uma porta efêmera com `servir --porta 0`
recebe o número na resposta `porta=<número>`. Os comandos administrativos só mostram os
dados necessários à operação solicitada.

Não há telemetria, envio automático de falhas nem verificação de atualização em segundo plano.
Antes de compartilhar um diagnóstico, a pessoa pode ler todo o texto.

## Cadastro manual

Somente **Copiar chave pública** envia para a área de transferência os 32 bytes
da chave pública desta instalação, em hexadecimal. O sistema pode preservar a
cópia no histórico da área de transferência. Ela identifica o computador. A pessoa
decide se vai entregá-la a quem administra o sinalizador. A chave privada nunca
é copiada. O diagnóstico não inclui nenhuma dessas chaves.

## Proibido em qualquer caso

- Capturar entrada ou tela fora de uma sessão autorizada e visível nos dois computadores.
- Gravar entrada ou tela, mesmo a pedido.
- Conceder acesso só por causa da descoberta, de um apelido, endereço, código ou pareamento.
- Anunciar presença local sem a escolha de visibilidade na rede.
- Iniciar o programa com o sistema ou retomar uma sessão depois de uma queda.
- Usar autorização salva de acesso direto pela internet.
- Ampliar uma permissão durante a sessão.

## No sinalizador

No computador de cada pessoa, o cookie da porta de entrada e o acesso ao servidor ficam só em memória. O código
digitado não é guardado, e a semente que o gera nunca é pedida.

No servidor, só no modo online e só em memória: identidades presentes, a lista de quem cada um aceita ver, as mensagens
assinadas em trânsito, por até 120 s, e as credenciais temporárias de relay da sessão. Os registros do
servidor contêm só contagens. Reiniciar o servidor apaga tudo, menos o que quem administra decidiu: as
identidades admitidas, com o nome que ele deu a cada uma, os pares permitidos e a chave de ligar o relay.
Fica também a contagem de credenciais pedidas no mês, sem dizer para quem.
