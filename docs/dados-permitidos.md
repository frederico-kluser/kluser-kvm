# Dados permitidos

O que o programa pode guardar, mostrar e enviar. O que não está aqui é proibido.

## Guardado no disco

| Dado | Onde | Até quando |
|---|---|---|
| Semente da identidade | cofre do sistema | a pessoa remover |
| Pares: chave pública, apelido, último endereço, data | arquivo do usuário, permissão 0600 no Unix | a pessoa esquecer o par |
| Preferências: tecla de saída, interface de rede, apelido | arquivo do usuário | a pessoa apagar |

Nada mais. Teclas, posição do ponteiro, imagens, descrições de conexão, credenciais de relay e números de
segurança existem só em memória e só enquanto servem.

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

- capturar entrada ou tela fora de uma sessão que a pessoa iniciou;
- gravar entrada ou tela, mesmo a pedido;
- autorizar alguém porque apareceu na rede: descoberta mostra, nunca permite;
- anunciar presença sem que a pessoa tenha aberto a visibilidade, que dura 120 s;
- rodar escondido. A sessão ativa sempre aparece na tela dos dois computadores;
- iniciar sozinho, com o sistema ou depois de uma queda;
- ampliar uma permissão durante a sessão.

## No sinalizador

No computador de cada pessoa, o cookie da porta de entrada e o acesso ao servidor ficam só em memória. O código
digitado não é guardado, e a semente que o gera nunca é pedida.

No servidor, só no modo online e só em memória: identidades presentes, a lista de quem cada um aceita ver, as mensagens
assinadas em trânsito, por até 120 s, e as credenciais temporárias de relay da sessão. Os registros do
servidor contêm só contagens. Reiniciar o servidor apaga tudo, menos o que quem administra decidiu: as
identidades admitidas, com o nome que ele deu a cada uma, os pares permitidos e a chave de ligar o relay.
Fica também a contagem de credenciais pedidas no mês, sem dizer para quem.
