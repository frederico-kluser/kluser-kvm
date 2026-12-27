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

Desligados por padrão e só locais. Podem conter:

- início e fim de cada sessão, com o motivo do fim;
- contagens: transições, movimentos, quadros, perdas, atrasos descartados;
- percentis de tempo por etapa;
- capacidades detectadas do sistema, sem número de série nem nome do computador.

Nunca contêm tecla, código de tecla, texto, coordenada, imagem, endereço, chave, resumo de chave, apelido
nem descrição de conexão.

O diagnóstico exportado segue a mesma lista e é mostrado inteiro à pessoa antes de sair do programa. Nada
é enviado sozinho: não existe telemetria, relatório automático de falha nem verificação de atualização em
segundo plano.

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
